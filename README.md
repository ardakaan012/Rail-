# Rail: a safe-Rust 2D/3D game engine for weak and strong PCs

Rail is a general-purpose game engine in 100% safe Rust. Its default renderer is
a CPU software rasterizer, so it runs on machines without a usable GPU; a
wgpu backend is available as an opt-in for strong PCs. It has a scene tree
with human-readable scene files, 2D and 3D physics, a scripting language,
an editor, and a CLI that creates, builds and exports projects.

## Hızlı başlangıç (Türkçe)

```
cargo run --release -p extraction                     # örnek oyun 1: raid (pencere)
cargo run --release -p samples -- --scene platformer  # 2D platform oyunu
cargo run --release -p samples -- --scene walk        # 3D yürüme sahnesi (sahne dosyasından)
cargo run --release -p rail-legacy-editor -- samples/assets/walk/main.rscn   # editör
cargo install --path crates/rail-cli                    # `rail` komutunu bir kez kur
rail new ../oyunum                                      # yeni proje (motor klasöründen)
cd ../oyunum && cargo run --release                   # projeyi çalıştır
rail export                                             # dist/oyunum-windows/ + .zip
```

**1080p:** her programa `--window 1920x1080` (ya da `--window 1080p`, `720p`, `1440p`, `4k`) ekle, örn.
`cargo run --release -p extraction -- --window 1080p`. Arayüz yazıları otomatik 3 kat büyür; iç çizim
çözünürlüğü PC'ye göre otomatik ayarlanır (`--res 1920x1080` ile sabitlenir). `rail new` projeleri
`project.rail` içindeki `window: (1920, 1080)` ile açılır.

Çalışırken `.rscn`, `.rail`, `.obj`, `.gltf` dosyalarını kaydedin: oyun kendini
yeniden yükler (hot reload). `--headless --frames N` pencere açmadan ölçer.

## Quick start

```
cargo run --release -p extraction                     # the raid, auto quality tier
cargo run --release -p extraction -- --bot --watch --map games/extraction/assets/raid.rscn
cargo run --release -p samples -- --scene platformer  # also: walk, orbits, test, cube, cubes
cargo run --release -p rail-legacy-editor -- samples/assets/walk/main.rscn
cargo install --path crates/rail-cli && rail new ../mygame   # then: cd ../mygame && cargo run --release / rail export
cargo run -p rail-cli -- check                          # full quality gate
cargo run --release --manifest-path crates/rail-render-wgpu/Cargo.toml   # GPU backend check
```

Layout and rules: [ARCHITECTURE.md](ARCHITECTURE.md).

## Rules and how they are met

| Rule | How |
|---|---|
| Safe Rust only in our crates | Workspace lint `unsafe_code = "forbid"` plus `#![forbid(unsafe_code)]` in every crate (also in generated projects). |
| Never break the build | Every step ran build (headless + window), all tests, `clippy -D warnings`, the demo, and committed. The opt-in wgpu crate is type-checked separately (see below). |
| Weak PCs | Software rasterizer, quality tiers Low/Medium/High/Ultra, adaptive resolution, per-tier fx budgets, mesh LOD, persistent raster thread pool, zero per-frame allocations (valgrind-verified). |
| Strong PCs | More raster threads, Ultra tier, and the wgpu backend #2. |
| Deterministic sim | Fixed 60 Hz steps; the headless raid prints the same line after every commit: `raids 2 \| extracted 1 (banked $3265) \| died 0 \| kills 13 (headshots 5) \| limbs severed 7 \| accuracy 44/166`. |

## Features

**Rendering.** `RenderBackend` trait; backend #1 = software (`rail-raster`): edge functions with a top-left rule, sub-pixel precision, z-buffer, near/guard-band clipping, flat/vertex/unlit shading, fog, visibility cone mask, palette + dither, banded multithreading. 2D: sprites (tinted, rotated, flipped), texture atlases, tile maps, bitmap text, sorting and batching by layer/texture. Backend #2 = `rail-render-wgpu` (offscreen render + read-back; shares the CPU geometry stage).

**Scenes and data.** Node tree (Node3D, MeshInstance, Camera, Light, bodies, Area, Sprite2D, AudioSource, Custom) with transforms, inherited visibility, signals and prefabs. Scene files are RON; any scene file is also a prefab. Nodes carry free-form `data:` (e.g. `Script(file: "x.rail")`, `GridMap(..)`). `MeshLibrary` loads each resource once and rebuilds it in place on change. Importers: PNG (all color types/depths, Adam7), OBJ + MTL, glTF / GLB (embedded or external buffers, node transforms, materials), WAV (PCM 8–32, float). Hot reload of scenes, scripts and model files.

**Physics.** 3D: static boxes/wedges, rigid props, raycasts and sweeps, Q3-style character controller, trigger volumes with enter/exit events, distance and ball joints. 2D: circles and boxes, warm-started impulse solver with friction and restitution, sensors, raycasts, box queries, distance joints, tile-grid solids, platformer controller (coyote time, jump buffer, variable jump, depenetration). Fixed timestep everywhere.

**Scripting.** Rust plugins implement `NodeScript` and are registered by name. **Rail Script** (`.rail` files) is a small safe language that looks like Rust but is easier: no borrow checker, optional types, `let mut`, `fn f(x: f32) -> f32`, `for i in 0..10`, `loop`, `&& ||`, `+=`, `v.y += 1.0`, `println!("{x:.2}")`, methods like `x.sin()` / `v.length()`, `Vec3::new`, tail expressions as return values, and host functions such as `pos`, `set_rot_y`, `action`, `emit`. The older spelling (`var`, `and`, `or`) still loads. Guide (Turkish): `docs/RAIL_SCRIPT.md`. Calls run under an instruction budget and a depth limit, so runaway scripts report an error instead of freezing the game. Script errors go to the console and never crash the program.

**Editor** (`rail-legacy-editor`, built on the engine's own UI so it runs on weak PCs too).
- *Scene:* tree with search and drag-and-drop re-parenting (world position kept), multi-select (Ctrl+click), copy / paste / duplicate (node data included), scene tabs (several scenes open, undo per tab).
- *Viewport:* fly camera (right mouse + WASD, Q/E down/up, Shift faster; Alt + right mouse orbits; wheel zooms), ground grid, wireframes for cameras, lights, areas and selected bounds, move/rotate/scale gizmo on every selected node in world or local axes (Ctrl = snap 0.5 m / 15° / 0.1), click picking, 2D view (XY plane) with Sprite2D rectangles.
- *Inspector:* click-to-rename, click-to-type or drag number fields, kind properties, editable parameters of built-in meshes (every user updates), script section.
- *Content:* built-in cube / sphere / ramp / plane, model import and prefab instancing from the FILES tab, SAVE PREFAB, tile painter for `GridMap` nodes (pen, fill, erase, resize; the raid level can be painted).
- *Scripts:* NEW SCRIPT from a template, attach a file or a Rust plugin by name, built-in Rail Script code editor (syntax colors, error line highlighted, saved files hot-reload while playing), live script variables while playing.
- *Play:* play / pause / step / stop (stop restores the edited scene), through the scene's camera with the game's input.
- *Project tab:* scenes list, `project.rail` settings, RUN GAME (`cargo run --release`) and EXPORT (`rail export`) with output in the console; console, profiler, files.
- Shortcuts: Ctrl+Z / Ctrl+Y, Ctrl+S (also saves the open script), Ctrl+C / V / D, Delete, Escape, F, 1/2/3. At 1080p the editor uses a 2× UI (960×540 workspace).

**CLI** (`rail`). `new` creates a project (Cargo package + `project.rail` + scene + a Rail Script + a Rust plugin). `build` runs a release build. `export [--target linux|windows]` copies the binary and assets into `dist/<name>-<target>/` and writes a `.zip`. Engine tools: `check`, `purity`, `run`, `bench`.

## Samples
- `games/extraction`: tactical extraction game; top-down ⇄ first-person camera, AI, loot, pooled gore; level from `raid.rscn`.
- `samples --scene platformer`: 2D tile map, crates, coins, spikes, flag; autopilot in headless runs.
- `samples --scene walk`: 3D level made of data (built-in meshes + OBJ arch + glTF trees + 2 Rail Scripts + goal Area); colliders come from the scene.
- `samples --scene orbits | test | cube | cubes`: scene tree/signals/prefabs, camera + physics test, raster stress.

## Output resolution
`--window WxH` (or `720p`, `1080p`, `1440p`, `4k`) sets the window / output size, default 640×360. The HUD and the editor draw on a canvas scaled by an integer factor (3× at 1080p, at least 640×360 logical pixels), so text stays sharp and layouts keep working. The internal render resolution is a fraction of the output (quality tier + adaptive scaling), or fixed with `--res`. Mouse motion is resolution-independent. Projects set `window: (1920, 1080)` in `project.rail`.

At 1080p with every pixel rendered (`--res 1920x1080`) the raid takes 17.8 ms/frame on 1 thread and 10.4 ms on 2 threads on the test VM. With `--tier high` the adaptive scaler keeps it near budget on its own.

## Measured frame times
Release build, 2-core cloud VM, 640×360 internal resolution, headless, CPU ms per frame (avg).

| Scene | 1 thread | 2 threads |
|---|---|---|
| raid (2 min autopilot) | 3.13 | 2.18 |
| 3D walk (scene file + scripts) | 1.03 | 0.80 |
| 2D platformer | 0.75 | 0.93 (2D pass is not banded-parallel yet) |
| editor (walk scene open) | 1.75 | – |
| test (camera + physics) | 1.50 | 1.01 |
| 300 cubes | 1.63 | 1.21 |
| orbits (scene tree) | 0.34 | 0.30 |

The raid is 4–8 % faster than at the end of Step 2 on the same machine (A/B, alternating runs). Press F3 in any window for the per-zone profiler.

## Verification
`cargo test --workspace`: **155 tests**, plus 3 in the wgpu crate. `clippy -D warnings` is clean, and the purity scan reports 0 hits. Valgrind confirms there are no per-frame allocations. Tests cover the parsers and importers (the PNG/zlib/glTF test files come from Python's zlib and from hand-built buffers), scene save→load round trips, hot reload of scenes, scripts and meshes, the solvers, the controllers, triggers and joints, the Rail Script language and its limits, the editor (selection, field drags, gizmo drags, undo/redo, play/stop, save), `rail new` → build → run → `export` → zip, and autopilots that must finish the raid, the platformer and the walk.

## What was not verified here
- **wgpu backend.** Written against the docs.rs signatures of wgpu 31.0.1 and type-checked against a local API stub (no network or GPU here). Run `cargo run --release --manifest-path crates/rail-render-wgpu/Cargo.toml` on your PC. It renders the same scene with both backends, prints the timings and the pixel difference, and writes `wgpu_soft.png` / `wgpu_gpu.png`.
- **Window.** The real minifb window was compile-checked against an API stub; run the samples on Windows to confirm.
- **Export to Windows from Linux** needs `rustup target add x86_64-pc-windows-gnu` plus mingw. On Windows, `rail export` builds natively.

## Known limitations
- No ogg/vorbis decoder (convert to WAV). Audio output is still a stub backend.
- The editor UI uses the 3×5 pixel font (upper-case; Turkish letters are shown without accents). Mesh parameter edits are not part of undo.
- The wgpu backend reads frames back to the CPU (it is window-agnostic). Direct surface presentation will come with a winit platform backend.
- 2D boxes are axis-aligned (no rotation). 3D props collide as AABBs with OBB depenetration.
- glTF: textures, skins and animations are not imported yet.
- Android/iOS: implement `rail_platform::Platform`. No other crate depends on the OS.
