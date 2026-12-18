# Rail Editor

The editor is a separate program (`crates/rail-editor`, built with eframe/egui).
The game runs in its own program (`crates/rail-run`) and never needs the editor.

## Start

```
cargo build --workspace          # builds the editor AND the game runner (rail-run)
cargo run -p rail-editor       # opens the Project Manager
```

Linux needs the usual windowing libraries (on Arch/CachyOS:
`sudo pacman -S --needed base-devel libxkbcommon wayland libx11 libxcursor libxrandr libxi mesa`).
The first build downloads the egui crates, so it needs internet once.

## First project (3D)

1. Project Manager → **New Project** → name it, keep **3D**, **Create and Edit**.
2. Scene panel → **➕ Add Child Node** → *MeshInstance3D → Cube* → **Create**.
   Add a **Camera3D** and a **DirectionalLight3D** the same way.
3. Select the cube. Press **W** (Move) and drag an arrow in the viewport.
   Inspector → *Material* → pick a color.
4. Inspector → *Script* → **Attach Script…** → *Rotate* → **Create and Attach**.
5. **▶ Play** (F5) opens the game window. **■ Stop** (F8) closes it.
6. **Ctrl+S** saves. Project → *Quit to Project List* → *Recent Projects* → **Open**.

## First project (2D)

Same steps with the **2D** template: add a **Sprite2D**, drag it on the canvas,
**Attach Script… → Move with keys (2D)**, Play, and move it with W A S D or the arrows.

## Viewport controls

| Action | 3D | 2D |
|---|---|---|
| Select | left click | left click |
| Orbit | right drag | – |
| Pan | middle drag or Shift + right drag | right or middle drag |
| Zoom | mouse wheel | mouse wheel |
| Focus selection | F or double-click | double-click empty space: fit |
| Tools | Q Select, W Move, E Rotate, R Scale | drag to move |
| Snap | 📏 Snap button; hold Ctrl to invert | same |

Other shortcuts: Ctrl+Z / Ctrl+Y undo/redo, Ctrl+D duplicate, Delete, F2 rename,
Ctrl+S save, Ctrl+Shift+S save as, Ctrl+N new scene, Ctrl+O open scene, F1 help,
Ctrl+Q quit.

## Inspector

- Every property has a tooltip, a reset arrow when it differs from the
  default, and Copy / Paste / Reset on right-click. Changed values are
  marked with an accent bar.
- Number fields: drag to change (Ctrl = fine, Shift = coarse) or click and
  type a value, with units (`2 m`, `90°`) or math (`2*3`).
- Colors: click the swatch for the picker (square, hue, alpha, hex, RGB/HSV,
  eyedropper, recent colors, project palette saved in project.rail).
- Filter box, pin button, sections remembered per node type, Ctrl+click
  several nodes to edit them together, Node tab with signals and groups.
- `@export` variables of the node's script appear under Script.

## Script editor

Tabs, syntax colors, auto-indent, bracket matching, Ctrl+F find,
Ctrl+H replace, Ctrl+G go to line, Ctrl+Space suggestions (they also appear
while typing), the error underlined as you type, and help when hovering
engine names. The language is described in docs/RAIL_SCRIPT_V2.md.

## Tools

| Shortcut | Tool |
|---|---|
| Ctrl+Shift+P | Command palette: search and run any command |
| Ctrl+P | Quick open any project file |
| Ctrl+Shift+F | Search text in every script |
| F1 | Documentation browser |
| History tab | Every change; click one to go back to it |
| Profiler tab | Frame time graph and draw calls of the running game |
| Output tab | Filter, colors, click an error to open the script at that line |

The editor saves a copy of an unsaved scene every minute
(`.rail_autosave/`) and offers to restore it after a crash. Files dragged
from your file manager onto the editor are copied into the project.
Project Settings has an Input Map (actions and keys) that the game uses.

## Known limits

- The game window lights the scene with a default light; the scene's
  DirectionalLight3D is only used in the editor viewport so far.
- Not built yet: dockable/floating panels, 4-view layout, box select,
  material editor, animation timeline, particles, TileMap, audio buses,
  glTF/OBJ/WAV import settings, Play inside the Game tab, breakpoints and
  stepping in the debugger, multi-cursor editing, curve and gradient
  editors.
- File → Export is not available yet.
- Sprite2D draws a colored rectangle; images come later.
