//! One-time migration of projects made before the engine was renamed to Rail.
//!
//! Old projects use `project.ron`, `.scene` scene files and `.ekr` / `.eks`
//! script files. Opening such a project converts it once:
//! - `project.ron` becomes `project.rail`, `*.scene` become `*.rscn`, and
//!   scripts become `*.rail`;
//! - file references inside the project and scene files are updated;
//! - the original files are moved to `.rail_migration_backup/`, which the
//!   FileSystem panel hides, so nothing is lost.
//!
//! The file contents themselves (RON text, script code) do not change format.
//! This module is the only place that still knows the old file names.

use std::path::{Path, PathBuf};

/// Old project file name.
pub const LEGACY_PROJECT_FILE: &str = "project.ron";
/// Old scene file extension.
pub const LEGACY_SCENE_EXT: &str = "scene";
/// Old script file extensions.
pub const LEGACY_SCRIPT_EXTS: [&str; 2] = ["ekr", "eks"];
/// Where the original files are kept after a migration.
pub const BACKUP_DIR: &str = ".rail_migration_backup";

/// Does `dir` still use the old file names (and has no `project.rail`)?
pub fn needs_migration(dir: &Path) -> bool {
    if dir.join(crate::project::PROJECT_FILE).is_file() {
        return false;
    }
    dir.join(LEGACY_PROJECT_FILE).is_file() || legacy_files(dir).iter().any(|(_, to)| to.extension().is_some_and(|e| e == "rscn"))
}

/// The new name for an old file, or `None` if the file keeps its name.
fn new_name(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    if name.eq_ignore_ascii_case(LEGACY_PROJECT_FILE) {
        return Some(path.with_file_name(crate::project::PROJECT_FILE));
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if ext == LEGACY_SCENE_EXT {
        Some(path.with_extension("rscn"))
    } else if LEGACY_SCRIPT_EXTS.contains(&ext.as_str()) {
        Some(path.with_extension("rail"))
    } else {
        None
    }
}

/// Every old file in the project as (old path, new path), sorted.
fn legacy_files(dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut out = Vec::new();
    collect(dir, 0, &mut out);
    out.sort();
    out
}

fn collect(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, PathBuf)>) {
    if depth > 8 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            if !name.starts_with('.') && name != "target" && name != "dist" {
                collect(&path, depth + 1, out);
            }
        } else if let Some(to) = new_name(&path) {
            out.push((path, to));
        }
    }
}

/// Update file references inside a project or scene file.
pub fn rewrite_references(text: &str) -> String {
    let mut t = text.to_string();
    for (old, new) in [(".scene\"", ".rscn\""), (".ekr\"", ".rail\""), (".eks\"", ".rail\"")] {
        t = t.replace(old, new);
    }
    t
}

/// Convert the project in `dir` if it uses the old file names. Returns one
/// line per converted file ("old -> new"); empty when nothing was needed.
pub fn migrate(dir: &Path) -> Result<Vec<String>, String> {
    if !needs_migration(dir) {
        return Ok(Vec::new());
    }
    let backup = dir.join(BACKUP_DIR);
    let mut report = Vec::new();
    for (from, to) in legacy_files(dir) {
        let rel = |p: &Path| p.strip_prefix(dir).unwrap_or(p).to_string_lossy().replace('\\', "/");
        if to.exists() {
            report.push(format!("{} kept: {} already exists", rel(&from), rel(&to)));
            continue;
        }
        let bytes = std::fs::read(&from).map_err(|e| format!("{}: {e}", from.display()))?;
        let is_script = to.extension().is_some_and(|e| e == "rail") && to.file_name().is_some_and(|n| n != crate::project::PROJECT_FILE);
        let data = match String::from_utf8(bytes) {
            Ok(text) if !is_script => rewrite_references(&text).into_bytes(),
            Ok(text) => text.into_bytes(),
            Err(e) => e.into_bytes(),
        };
        std::fs::write(&to, data).map_err(|e| format!("{}: {e}", to.display()))?;
        let keep = backup.join(from.strip_prefix(dir).unwrap_or(&from));
        if let Some(parent) = keep.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::rename(&from, &keep).map_err(|e| format!("{}: {e}", from.display()))?;
        report.push(format!("{} -> {}", rel(&from), rel(&to)));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rail_migrate_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("scripts")).unwrap();
        d
    }

    #[test]
    fn converts_an_old_project_once() {
        let d = temp("old");
        std::fs::write(d.join(LEGACY_PROJECT_FILE), "Project(name: \"Old\", main_scene: \"main.scene\", window: (1280, 720))").unwrap();
        std::fs::write(d.join("main.scene"), "Scene(name: \"Main\", nodes: [(name: \"Main\", kind: Node3D, data: Script(file: \"scripts/spin.ekr\"))])").unwrap();
        std::fs::write(d.join("scripts/spin.ekr"), "fn process(dt) { }").unwrap();
        std::fs::write(d.join("scripts/old.eks"), "fn ready() { }").unwrap();
        assert!(needs_migration(&d));

        let report = migrate(&d).unwrap();
        assert_eq!(report.len(), 4, "{report:?}");
        let project = std::fs::read_to_string(d.join("project.rail")).unwrap();
        assert!(project.contains("main_scene: \"main.rscn\""), "{project}");
        let scene = std::fs::read_to_string(d.join("main.rscn")).unwrap();
        assert!(scene.contains("scripts/spin.rail"), "{scene}");
        assert!(d.join("scripts/spin.rail").is_file() && d.join("scripts/old.rail").is_file());
        assert!(!d.join("main.scene").exists(), "originals move to the backup");
        assert!(d.join(BACKUP_DIR).join("main.scene").is_file());
        assert!(d.join(BACKUP_DIR).join("scripts/spin.ekr").is_file());

        // The converted project opens normally and is not migrated again.
        let info = crate::project::ProjectInfo::load(&d).unwrap();
        assert_eq!(info.main_scene, "main.rscn");
        assert!(crate::scene::EditScene::open(info.main_scene_path(), &d).is_ok());
        assert!(!needs_migration(&d));
        assert!(migrate(&d).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn new_projects_are_left_alone() {
        let d = temp("new");
        std::fs::write(d.join("project.rail"), "Project(name: \"New\", main_scene: \"main.rscn\")").unwrap();
        std::fs::write(d.join("notes.txt"), "hi").unwrap();
        assert!(!needs_migration(&d));
        assert!(migrate(&d).unwrap().is_empty());
        assert!(d.join("notes.txt").is_file());
        let _ = std::fs::remove_dir_all(&d);
    }
}
