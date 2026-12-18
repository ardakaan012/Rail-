//! `rail-legacy-editor <file.rscn> [--base DIR]` — open a scene in the Rail editor.
//! The base folder (for mesh files and scripts) defaults to the nearest
//! parent folder with a `project.rail`, else the scene's folder.
//! Usual engine options apply (`--tier`, `--res`, `--headless --frames N`).
#![forbid(unsafe_code)]

use rail_app::AppConfig;
use std::path::{Path, PathBuf};

fn main() {
    let cfg = AppConfig::parse(std::env::args().skip(1));
    let Some(scene) = cfg.rest.iter().find(|a| a.ends_with(".rscn")).cloned() else {
        eprintln!("usage: rail-legacy-editor <file.rscn> [--base DIR]");
        std::process::exit(2);
    };
    let scene = PathBuf::from(scene);
    let base = match cfg.arg("--base") {
        Some(b) => PathBuf::from(b),
        None => {
            let mut d = scene.parent().map(Path::to_path_buf).unwrap_or_default();
            let start = d.clone();
            loop {
                if d.join("project.rail").is_file() {
                    break d;
                }
                if !d.pop() {
                    break start;
                }
            }
        }
    };
    let base = if base.as_os_str().is_empty() { PathBuf::from(".") } else { base };
    let mut ed = rail_legacy_editor::Editor::open(&scene, &base).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let mut eng = cfg.engine();
    rail_app::launch(&cfg, &mut eng, &mut ed, |_, _| {});
}
