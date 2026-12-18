# Rail Script (v2)

Rail Script is the language for node scripts (`.rail` files). It reads like
GDScript: blocks are made by indentation, a script belongs to one node and
can use that node's properties directly.

```
extends Node3D

signal coin_collected(value: int)

@export var speed: float = 90.0          # shows in the Inspector
@export_range(0, 10, 0.5) var jump := 4.0
@export var tint: Color = Color(1, 0.6, 0.1)

var turns := 0

func ready():
    print("Hello from ", name)

func update(delta: float):
    rotation_degrees.y += speed * delta
    if Input.is_action_pressed("move_left"):
        position.x -= 2.0 * delta
```

## Lines and blocks

- One statement per line. A block starts after a line ending in `:` and is
  indented (spaces or tabs, the same in the whole block).
- `#` starts a comment.
- Inside `( )`, `[ ]` and `{ }` a statement may continue on the next lines.

## Declarations (top of the script)

| | |
|---|---|
| `extends Node3D` | Optional. Documents the node type the script is for. |
| `signal name(arg: Type, ...)` | A signal this node can emit. |
| `const NAME := value` | A constant (folded at compile time). |
| `var name: Type = value` / `var name := value` | A variable kept between frames. |
| `@export var ...` | Like `var`, and the Inspector shows it. Values changed in the Inspector are saved in the scene. |
| `@export_range(min, max, step) var ...` | An exported number with a slider. |
| `func name(arg: Type, ...) -> Type:` | A function. |

Types: `int`, `float`, `bool`, `String`, `Vec2`, `Vec3`, `Color`,
`Transform`, `Array`, `Dictionary`, `Node`, `NodePath`, `void`. Types are
optional: `var x := 5` infers `int`; values without a known type are checked
when the script runs.

## Lifecycle functions

`ready()` once before the first frame, `update(delta)` every frame,
`physics_update(delta)` every frame after `update`, `input(event)` for each
input action that was pressed or released (`event.action`, `event.pressed`),
`exit()` when the node leaves the game.

## Statements

`var`, assignment (`=`, `+=`, `-=`, `*=`, `/=`), `if / elif / else`,
`while`, `for i in range(10)` / `for x in array`, `match value:` with
patterns `1, 2:` / `"name":` / `_:`, `return`, `break`, `continue`, `pass`,
`await wait(seconds)`, `await signal_name` (a signal of this node).

## Expressions

Numbers (`1`, `2.5`, `1e3`), strings (`"..."`, `'...'`), `true`,
`false`, `null`, arrays `[1, 2]`, dictionaries `{"hp": 3}`,
`and or not`, `== != < <= > >=`, `+ - * / %`, `a[i]`, `a.b`, calls,
`$Child` / `$"Path/To/Node"` (a child node), `self`.

`Vec2`, `Vec3` and `Color` support `+ - *` and `/` with numbers and with each
other, `.x .y .z` (`.r .g .b .a`), `.length()`, `.normalized()`,
`.dot(v)`, `.cross(v)`, `.lerp(v, t)`, `.distance_to(v)`.

## Engine API

Node properties: `position`, `rotation` (radians), `rotation_degrees`,
`scale`, `global_position`, `visible`, `name`, `color` (meshes, sprites,
lights).

| Call | Does |
|---|---|
| `print(a, b, ...)` | Write a line to the Output panel. |
| `get_node("path")`, `$Path` | Find a node by path (relative to this node, `..` = parent). |
| `get_parent()`, `get_children()` | Tree navigation. |
| `add_to_group("g")`, `is_in_group("g")`, `get_tree_group("g")` | Groups. |
| `emit("signal", args...)`, `connect("signal", node, "method")` | Signals. |
| `Input.is_action_pressed("jump")`, `Input.is_action_just_pressed(..)` | Input actions. |
| `move_and_collide(motion: Vec3) -> bool` | Move, stopping at mesh boxes; true when it hit something. |
| `raycast(from: Vec3, to: Vec3) -> Dictionary` | `{}` or `{"node", "position"}` of the first box hit. |
| `spawn_scene("res://enemy.rscn")` | Add a scene as a child of this node's parent (at the end of the frame). |
| `queue_free()` | Remove this node at the end of the frame. |
| `change_scene("res://level2.rscn")` | Switch scenes. |
| `play_sound("res://hit.wav")`, `play_animation("name")` | Requests to the game (shown in Output when the game has no sound or animation player). |
| `wait(seconds)` | For `await`. |
| `sin cos tan atan2 sqrt abs min max clamp lerp floor ceil round sign pow randf randi randf_range deg_to_rad rad_to_deg len str int float range` | Math and helpers. |
| `Time.now()` | Seconds since the game started. |

## Errors

Errors give the file, line and column, show the line with a `^` under the
problem, and suggest a fix where possible:

```
scripts/cube.rail:7:5: unknown name 'sped' — did you mean 'speed'?
    rotation_degrees.y += sped * delta
                          ^
```

A script that runs too long in one call (for example an endless `while`) is
stopped with an error instead of freezing the editor or the game.

## The older syntax

Scripts written in the older brace syntax (`fn process(dt) { ... }`) still
run; they are recognized automatically.
