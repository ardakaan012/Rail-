#!/usr/bin/env bash
# Rail quality gate: build (headless + window), tests, clippy, engine purity scan,
# and a deterministic headless raid. Run from the workspace root.
# Cross-platform equivalent (also Windows): cargo run -p rail-cli -- check
set -euo pipefail
echo "== build";   cargo build --release --workspace --no-default-features
echo "== build (window)"; cargo build --workspace --all-features
echo "== test";    cargo test --workspace --no-default-features
echo "== clippy";  cargo clippy --workspace --all-targets --all-features -- -D warnings
echo "== engine purity (no game concepts in crates/)"
if grep -rniE "extraction|weapon|enem(y|ies)|loot|shooter|raid|crosshair|ammo|headshot|humanoid|player" crates --include=*.rs --include=*.toml --exclude-dir=rail-cli; then
  echo "FAIL: game vocabulary found in engine crates"; exit 1
fi
echo "== headless raid (deterministic: compare the 'raids' line between commits)"
cargo run --release -q -p extraction --no-default-features -- --headless --frames 3600 --tier high --threads 1 --res 640x360 | grep -E "TOTAL|raids"
echo "OK"
