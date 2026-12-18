//! `rail`: the Rail engine command-line tool (cross-platform: Linux, Windows, macOS).
//!
//!   rail check            build (headless + window), test, clippy -D warnings,
//!                       engine purity scan, deterministic headless raid
//!   rail purity           only the engine purity scan
//!   rail run <pkg> [...]  cargo run --release -p <pkg> -- [...]
//!   rail bench [frames]   headless raid benchmark (default 3600 frames)
//!   rail version
//!
//!   rail new <dir> [--engine PATH]   create a project (scene, script, plugin)
//!   rail build                       cargo build --release of the project here
//!   rail export [--target linux|windows|<triple>] [--out DIR]
//!                                  release build + assets → dist/<name>-<target>/
//!                                  and a .zip of it
//!
//! Install: `cargo install --path crates/rail-cli`, or use `cargo run -p rail-cli -- check`.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Words that must never appear in engine crates (game concepts).
/// ("reload" and "extract" are not listed: hot reload and data extraction are
/// legitimate engine terms; "ammo"/"weapon"/"extraction" cover the game ones.)
const FORBIDDEN: &[&str] =
    &["extraction", "weapon", "enemy", "enemies", "loot", "shooter", "raid", "crosshair", "ammo", "headshot", "humanoid", "player"];

mod project;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("new") => return report(project::new_project(&args[1..])),
        Some("build") => return report(project::build(&args[1..])),
        Some("export") => return report(project::export(&args[1..])),
        _ => {}
    }
    let Some(root) = workspace_root() else {
        eprintln!("rail: not inside a Rail workspace (no Cargo.toml with [workspace] found)");
        return ExitCode::FAILURE;
    };
    let ok = match args.first().map(|s| s.as_str()) {
        Some("check") => check(&root),
        Some("purity") => purity(&root),
        Some("run") => match args.get(1) {
            Some(pkg) => {
                let mut c = vec!["run", "--release", "-p", pkg.as_str(), "--"];
                c.extend(args[2..].iter().map(|s| s.as_str()));
                cargo(&root, &c)
            }
            None => {
                eprintln!("usage: rail run <package> [args...]");
                false
            }
        },
        Some("bench") => {
            let frames = args.get(1).cloned().unwrap_or_else(|| "3600".into());
            bench(&root, &frames)
        }
        Some("version") | Some("--version") | Some("-V") => {
            println!("rail {}", env!("CARGO_PKG_VERSION"));
            true
        }
        _ => {
            println!(
                "rail {} — Rail engine tool\n\n  rail new <dir> | build | export [--target linux|windows] [--out DIR]\n  rail check | purity | run <pkg> [args] | bench [frames] | version",
                env!("CARGO_PKG_VERSION")
            );
            args.is_empty()
        }
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn report(r: Result<(), String>) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rail: {e}");
            ExitCode::FAILURE
        }
    }
}

fn workspace_root() -> Option<PathBuf> {
    let mut dir = std::env::current_dir().ok()?;
    loop {
        let toml = dir.join("Cargo.toml");
        if std::fs::read_to_string(&toml).is_ok_and(|s| s.contains("[workspace]")) {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn cargo(root: &Path, args: &[&str]) -> bool {
    println!("$ cargo {}", args.join(" "));
    match Command::new("cargo").args(args).current_dir(root).status() {
        Ok(s) => s.success(),
        Err(e) => {
            eprintln!("rail: cannot start cargo: {e}");
            false
        }
    }
}

fn check(root: &Path) -> bool {
    let steps: &[(&str, &[&str])] = &[
        ("build", &["build", "--release", "--workspace", "--no-default-features"]),
        ("build (window)", &["build", "--workspace", "--all-features"]),
        ("test", &["test", "--workspace", "--no-default-features"]),
        ("clippy", &["clippy", "--workspace", "--all-targets", "--all-features", "--", "-D", "warnings"]),
    ];
    for (name, a) in steps {
        println!("== {name}");
        if !cargo(root, a) {
            eprintln!("rail check: {name} FAILED");
            return false;
        }
    }
    println!("== engine purity");
    if !purity(root) {
        return false;
    }
    println!("== headless raid (deterministic: compare the 'raids' line between commits)");
    if !bench(root, "3600") {
        return false;
    }
    println!("rail check: OK");
    true
}

fn bench(root: &Path, frames: &str) -> bool {
    cargo(
        root,
        &["run", "--release", "-q", "-p", "extraction", "--no-default-features", "--", "--headless", "--frames", frames, "--tier", "high", "--threads", "1", "--res", "640x360"],
    )
}

fn purity(root: &Path) -> bool {
    let mut hits = Vec::new();
    scan_dir(&root.join("crates"), &mut hits);
    if hits.is_empty() {
        println!("engine purity: OK (no game vocabulary in crates/)");
        true
    } else {
        for h in &hits {
            eprintln!("{h}");
        }
        eprintln!("engine purity: FAILED ({} hits)", hits.len());
        false
    }
}

/// Collect `path:line: text` for every forbidden word in .rs/.toml files.
fn scan_dir(dir: &Path, hits: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            // Skip build output and this tool (it has to list the forbidden words).
            if p.file_name().is_some_and(|n| n == "target" || n == "rail-cli") {
                continue;
            }
            scan_dir(&p, hits);
        } else if p.extension().is_some_and(|e| e == "rs" || e == "toml") {
            if let Ok(text) = std::fs::read_to_string(&p) {
                scan_text(&p.display().to_string(), &text, hits);
            }
        }
    }
}

fn scan_text(name: &str, text: &str, hits: &mut Vec<String>) {
    for (i, line) in text.lines().enumerate() {
        let lower = line.to_ascii_lowercase();
        if FORBIDDEN.iter().any(|w| lower.contains(w)) {
            hits.push(format!("{name}:{}: {}", i + 1, line.trim()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanner_flags_game_words_case_insensitively() {
        let mut hits = Vec::new();
        scan_text("a.rs", "fn move_subject() {}\nlet Enemy = 1;\n// the PLAYER", &mut hits);
        assert_eq!(hits.len(), 2);
        assert!(hits[0].starts_with("a.rs:2:"));
    }

    #[test]
    fn this_workspace_is_pure() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut hits = Vec::new();
        scan_dir(&root.join("crates"), &mut hits);
        assert!(hits.is_empty(), "{hits:#?}");
    }
}
