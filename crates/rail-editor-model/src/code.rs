//! Code-editor logic for the Script workspace, without UI: syntax colors,
//! auto-indent, bracket matching, autocomplete, hover docs and find/replace.

use rail_script::v2::compile::{BUILTINS, NODE_METHODS, NODE_PROPS};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    Plain,
    Keyword,
    Number,
    Str,
    Comment,
    Function,
    Type,
    Annotation,
}

const KEYWORDS: &[&str] = &[
    // Rail Script
    "func", "var", "const", "signal", "extends", "if", "elif", "else", "for", "in", "while", "match", "return", "break", "continue", "pass", "and", "or", "not", "true", "false", "null", "await", "self",
    // older brace syntax
    "fn", "let", "mut", "loop", "as", "static", "nil",
];

fn is_type(w: &str) -> bool {
    rail_script::v2::Ty::from_name(w).is_some() || matches!(w, "Input" | "Time")
}

fn ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Colored spans (byte ranges) of `text`.
pub fn highlight(text: &str) -> Vec<(Range<usize>, Span)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        let kind = if c == b'#' || (c == b'/' && b.get(i + 1) == Some(&b'/')) {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            Span::Comment
        } else if c == b'"' || c == b'\'' {
            i += 1;
            while i < b.len() && b[i] != c && b[i] != b'\n' {
                if b[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i = (i + 1).min(b.len());
            Span::Str
        } else if c.is_ascii_digit() {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.' || b[i] == b'_') {
                i += 1;
            }
            Span::Number
        } else if c == b'@' || c == b'$' {
            i += 1;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || (c == b'$' && b[i] == b'/')) {
                i += 1;
            }
            Span::Annotation
        } else if c.is_ascii_alphabetic() || c == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let w = &text[start..i];
            let mut j = i;
            while j < b.len() && b[j] == b' ' {
                j += 1;
            }
            if KEYWORDS.contains(&w) {
                Span::Keyword
            } else if is_type(w) {
                Span::Type
            } else if b.get(j) == Some(&b'(') || b.get(j) == Some(&b'!') {
                Span::Function
            } else {
                Span::Plain
            }
        } else {
            i += text[i..].chars().next().map_or(1, |c| c.len_utf8());
            Span::Plain
        };
        out.push((start..i, kind));
    }
    out
}

/// Indentation to insert after pressing Enter at the end of `line`:
/// keep the line's indentation, one level more after a `:` or `{`, one
/// level less after `return`, `pass`, `break` or `continue`.
pub fn auto_indent(line: &str) -> String {
    let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let unit = if indent.starts_with('\t') { "\t" } else { "    " };
    let code = line.split('#').next().unwrap_or("").trim_end();
    let word = code.trim_start();
    if code.ends_with(':') || code.ends_with('{') {
        format!("{indent}{unit}")
    } else if ["return", "pass", "break", "continue"].iter().any(|k| word == *k || word.starts_with(&format!("{k} "))) {
        indent.strip_suffix(unit).unwrap_or(&indent).to_string()
    } else {
        indent
    }
}

/// The bracket matching the one at byte `at` (or just before it).
pub fn matching_bracket(text: &str, at: usize) -> Option<(usize, usize)> {
    let b = text.as_bytes();
    let pairs = [(b'(', b')'), (b'[', b']'), (b'{', b'}')];
    let try_at = |i: usize| -> Option<(usize, usize)> {
        let c = *b.get(i)?;
        if let Some(&(open, close)) = pairs.iter().find(|p| p.0 == c) {
            let mut depth = 0i32;
            for (j, &x) in b.iter().enumerate().skip(i) {
                if x == open {
                    depth += 1;
                } else if x == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some((i, j));
                    }
                }
            }
        } else if let Some(&(open, close)) = pairs.iter().find(|p| p.1 == c) {
            let mut depth = 0i32;
            for j in (0..=i).rev() {
                if b[j] == close {
                    depth += 1;
                } else if b[j] == open {
                    depth -= 1;
                    if depth == 0 {
                        return Some((j, i));
                    }
                }
            }
        }
        None
    };
    try_at(at).or_else(|| at.checked_sub(1).and_then(try_at))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub label: String,
    /// What it is: "keyword", "function", "property", "variable", ...
    pub kind: &'static str,
    pub detail: String,
}

/// Names declared in the script (works on unfinished code too).
fn declared(text: &str) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim_start().trim_start_matches("@export ").trim_start();
        let t = if t.starts_with("@export_range") { t.split_once(')').map(|x| x.1.trim_start()).unwrap_or("") } else { t };
        for (kw, kind) in [("var ", "variable"), ("const ", "constant"), ("func ", "function"), ("signal ", "signal"), ("let mut ", "variable"), ("let ", "variable"), ("fn ", "function")] {
            if let Some(rest) = t.strip_prefix(kw) {
                let name: String = rest.chars().take_while(|c| ident_char(*c)).collect();
                if !name.is_empty() && !out.iter().any(|(n, _)| *n == name) {
                    out.push((name, kind));
                }
                break;
            }
        }
    }
    out
}

/// Completions for the word before byte `cursor`: (where the word starts,
/// suggestions). After `Input.` / `Time.` or `x.`, members are suggested.
pub fn completions(text: &str, cursor: usize) -> (usize, Vec<Completion>) {
    let cursor = cursor.min(text.len());
    let before = &text[..cursor];
    let start = before.char_indices().rev().take_while(|(_, c)| ident_char(*c)).last().map(|(i, _)| i).unwrap_or(cursor);
    let prefix = &text[start..cursor];
    let mut out: Vec<Completion> = Vec::new();
    let mut add = |label: &str, kind: &'static str, detail: String| {
        if label.starts_with(prefix) && label != prefix && !out.iter().any(|c| c.label == label) {
            out.push(Completion { label: label.to_string(), kind, detail });
        }
    };
    let dot = before[..start].ends_with('.');
    if dot {
        let obj: String = before[..start - 1].chars().rev().take_while(|c| ident_char(*c)).collect::<String>().chars().rev().collect();
        if obj == "Input" || obj == "Time" {
            for (n, lo, hi, ret) in BUILTINS {
                if let Some(m) = n.strip_prefix(&format!("{obj}.")) {
                    add(m, "function", format!("{n}({}) -> {}", args(*lo, *hi), ret.name()));
                }
            }
        } else {
            for (n, ..) in ["x", "y", "z", "r", "g", "b", "a"].iter().map(|n| (*n, ())) {
                add(n, "property", "component".into());
            }
            for (n, t3, _) in NODE_PROPS {
                add(n, "property", format!("node property: {}", t3.name()));
            }
            for (n, lo, hi, ret) in NODE_METHODS {
                add(n, "function", format!("{n}({}) -> {}", args(*lo, *hi), ret.name()));
            }
            for t in [rail_script::v2::Ty::Vec3, rail_script::v2::Ty::Array, rail_script::v2::Ty::Dict, rail_script::v2::Ty::Str, rail_script::v2::Ty::Signal] {
                for (n, r) in rail_script::v2::compile::value_methods(t) {
                    add(n, "function", format!("{}.{n}() -> {}", t.name(), r.name()));
                }
            }
        }
    } else if !prefix.is_empty() {
        for (n, kind) in declared(text) {
            add(&n, kind, format!("declared in this script ({kind})"));
        }
        for (n, t3, _) in NODE_PROPS {
            add(n, "property", format!("this node's {n}: {}", t3.name()));
        }
        for (n, lo, hi, ret) in NODE_METHODS {
            add(n, "function", format!("{n}({}) -> {}", args(*lo, *hi), ret.name()));
        }
        for (n, lo, hi, ret) in BUILTINS {
            if !n.contains('.') {
                add(n, "function", format!("{n}({}) -> {}", args(*lo, *hi), ret.name()));
            }
        }
        for k in KEYWORDS.iter().take(24) {
            add(k, "keyword", "keyword".into());
        }
        for t in rail_script::v2::Ty::NAMES.iter().chain(["Input", "Time"].iter()) {
            add(t, "type", "type".into());
        }
        for f in rail_script::v2::compile::LIFECYCLE {
            add(f, "function", "lifecycle function".into());
        }
    }
    out.sort_by_key(|c| (c.label.len(), c.label.clone()));
    out.truncate(40);
    (start, out)
}

fn args(lo: u8, hi: u8) -> String {
    match (lo, hi) {
        (0, 0) => String::new(),
        (l, h) if l == h => (1..=l).map(|i| format!("a{i}")).collect::<Vec<_>>().join(", "),
        (l, h) if h >= 9 => format!("{}…", (1..=l).map(|i| format!("a{i}, ")).collect::<String>()),
        (l, h) => format!("{} [up to {h}]", (1..=l.max(1)).map(|i| format!("a{i}")).collect::<Vec<_>>().join(", ")),
    }
}

/// The identifier around byte `at`.
pub fn word_at(text: &str, at: usize) -> Option<(Range<usize>, &str)> {
    let at = at.min(text.len());
    let start = text[..at].char_indices().rev().take_while(|(_, c)| ident_char(*c)).last().map(|(i, _)| i).unwrap_or(at);
    let end = at + text[at..].char_indices().take_while(|(_, c)| ident_char(*c)).last().map(|(i, c)| i + c.len_utf8()).unwrap_or(0);
    (end > start).then(|| (start..end, &text[start..end]))
}

/// Documentation for engine names and keywords (hover docs, Help).
pub fn doc(word: &str) -> Option<&'static str> {
    DOCS.iter().find(|(n, _)| *n == word).map(|(_, d)| *d)
}

pub const DOCS: &[(&str, &str)] = &[
    ("ready", "func ready(): called once, before the node's first frame."),
    ("update", "func update(delta): called every frame. delta is the time since the last frame, in seconds."),
    ("physics_update", "func physics_update(delta): called every frame after update()."),
    ("input", "func input(event): called when an input action is pressed or released. event.action is its name, event.pressed is true or false."),
    ("exit", "func exit(): called when the node leaves the game (scene closed or game stopped)."),
    ("position", "position: where the node is, relative to its parent. Vec3 in 3D (meters), Vec2 in 2D (pixels, y down)."),
    ("rotation", "rotation: the node's rotation in radians (Vec3 in 3D, a float in 2D)."),
    ("rotation_degrees", "rotation_degrees: the node's rotation in degrees (Vec3 in 3D, a float in 2D)."),
    ("scale", "scale: size multiplier (1 = normal). Vec3 in 3D, Vec2 in 2D."),
    ("global_position", "global_position: the node's position in the world (read only)."),
    ("visible", "visible: hide or show the node and its children."),
    ("name", "name: the node's name (read only while the game runs)."),
    ("color", "color: the color of a mesh, sprite or light (Color)."),
    ("print", "print(a, b, ...): writes a line to the Output panel."),
    ("get_node", "get_node(\"path\"): the node at a path relative to this one. \"..\" is the parent. Same as $path."),
    ("get_parent", "get_parent(): this node's parent."),
    ("get_children", "get_children(): an Array of this node's children."),
    ("queue_free", "queue_free(): removes the node at the end of the frame."),
    ("emit", "emit(\"signal\", args...): emits one of this node's signals. Same as signal_name.emit(args...)."),
    ("connect", "connect(\"signal\", node, \"method\"): when this node emits the signal, node.method(args...) is called."),
    ("add_to_group", "add_to_group(\"name\"): puts the node in a group."),
    ("remove_from_group", "remove_from_group(\"name\"): takes the node out of a group."),
    ("is_in_group", "is_in_group(\"name\"): true when the node is in the group."),
    ("get_tree_group", "get_tree_group(\"name\"): an Array of all nodes in the group."),
    ("move_and_collide", "move_and_collide(motion: Vec3) -> bool: moves the node, stopping at other mesh boxes. True when it hit something."),
    ("raycast", "raycast(from: Vec3, to: Vec3) -> Dictionary: {} when nothing is hit, else {\"node\": ..., \"position\": ...}."),
    ("spawn_scene", "spawn_scene(\"res://file.rscn\"): adds a scene next to this node at the end of the frame."),
    ("change_scene", "change_scene(\"res://file.rscn\"): switches to another scene."),
    ("play_sound", "play_sound(\"res://file.wav\"): asks the game to play a sound."),
    ("play_animation", "play_animation(\"name\"): asks the game to play an animation on this node."),
    ("look_at", "look_at(target: Vec3): turns the node so its front (-Z) faces the target."),
    ("wait", "wait(seconds): use with await to pause the function: await wait(0.5)."),
    ("await", "await: pauses the function until a timer ends (await wait(1.0)) or a signal is emitted (await my_signal)."),
    ("Input", "Input.is_action_pressed(\"name\"), Input.is_action_just_pressed(\"name\"), Input.is_action_just_released(\"name\")."),
    ("is_action_pressed", "Input.is_action_pressed(\"name\") -> bool: true while the action's key is held."),
    ("is_action_just_pressed", "Input.is_action_just_pressed(\"name\") -> bool: true only in the frame the key went down."),
    ("is_action_just_released", "Input.is_action_just_released(\"name\") -> bool: true only in the frame the key went up."),
    ("Time", "Time.now() -> float: seconds since the game started."),
    ("Vec2", "Vec2(x, y): a 2D vector. .x .y, .length(), .normalized(), .dot(), .lerp(), .distance_to()."),
    ("Vec3", "Vec3(x, y, z): a 3D vector. .x .y .z, .length(), .normalized(), .dot(), .cross(), .lerp(), .distance_to()."),
    ("Color", "Color(r, g, b[, a]) with 0..1 channels, or Color(\"#FFA11F\"). .r .g .b .a"),
    ("range", "range(n), range(from, to), range(from, to, step): numbers for a for loop."),
    ("len", "len(x): size of an Array, Dictionary or String."),
    ("str", "str(a, b, ...): turns values into text and joins them."),
    ("lerp", "lerp(a, b, t): goes from a (t = 0) to b (t = 1). Works on numbers, Vec2, Vec3 and Color."),
    ("clamp", "clamp(x, min, max): keeps x inside min..max."),
    ("randf", "randf(): a random float from 0 to 1."),
    ("randf_range", "randf_range(min, max): a random float between min and max."),
    ("func", "func name(arg: Type) -> Type: declares a function. The body is indented below."),
    ("var", "var name: Type = value, or var name := value (type inferred)."),
    ("const", "const NAME := value: a value that never changes (folded when compiled)."),
    ("signal", "signal name(arg: Type): declares a signal this node can emit."),
    ("extends", "extends Node3D: says which kind of node the script is for."),
    ("match", "match value: then indented cases like 1, 2: / \"text\": / _: (anything else)."),
    ("export", "@export var name: Type = value: shows the variable in the Inspector; changes are saved in the scene."),
    ("export_range", "@export_range(min, max, step) var name := value: an exported number with a slider."),
];

/// Byte ranges of `query` in `text` (empty query: none).
pub fn find_all(text: &str, query: &str, match_case: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    if match_case {
        return text.match_indices(query).map(|(i, m)| i..i + m.len()).collect();
    }
    let (t, q) = (text.to_lowercase(), query.to_lowercase());
    // Lowercasing can change byte lengths for some scripts; only trust ASCII.
    if t.len() != text.len() {
        return text.match_indices(query).map(|(i, m)| i..i + m.len()).collect();
    }
    t.match_indices(&q).map(|(i, m)| i..i + m.len()).collect()
}

/// Replace every match; returns the new text and the count.
pub fn replace_all(text: &str, query: &str, with: &str, match_case: bool) -> (String, usize) {
    let hits = find_all(text, query, match_case);
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for r in &hits {
        out.push_str(&text[last..r.start]);
        out.push_str(with);
        last = r.end;
    }
    out.push_str(&text[last..]);
    (out, hits.len())
}

/// Byte index where 1-based `line` starts (clamped).
pub fn line_start(text: &str, line: usize) -> usize {
    if line <= 1 {
        return 0;
    }
    text.match_indices('\n').nth(line - 2).map(|(i, _)| i + 1).unwrap_or(text.len())
}

/// Byte index of 1-based (line, column).
pub fn index_of(text: &str, line: usize, col: usize) -> usize {
    let s = line_start(text, line);
    let line_text = &text[s..];
    s + line_text.char_indices().nth(col.saturating_sub(1)).map(|(i, _)| i).unwrap_or(line_text.find('\n').unwrap_or(line_text.len()))
}

/// A `file.rail:line:col` (or `file.rail:line`) location in an Output line.
pub fn parse_location(line: &str) -> Option<(String, usize, usize)> {
    let at = line.find(".rail:")?;
    let start = line[..at].rfind(|c: char| c.is_whitespace() || c == '(' || c == '"').map(|i| i + 1).unwrap_or(0);
    let file = &line[start..at + 5];
    let mut nums = line[at + 6..].split(':').map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>());
    let ln: usize = nums.next()?.parse().ok()?;
    let col: usize = nums.next().and_then(|c| c.parse().ok()).unwrap_or(1);
    Some((file.trim_start_matches("res://").to_string(), ln, col))
}

/// Kind of an Output line: 0 = message, 1 = warning, 2 = error.
pub fn line_kind(line: &str) -> usize {
    if line.contains("ERROR") || line.starts_with("Could not") || line.contains("error:") {
        2
    } else if line.contains("WARNING") || line.contains("Note:") || line.contains("warning") {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        let t = "@export var speed := 1.5 # fast\nfunc update(delta):\n    print(\"hi\", $Child)\n";
        let kinds: Vec<(&str, Span)> = highlight(t).into_iter().filter(|(_, k)| *k != Span::Plain).map(|(r, k)| (&t[r], k)).collect();
        assert!(kinds.contains(&("@export", Span::Annotation)));
        assert!(kinds.contains(&("var", Span::Keyword)));
        assert!(kinds.contains(&("1.5", Span::Number)));
        assert!(kinds.contains(&("# fast", Span::Comment)));
        assert!(kinds.contains(&("update", Span::Function)));
        assert!(kinds.contains(&("\"hi\"", Span::Str)));
        assert!(kinds.contains(&("$Child", Span::Annotation)));
        let total: usize = highlight(t).iter().map(|(r, _)| r.len()).sum();
        assert_eq!(total, t.len(), "spans cover the text");
    }

    #[test]
    fn indent_rules() {
        assert_eq!(auto_indent("func update(delta):"), "    ");
        assert_eq!(auto_indent("    if x: # comment"), "        ");
        assert_eq!(auto_indent("        return"), "    ");
        assert_eq!(auto_indent("    var a = 1"), "    ");
        assert_eq!(auto_indent("\tif a:"), "\t\t");
    }

    #[test]
    fn brackets() {
        let t = "f(a[1], (b))";
        assert_eq!(matching_bracket(t, 1), Some((1, 11)));
        assert_eq!(matching_bracket(t, 12), Some((1, 11)), "just after the closing one");
        assert_eq!(matching_bracket(t, 3), Some((3, 5)));
        assert_eq!(matching_bracket("abc", 1), None);
    }

    #[test]
    fn completion() {
        let t = "@export var speed := 1.0\nfunc update(delta):\n    spe";
        let (start, c) = completions(t, t.len());
        assert_eq!(&t[start..], "spe");
        assert_eq!(c[0].label, "speed");
        let t = "func ready():\n    Input.is_a";
        let (_, c) = completions(t, t.len());
        assert!(c.iter().any(|c| c.label == "is_action_pressed"), "{c:?}");
        let t = "func ready():\n    $Door.queue";
        let (_, c) = completions(t, t.len());
        assert_eq!(c[0].label, "queue_free");
        let t = "func ready():\n    rot";
        assert!(completions(t, t.len()).1.iter().any(|c| c.label == "rotation_degrees"));
        assert!(completions("x", 0).1.is_empty());
    }

    #[test]
    fn docs_and_words() {
        assert!(doc("move_and_collide").unwrap().contains("Vec3"));
        assert_eq!(word_at("a speed b", 4).map(|w| w.1), Some("speed"));
        assert_eq!(word_at("a speed b", 1).map(|w| w.1), Some("a"));
        for (n, ..) in NODE_METHODS {
            assert!(doc(n).is_some(), "every node method has docs: {n}");
        }
        for (n, ..) in NODE_PROPS {
            assert!(doc(n).is_some(), "every node property has docs: {n}");
        }
    }

    #[test]
    fn output_locations() {
        assert_eq!(parse_location("[game] ERROR: scripts/cube.rail:10:27: unknown name"), Some(("scripts/cube.rail".into(), 10, 27)));
        assert_eq!(parse_location("WARNING scripts/a.rail: x"), None);
        assert_eq!(parse_location("at res://b.rail:3"), Some(("b.rail".into(), 3, 1)));
        assert_eq!((line_kind("[game] ERROR: x"), line_kind("WARNING y"), line_kind("hello")), (2, 1, 0));
    }

    #[test]
    fn find_replace_and_lines() {
        let t = "Speed speed SPEED";
        assert_eq!(find_all(t, "speed", false).len(), 3);
        assert_eq!(find_all(t, "speed", true), vec![6..11]);
        assert_eq!(replace_all(t, "speed", "v", false), ("v v v".to_string(), 3));
        let t = "a\nbc\ndef";
        assert_eq!(line_start(t, 3), 5);
        assert_eq!(index_of(t, 3, 2), 6);
        assert_eq!(index_of(t, 9, 1), t.len());
    }
}
