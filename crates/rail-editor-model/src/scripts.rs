//! Scripts for beginners: ready-made templates, creating the file, and
//! checking for errors as you type.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptTemplate {
    Rotate,
    Controller3D,
    Controller2D,
    Chaser,
    Empty,
}

/// Template files: a `# Template:` line (the label), an `# About:` line (the
/// description), then the script. Kept as data next to this crate.
const ROTATE: &str = include_str!("../templates/rotate.rail");
const CONTROLLER_3D: &str = include_str!("../templates/controller_3d.rail");
const CONTROLLER_2D: &str = include_str!("../templates/controller_2d.rail");
const CHASER: &str = include_str!("../templates/chaser.rail");
const EMPTY: &str = include_str!("../templates/empty.rail");

fn header<'a>(text: &'a str, key: &str) -> &'a str {
    text.lines().find_map(|l| l.strip_prefix(key)).map(str::trim).unwrap_or("")
}

impl ScriptTemplate {
    pub const ALL: [ScriptTemplate; 5] = [ScriptTemplate::Rotate, ScriptTemplate::Controller3D, ScriptTemplate::Controller2D, ScriptTemplate::Chaser, ScriptTemplate::Empty];

    fn file(self) -> &'static str {
        match self {
            ScriptTemplate::Rotate => ROTATE,
            ScriptTemplate::Controller3D => CONTROLLER_3D,
            ScriptTemplate::Controller2D => CONTROLLER_2D,
            ScriptTemplate::Chaser => CHASER,
            ScriptTemplate::Empty => EMPTY,
        }
    }

    pub fn label(self) -> &'static str {
        header(self.file(), "# Template:")
    }

    pub fn description(self) -> &'static str {
        header(self.file(), "# About:")
    }

    pub fn source(self, node: &str) -> String {
        let body: String = self.file().lines().skip(2).map(|l| format!("{l}\n")).collect();
        format!("# Script for “{node}” (Rail Script, see docs/RAIL_SCRIPT_V2.md).\n{body}")
    }
}

/// An error in a script: 1-based line and column (0 = unknown), message,
/// optional hint, and the full text with the source line and a caret.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptError {
    pub line: usize,
    pub col: usize,
    pub message: String,
    pub hint: Option<String>,
}

impl ScriptError {
    /// `message — hint`.
    pub fn text(&self) -> String {
        match &self.hint {
            Some(h) => format!("{} — {h}", self.message),
            None => self.message.clone(),
        }
    }
}

/// Check a script the way the game will load it (either syntax).
pub fn check(src: &str) -> Result<(), ScriptError> {
    if rail_script::v2::is_v2(src) {
        return rail_script::v2::compile_source(src).map(|_| ()).map_err(|e| ScriptError { line: e.pos.line as usize, col: e.pos.col as usize, message: e.message, hint: e.hint });
    }
    match rail_script::compile(src, rail_script::SCENE_NATIVES) {
        Ok(_) => Ok(()),
        Err(e) => {
            let line = e.strip_prefix("line ").and_then(|r| r.split(':').next()).and_then(|n| n.trim().parse().ok()).unwrap_or(0);
            let message = match e.split_once(": ") {
                Some((head, rest)) if head.starts_with("line ") => rest.to_string(),
                _ => e.clone(),
            };
            Err(ScriptError { line, col: 0, message, hint: None })
        }
    }
}

/// Exported variables, signals and functions of a script (empty when it
/// does not compile or uses the older syntax).
pub fn info(src: &str) -> rail_script::v2::ScriptInfo {
    if rail_script::v2::is_v2(src) {
        rail_script::v2::inspect(src).unwrap_or_default()
    } else {
        Default::default()
    }
}

/// Default script path for a node: `scripts/<node_name>.rail`.
pub fn default_path(node: &str) -> String {
    format!("scripts/{}.rail", crate::files::snake(node))
}

/// Write a new script from a template. Does not overwrite: returns
/// Ok(false) when the file already exists (it is then simply used).
pub fn create(base: &Path, rel: &str, template: ScriptTemplate, node: &str) -> Result<bool, String> {
    let path = base.join(rel);
    if path.exists() {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&path, template.source(node)).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_compiles() {
        for t in ScriptTemplate::ALL {
            assert_eq!(check(&t.source("Cube")), Ok(()), "{}", t.label());
        }
    }

    #[test]
    fn errors_carry_line_numbers() {
        let e = check("fn process(dt: f32) {\n    set_rot_y(rot_y() + speed * dt);\n}\n").unwrap_err();
        assert_eq!(e.line, 2);
        assert!(e.message.contains("speed"), "{e:?}");
        let e = check("fn process( {").unwrap_err();
        assert!(e.line <= 1 && !e.message.is_empty());
        let e = check("extends Node3D\n@export var speed := 90.0\nfunc update(delta):\n    rotation_degrees.y += sped * delta\n").unwrap_err();
        assert_eq!((e.line, e.col), (4, 27));
        assert_eq!(e.text(), "unknown name 'sped' — did you mean 'speed'?");
    }

    #[test]
    fn info_lists_exports() {
        let i = info(&ScriptTemplate::Rotate.source("Cube"));
        assert_eq!(i.exports.len(), 1);
        assert_eq!(i.exports[0].name, "speed");
        assert_eq!(i.exports[0].range, Some((0.0, 720.0, 1.0)));
        assert!(info("fn process(dt) {}").exports.is_empty());
    }

    #[test]
    fn creates_once() {
        let d = std::env::temp_dir().join(format!("rail-scripts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let rel = default_path("Cube");
        assert_eq!(rel, "scripts/cube.rail");
        assert_eq!(create(&d, &rel, ScriptTemplate::Rotate, "Cube"), Ok(true));
        assert_eq!(create(&d, &rel, ScriptTemplate::Empty, "Cube"), Ok(false));
        assert!(std::fs::read_to_string(d.join(&rel)).unwrap().contains("rotation_degrees.y += speed * delta"));
    }
}
