//! Running the game from the editor: Play starts `rail-run` (built next to
//! the editor) in its own window; Pause and Stop talk to it through its
//! standard input, and everything it prints shows up in Output.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};

pub struct GameProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<String>,
}

/// `rail-run` next to the editor's own executable.
pub fn runner_path() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let p = dir.join(format!("rail-run{}", std::env::consts::EXE_SUFFIX));
    p.exists().then_some(p)
}

impl GameProcess {
    pub fn start(scene: &Path, base: &Path, stats: bool) -> Result<GameProcess, String> {
        let exe = runner_path().ok_or("the game runner (rail-run) was not found next to the editor. Build it with: cargo build -p rail-run")?;
        let mut cmd = Command::new(&exe);
        cmd.arg("--editor").arg("--scene").arg(scene).arg("--base").arg(base).arg("--window").arg("1280x720");
        if stats {
            cmd.arg("--stats");
        }
        cmd.current_dir(base).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            // No extra console window next to the game.
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().map_err(|e| format!("could not start {}: {e}", exe.display()))?;
        let (tx, rx) = channel();
        if let Some(out) = child.stdout.take() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        if let Some(err) = child.stderr.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        let stdin = child.stdin.take();
        Ok(GameProcess { child, stdin, rx })
    }

    /// Lines the game printed since the last call.
    pub fn take_lines(&self) -> Vec<String> {
        self.rx.try_iter().collect()
    }

    /// Still running? (None = exited, with its exit code if any.)
    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn send(&mut self, cmd: &str) {
        if let Some(s) = &mut self.stdin {
            let _ = writeln!(s, "{cmd}");
            let _ = s.flush();
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.send(if paused { "pause" } else { "resume" });
    }

    pub fn stop(&mut self) {
        self.send("stop");
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for GameProcess {
    fn drop(&mut self) {
        if self.running() {
            self.stop();
        }
    }
}
