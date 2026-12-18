//! Turns Rail Script source into tokens, including INDENT / DEDENT /
//! NEWLINE tokens for the indentation-based blocks.

use super::error::{Pos, ScriptError};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    Int(i64),
    Float(f64),
    Str(String),
    /// `@export`, `@export_range`, ...
    Annotation(String),
    /// `$Child/Sub` or `$"Path With Spaces"`.
    NodePath(String),
    Kw(Kw),
    Op(&'static str),
    Newline,
    Indent,
    Dedent,
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kw {
    Func,
    Var,
    Const,
    Signal,
    Extends,
    If,
    Elif,
    Else,
    For,
    In,
    While,
    Match,
    Return,
    Break,
    Continue,
    Pass,
    And,
    Or,
    Not,
    True,
    False,
    Null,
    Await,
    SelfKw,
}

const KEYWORDS: &[(&str, Kw)] = &[
    ("func", Kw::Func),
    ("var", Kw::Var),
    ("const", Kw::Const),
    ("signal", Kw::Signal),
    ("extends", Kw::Extends),
    ("if", Kw::If),
    ("elif", Kw::Elif),
    ("else", Kw::Else),
    ("for", Kw::For),
    ("in", Kw::In),
    ("while", Kw::While),
    ("match", Kw::Match),
    ("return", Kw::Return),
    ("break", Kw::Break),
    ("continue", Kw::Continue),
    ("pass", Kw::Pass),
    ("and", Kw::And),
    ("or", Kw::Or),
    ("not", Kw::Not),
    ("true", Kw::True),
    ("false", Kw::False),
    ("null", Kw::Null),
    ("await", Kw::Await),
    ("self", Kw::SelfKw),
];

/// Every keyword, for syntax colors and autocomplete.
pub fn keywords() -> impl Iterator<Item = &'static str> {
    KEYWORDS.iter().map(|(s, _)| *s)
}

const OPS: &[&str] = &[
    "->", "==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "%=", ":=", "&&", "||", "+", "-", "*", "/", "%", "<", ">", "=", "(", ")", "[", "]", "{", "}", ",", ":", ".", "!",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub pos: Pos,
}

pub fn lex(src: &str) -> Result<Vec<Token>, ScriptError> {
    let mut out: Vec<Token> = Vec::new();
    let mut indents: Vec<usize> = vec![0];
    let mut depth = 0usize; // ( [ { nesting
    let mut indent_char: Option<char> = None;
    for (li, line) in src.lines().enumerate() {
        let line_no = li as u32 + 1;
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        // Leading whitespace.
        let mut width = 0;
        while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
            if depth == 0 {
                match indent_char {
                    None => indent_char = Some(chars[i]),
                    Some(c) if c != chars[i] => {
                        return Err(ScriptError::new(Pos::new(line_no, i as u32 + 1), "this line mixes tabs and spaces for indentation; use only one kind"));
                    }
                    _ => {}
                }
            }
            width += if chars[i] == '\t' { 4 } else { 1 };
            i += 1;
        }
        let rest: String = chars[i..].iter().collect();
        if rest.trim().is_empty() || rest.trim_start().starts_with('#') {
            continue;
        }
        if depth == 0 {
            let cur = *indents.last().expect("never empty");
            let p = Pos::new(line_no, i as u32 + 1);
            if width > cur {
                indents.push(width);
                out.push(Token { tok: Tok::Indent, pos: p });
            } else {
                while width < *indents.last().expect("never empty") {
                    indents.pop();
                    out.push(Token { tok: Tok::Dedent, pos: p });
                }
                if width != *indents.last().expect("never empty") {
                    return Err(ScriptError::new(p, "this line's indentation does not match any block above it"));
                }
            }
        }
        while i < chars.len() {
            let c = chars[i];
            let col = i as u32 + 1;
            let p = Pos::new(line_no, col);
            if c == ' ' || c == '\t' || c == '\r' {
                i += 1;
                continue;
            }
            if c == '#' {
                break;
            }
            if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
                let start = i;
                let mut is_float = false;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                    i += 1;
                }
                if i < chars.len() && chars[i] == '.' && chars.get(i + 1).is_none_or(|d| !d.is_alphabetic() || *d == 'e') {
                    is_float = true;
                    i += 1;
                    while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                        i += 1;
                    }
                }
                if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                    let save = i;
                    i += 1;
                    if i < chars.len() && (chars[i] == '-' || chars[i] == '+') {
                        i += 1;
                    }
                    if i < chars.len() && chars[i].is_ascii_digit() {
                        is_float = true;
                        while i < chars.len() && chars[i].is_ascii_digit() {
                            i += 1;
                        }
                    } else {
                        i = save;
                    }
                }
                let text: String = chars[start..i].iter().filter(|c| **c != '_').collect();
                let tok = if is_float {
                    Tok::Float(text.parse().map_err(|_| ScriptError::new(p, format!("'{text}' is not a valid number")))?)
                } else {
                    Tok::Int(text.parse().map_err(|_| ScriptError::new(p, format!("'{text}' is too big for an int")))?)
                };
                out.push(Token { tok, pos: p });
                continue;
            }
            if c.is_alphabetic() || c == '_' {
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let tok = match KEYWORDS.iter().find(|(k, _)| *k == word) {
                    Some((_, kw)) => Tok::Kw(*kw),
                    None => Tok::Ident(word),
                };
                out.push(Token { tok, pos: p });
                continue;
            }
            if c == '"' || c == '\'' {
                let (s, next) = read_string(&chars, i, line_no)?;
                i = next;
                out.push(Token { tok: Tok::Str(s), pos: p });
                continue;
            }
            if c == '@' {
                let start = i + 1;
                i += 1;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                if name.is_empty() {
                    return Err(ScriptError::new(p, "expected an annotation name after '@', like @export"));
                }
                out.push(Token { tok: Tok::Annotation(name), pos: p });
                continue;
            }
            if c == '$' {
                i += 1;
                let path = if chars.get(i) == Some(&'"') {
                    let (s, next) = read_string(&chars, i, line_no)?;
                    i = next;
                    s
                } else {
                    let start = i;
                    while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '/' || (chars[i] == '.' && chars.get(i + 1) == Some(&'.'))) {
                        if chars[i] == '.' {
                            i += 2;
                        } else {
                            i += 1;
                        }
                    }
                    chars[start..i].iter().collect()
                };
                if path.is_empty() {
                    return Err(ScriptError::new(p, "expected a node path after '$', like $Child or $\"Path/To/Node\""));
                }
                out.push(Token { tok: Tok::NodePath(path), pos: p });
                continue;
            }
            let rest: String = chars[i..].iter().take(2).collect();
            let Some(op) = OPS.iter().find(|o| rest.starts_with(**o)) else {
                return Err(ScriptError::new(p, format!("unexpected character '{c}'")));
            };
            let raw_len = op.len();
            match *op {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                _ => {}
            }
            let op = match *op {
                "&&" => "and",
                "||" => "or",
                "!" => "not",
                o => o,
            };
            out.push(Token { tok: if matches!(op, "and" | "or" | "not") { Tok::Kw(match op { "and" => Kw::And, "or" => Kw::Or, _ => Kw::Not }) } else { Tok::Op(op) }, pos: p });
            i += raw_len;
        }
        if depth == 0 {
            out.push(Token { tok: Tok::Newline, pos: Pos::new(line_no, chars.len() as u32 + 1) });
        }
    }
    let end = Pos::new(src.lines().count() as u32 + 1, 1);
    if depth > 0 {
        return Err(ScriptError::new(out.last().map(|t| t.pos).unwrap_or(end), "a '(' , '[' or '{' is never closed"));
    }
    while indents.len() > 1 {
        indents.pop();
        out.push(Token { tok: Tok::Dedent, pos: end });
    }
    out.push(Token { tok: Tok::Eof, pos: end });
    Ok(out)
}

fn read_string(chars: &[char], start: usize, line: u32) -> Result<(String, usize), ScriptError> {
    let q = chars[start];
    let mut s = String::new();
    let mut i = start + 1;
    while i < chars.len() {
        match chars[i] {
            c if c == q => return Ok((s, i + 1)),
            '\\' => {
                i += 1;
                match chars.get(i) {
                    Some('n') => s.push('\n'),
                    Some('t') => s.push('\t'),
                    Some(c) => s.push(*c),
                    None => break,
                }
            }
            c => s.push(c),
        }
        i += 1;
    }
    Err(ScriptError::new(Pos::new(line, start as u32 + 1), "this text is missing its closing quote"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(src: &str) -> Vec<Tok> {
        lex(src).unwrap().into_iter().map(|t| t.tok).collect()
    }

    #[test]
    fn indentation_becomes_tokens() {
        let t = toks("func f():\n    if x:\n        pass\n    return 1\n");
        let indents = t.iter().filter(|t| **t == Tok::Indent).count();
        let dedents = t.iter().filter(|t| **t == Tok::Dedent).count();
        assert_eq!((indents, dedents), (2, 2));
        assert_eq!(t.last(), Some(&Tok::Eof));
    }

    #[test]
    fn numbers_strings_paths_annotations() {
        let t = toks("@export var a := 1.5e2 + 3 + .5\nvar p = $\"A B/C\"\nvar q = $Child/Sub\nvar s = 'x\\n'");
        assert!(t.contains(&Tok::Annotation("export".into())));
        assert!(t.contains(&Tok::Float(150.0)) && t.contains(&Tok::Int(3)) && t.contains(&Tok::Float(0.5)));
        assert!(t.contains(&Tok::NodePath("A B/C".into())) && t.contains(&Tok::NodePath("Child/Sub".into())));
        assert!(t.contains(&Tok::Str("x\n".into())));
        assert!(t.contains(&Tok::Op(":=")));
    }

    #[test]
    fn brackets_continue_lines_and_errors_have_positions() {
        let t = toks("var a = [1,\n  2,\n  3]\n");
        assert_eq!(t.iter().filter(|t| **t == Tok::Newline).count(), 1);
        let e = lex("var a = \"open\n").unwrap_err();
        assert_eq!((e.pos.line, e.pos.col), (1, 9));
        let e = lex("func f():\n        a\n    b\n").unwrap_err();
        assert_eq!(e.pos.line, 3);
        assert!(lex("func f():\n\ta\n    b\n").is_err(), "tabs and spaces mixed");
        assert!(lex("var x = ?").is_err());
    }
}
