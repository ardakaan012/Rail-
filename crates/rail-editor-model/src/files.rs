//! The project's files, for the FileSystem panel.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Folder,
    Scene,
    Script,
    Image,
    Model,
    Sound,
    Project,
    Other,
}

impl FileKind {
    pub fn of(name: &str) -> FileKind {
        let l = name.to_ascii_lowercase();
        let ext = l.rsplit('.').next().unwrap_or("");
        if l == "project.rail" || l == crate::migrate::LEGACY_PROJECT_FILE {
            return FileKind::Project;
        }
        match ext {
            "rscn" => FileKind::Scene,
            "rail" => FileKind::Script,
            "png" => FileKind::Image,
            "obj" | "gltf" | "glb" => FileKind::Model,
            "wav" => FileKind::Sound,
            _ => FileKind::Other,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileEntry {
    /// Path relative to the project folder, with `/` separators.
    pub rel: String,
    pub name: String,
    pub depth: usize,
    pub kind: FileKind,
}

impl FileEntry {
    pub fn is_dir(&self) -> bool {
        self.kind == FileKind::Folder
    }
    pub fn abs(&self, root: &Path) -> PathBuf {
        root.join(&self.rel)
    }
}

/// Folders the panel never shows (build output, version control, editor data).
fn skipped(name: &str) -> bool {
    name.starts_with('.') || name == "target" || name == "dist" || name == "node_modules"
}

/// All files and folders under `root`, folders first, then by name.
/// At most `limit` entries.
pub fn list_project(root: &Path, limit: usize) -> Vec<FileEntry> {
    let mut out = Vec::new();
    walk(root, root, 0, &mut out, limit);
    out
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<FileEntry>, limit: usize) {
    if depth > 8 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut items: Vec<(bool, String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if skipped(&name) {
                return None;
            }
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            Some((is_dir, name, e.path()))
        })
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    for (is_dir, name, path) in items {
        if out.len() >= limit {
            return;
        }
        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let kind = if is_dir { FileKind::Folder } else { FileKind::of(&name) };
        out.push(FileEntry { rel, name, depth, kind });
        if is_dir {
            walk(root, &path, depth + 1, out, limit);
        }
    }
}

/// Every scene file in the project (relative paths).
pub fn scenes(root: &Path) -> Vec<String> {
    list_project(root, 20_000).into_iter().filter(|e| e.kind == FileKind::Scene).map(|e| e.rel).collect()
}

/// Folders of the project (relative, "" = the project folder itself).
pub fn folders(root: &Path) -> Vec<String> {
    let mut v = vec![String::new()];
    v.extend(list_project(root, 20_000).into_iter().filter(|e| e.is_dir()).map(|e| e.rel));
    v
}

/// A file name made safe: letters, digits, `_`, `-`, `.` only.
pub fn safe_file_name(name: &str) -> String {
    let s: String = name.trim().chars().map(|c| if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' { c } else { '_' }).collect();
    if s.is_empty() || s.chars().all(|c| c == '.') {
        "untitled".into()
    } else {
        s
    }
}

/// `snake_case` version of a node name, for default file names.
pub fn snake(name: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = name.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        // A new word starts at an uppercase letter after a lowercase one
        // ("MyNode" -> my_node), but not after a digit ("Sprite2D" -> sprite2d).
        if c.is_uppercase() && i > 0 && chars[i - 1].is_lowercase() && !out.ends_with('_') {
            out.push('_');
        }
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let t = out.trim_matches('_').to_string();
    if t.is_empty() {
        "node".into()
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_folders_first_and_skips_hidden() {
        let d = std::env::temp_dir().join(format!("rail-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("scripts")).unwrap();
        std::fs::create_dir_all(d.join(".git")).unwrap();
        std::fs::create_dir_all(d.join("target")).unwrap();
        std::fs::write(d.join("main.rscn"), "x").unwrap();
        std::fs::write(d.join("project.rail"), "x").unwrap();
        std::fs::write(d.join("scripts/spin.rail"), "x").unwrap();
        let l = list_project(&d, 100);
        let names: Vec<(&str, usize, FileKind)> = l.iter().map(|e| (e.rel.as_str(), e.depth, e.kind)).collect();
        assert_eq!(names, [("scripts", 0, FileKind::Folder), ("scripts/spin.rail", 1, FileKind::Script), ("main.rscn", 0, FileKind::Scene), ("project.rail", 0, FileKind::Project)]);
        assert_eq!(scenes(&d), ["main.rscn"]);
        assert_eq!(folders(&d), ["", "scripts"]);
        assert_eq!(snake("DirectionalLight3D"), "directional_light3d");
        assert_eq!(snake("Sprite2D"), "sprite2d");
        assert_eq!(snake("MyNode"), "my_node");
        assert_eq!(snake("Cube 2"), "cube_2");
        assert_eq!(safe_file_name(" my level?.rscn"), "my_level_.rscn");
        assert_eq!(FileKind::of("Tree.GLB"), FileKind::Model);
    }
}
