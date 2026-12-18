# Rail architecture

Rail is a general-purpose 2D/3D engine; games, samples and projects live
outside `crates/`.

```
crates/            engine (must not know about any specific game)
  rail-math          vectors (Vec2/3/4), Mat4, Quat, RNG                         (no deps)
  rail-core          fixed timestep, stats, Pool<T>, Events<T>, JobSystem,
                   Profiler, quality tiers, adaptive resolution                 (no deps)
  rail-input         keys, raw input, InputMap (standard + registered actions)    (no deps)
  rail-render        renderer-neutral: Mesh, MeshStore (+ LOD chains), DrawList,
                   FrameDesc, 2D (Image, TextureStore, Sprite, SpriteList,
                   Camera2D, TileMap, BitmapFont), RenderBackend trait
  rail-raster        backend #1, software rasterizer: SoftBackend (3D + 2D),
                   Renderer, framebuffer bands, RasterPool, palette/dither
  rail-render-wgpu   backend #2 (wgpu 31): opt-in crate outside the workspace
  rail-physics       3D: shapes, spatial hash, world + props, character
                   controller, trigger volumes, distance / ball joints
  rail-physics2d     2D: circles + boxes, impulse solver, sensors, raycasts,
                   joints, grid solids, platformer controller
  rail-fx            pooled particles, decals, vertex stains, debris, part
                   damage, per-tier budgets
  rail-camera        camera-mode component: TopDown/FirstPerson blend + ViewIntent
  rail-scene         node tree (transforms, visibility, NodeKind), signals,
                   prefabs, RON scene files (SceneDoc), MeshLibrary resource
                   manager, scene -> DrawList (+ LOD), text maps, level, nav
  rail-assets        Assets<T>, RON/JSON `Value`, importers (PNG via own
                   inflate, OBJ+MTL, glTF/GLB, WAV), FileWatcher hot reload
  rail-audio         SoundId, AudioBackend trait, NullAudio                        (no deps)
  rail-ui            software canvas, 3x5 font, TextBuf, immediate-mode widgets
  rail-script        NodeScript (Rust plugins), Rail Script language, ScriptHost
  rail-runtime       SceneRunner (scene + scripts + resources + hot reload),
                   Project file, run_project() for `rail new` projects
  rail-legacy-editor        scene editor on rail-ui (tree, inspector, gizmos, assets,
                   console, profiler, play/stop, undo/redo, save)
  rail-platform      Platform trait, minifb window (feature `window`), headless
  rail-app           frame loop + AppConfig CLI flags, Engine, Scene trait
  rail-cli           `rail` tool: new, build, export, check, purity, run, bench
games/extraction   sample game #1: raid rules, weapon, AI, loot, bot,
                   humanoids, gore tuning; level in assets/raid.rscn
samples/           cube, cube stress, camera + physics test level, orbits,
                   2D platformer, 3D walk (assets/walk: scene, OBJ, glTF, scripts)
```

## Dependency direction

```
rail-math  rail-core  rail-input  rail-audio  rail-ui           (foundation)
   |        |        |
rail-render   |     rail-camera   rail-platform (+minifb)
   |        |                     |
rail-raster rail-physics rail-physics2d |
   |   \    /                     |
  rail-fx  rail-assets ── rail-scene ── rail-app
              \         |          |
              rail-script ┴── rail-runtime ── rail-legacy-editor
                   games/*, samples/*, projects     rail-cli (standalone tool)
rail-render-wgpu (opt-in, uses wgpu) depends on rail-render + rail-raster
```

Rules:
1. Nothing in `crates/` depends on `games/` or `samples/`. `rail purity`
   (and `tools/check.sh`) scans `crates/` for game vocabulary and fails on any.
2. Engine-defined input actions are the standard set in `rail_input::Action`;
   games add theirs with `InputMap::register` in `Scene::configure_input`.
3. Workspace crates have no third-party dependencies except `rail-platform`
   (minifb, feature `window`). The GPU backend `rail-render-wgpu` is a separate
   opt-in package (own `[workspace]`), so the default build never needs it.
4. `#![forbid(unsafe_code)]` in every crate root plus the workspace lint.
5. No per-frame allocations in steady state: render, physics (2D and 3D),
   fx, scene tree, signals, events, jobs, scripts. Checked with valgrind —
   total allocation counts do not change with run length (raid 3,225;
   walk scene with 2 Rail scripts 1,428; platformer 80; orbits 126). Loading,
   hot reload and the editor allocate.
6. Renderers are driven once per frame with a whole DrawList / SpriteList
   (`RenderBackend::render` / `render_2d`), never one virtual call per mesh.
7. Data files are human-readable RON (`.rscn`, `project.rail`); scripts are
   text (`.rail`); paths inside a project may not leave the project folder.

## Migration log
- Step 0: audit.
- Step 1: engine/game separation (rail-game split; rail-gore → rail-fx; game and
  samples moved out). Deterministic raid identical, timings unchanged.
- Step 2: general structure (rail-app split, rail-render + RenderBackend, scene
  tree with transforms / signals / prefabs, rail-audio, rail-assets, rail-ui,
  rail-cli, orbits sample).
- Step 3: 2D renderer (sprites, textures, tile maps, bitmap text, batching)
  in both the trait and the software backend; wgpu backend #2 as an opt-in
  crate with a comparison tool (`rail-wgpu-check`).
- Step 4: RON data model + JSON, scene files with per-node data, prefabs =
  scene files, MeshLibrary (load once, rebuild in place on change),
  importers (PNG decode with own inflate, OBJ/MTL, glTF/GLB, WAV), polling
  hot reload; the raid level is now `raid.rscn` (identical raid result).
- Step 5: 3D trigger volumes and joints; new rail-physics2d with a
  warm-started impulse solver and a platformer controller.
- Step 6: rail-legacy-editor on the engine's own immediate-mode widgets.
- Step 7: Rust node plugins + Rail Script; rail-runtime; `rail new / build / export`.
- Step 8: frame profiler (F3), dimming folded into vertex colors, per-tier
  fx budgets, mesh LOD chains, culling stats.
- Step 9: 2D platformer and 3D walk samples; docs.
