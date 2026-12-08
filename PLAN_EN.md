# Plan: Native CAD with a Blender Feel

As of December 7, 2026. No name yet, no code yet.

**Order of work:** First, the existing UI framework is checked against Section 4. Work on the CAD itself starts only once the gaps are known and decided on. The starter prompt for Claude Code is in Section 12.

---

## 1. Goal

A free CAD program that handles like Blender, responds instantly and uses almost no resources. The benchmark is a complete, movable Iron Man-style suit: organic outer shape, precise mechanics inside, joints, assemblies, 3D printing.

### Fixed decisions

- Native. No browser, no WebView, no Electron, no server. Fully usable offline.
- Rust and raw Vulkan.
- Own code for geometry, renderer, solvers and UI. No OpenCASCADE, no third-party CAD kernel.
- The existing in-house UI framework is the basis of the interface.
- Camera and selection work like Blender.
- Meshes from Blender can be imported and edited further with CAD features.
- Parts, assemblies and joints.

### Proposals, not yet decided

- Windows and Linux first, Mac later (Vulkan only runs there through a translation layer).
- Thin third-party layers only for windowing (`winit`) and Vulkan bindings (`ash`), unless the in-house libraries already cover them.
- Shaders in GLSL, compiled to SPIR-V at build time.
- The kernel starts as a mesh kernel with surface knowledge (Section 6). Exact surfaces follow later.

### Out of scope for now

CAM, FEM, technical drawings, cloud, multi-user, photorealistic rendering, plugin system.

---

## 2. Performance budgets

Measured for every version. If a feature breaks a budget, it does not go in as is.

| What | Target |
|---|---|
| Program size | < 20 MB |
| Launch to usable | < 0.5 s |
| RAM, empty project | < 100 MB including graphics driver |
| 1M triangles, render data | approx. 25 MB |
| 1M triangles, everything (kernel, search tree, rendering) | < 100 MB additional |
| CPU and GPU when idle | almost 0%, no redraw without a reason |
| Camera and moving objects | full refresh rate |
| Input to image | at most 2 frames |
| Dragging a hole diameter, simple part | < 16 ms per step |
| Dragging a hole diameter, mesh with 100,000 triangles | < 100 ms per step |

The UI alone should stay under 2 ms of CPU time per drawn frame.

---

## 3. Interaction

### 3.1 Camera

| Input | Effect |
|---|---|
| Middle mouse + drag | Orbit |
| Shift + middle mouse | Pan |
| Scroll | Zoom to cursor |
| Ctrl + middle mouse | Smooth zoom |
| Numpad 1 / 3 / 7 | Front / right / top, with Ctrl the opposite side |
| Numpad 5 | Perspective or orthographic |
| Numpad period | Frame selection |
| Alt + left mouse (option) | Orbit without a middle button; conflicts with Alt + click, which then needs a replacement key |

The pivot is the selection. With nothing selected, it is the point under the cursor.

### 3.2 Selection

**Normal:**

- Click replaces the selection.
- Shift + click adds to it or removes from it.
- Clicking empty space clears it.
- `B` box select, `A` select all.
- `1` / `2` / `3` vertices, edges, faces. `4` whole bodies.
- Alt + click selects the connected edge chain.
- Before the click, whatever would be hit is highlighted.

**Inside a tool (for example fillet):** Clicks collect, a second click removes. Confirming or cancelling clears the collection.

### 3.3 Modal tools

This is the core of the Blender feel. Press a key, move the mouse, optionally type, confirm:

```
G  X  20  Enter        move 20 mm in X
G  Shift+Z             move in the XY plane only
R  Z  45               rotate 45 degrees around Z
E  width/2             extrude using a formula
```

- Left click or Enter confirms, right click or Esc cancels.
- Ctrl toggles snapping, Shift gives fine steps.
- Numbers, units (`2cm`), formulas and parameter names are allowed everywhere.
- While a tool is running, number keys belong to its input and not to the selection mode.
- After confirming, a small panel stays open where the values can still be changed.

### 3.4 What `G` moves

| Selected | Effect |
|---|---|
| Face | Push/pull, edits the existing feature where possible |
| Body | Moves the body within the part |
| Part without a joint | Free placement |
| Part with a joint | Moves only along the permitted degrees of freedom |

### 3.5 Keys, first proposal

| Key | Function | Key | Function |
|---|---|---|---|
| `G` `R` `S` | Move, rotate, scale | `Tab` | Enter / leave sketch or part editing |
| `E` | Extrude | `Shift+A` | Add |
| `I` | Inset face | `Shift+D` | Independent copy |
| `Ctrl+B` | Fillet or chamfer | `Alt+D` | Linked instance |
| `J` | Place joint | `H` / `Alt+H` | Hide / show all |
| `D` | Add dimension | Numpad `/` | Isolate |
| `X` | Delete | `Z` | Display menu |
| `N` | Properties | `F3` | Command search |

`S` scales imported meshes freely. For parametric bodies it creates a separate scale feature, so that dimensions are never silently falsified.

---

## 4. UI framework requirements

**This is the checklist for the first Claude Code session.** "From" names the milestone in Section 8 by which the feature is needed at the latest.

### 4.1 Integration and rendering

| ID | Requirement | From | Met when |
|---|---|---|---|
| R1 | UI draws into a Vulkan device owned by the app, or exposes its own | M1 | UI and 3D scene use the same device and the same frame |
| R2 | 3D viewport as a UI area | M1 | Scene appears in the rectangle, UI sits transparently on top |
| R3 | Redraw only on demand | M1 | 0 frames are drawn when idle |
| R4 | Redraw can be triggered from outside | M1 | A worker thread can safely wake the UI |
| R5 | Clipping, layers, alpha | M1 | Popups sit correctly above panels and viewport |
| R6 | Few draw calls, no constant allocations | M1 | An unchanged layout allocates nothing per frame |
| R7 | DPI scaling, including when switching monitors | M1 | Sharp at 100, 150 and 200% |
| R8 | Handle swapchain and device loss | M1 | Minimize, resize and standby without a crash |
| R9 | Multiple windows | M5 | Viewport can be dragged to a second monitor |

### 4.2 Input

| ID | Requirement | From | Met when |
|---|---|---|---|
| E1 | All mouse buttons, wheel, high-resolution scrolling | M1 | Middle button + Shift / Ctrl / Alt are told apart |
| E2 | Clear rule for who receives an event | M1 | Scrolling over a panel never zooms the viewport |
| E3 | **Modal input** | M1 | A tool receives all events until it ends |
| E4 | Capture the cursor and wrap it at the edge | M1 | Endless dragging without getting stuck at the screen edge |
| E5 | Context-dependent shortcuts | M1 | `E` means something different in a sketch than in a part |
| E6 | Text focus beats shortcuts | M1 | `G` in a text field types a g |
| E7 | Key position and character kept separate | M1 | Shortcuts and decimal comma work on a German keyboard |
| E8 | Raw mouse movement without delay | M1 | No event is lost, the latest state counts for each frame |
| E9 | Clipboard, dropping files in | M2 | Drag an STL from the file manager into the viewport |
| E10 | Freely assignable shortcuts, conflicts are shown | M4 | Change takes effect without a restart |
| E11 | 3D mouse | M6 | Optional |

### 4.3 Layout

| ID | Requirement | From | Met when |
|---|---|---|---|
| L1 | Movable dividers between areas | M1 | Resizing without any flicker |
| L2 | Collapsible panels | M1 | `N` shows and hides the properties |
| L3 | Split, join and switch areas as in Blender | M3 | Any area can show any editor |
| L4 | Tabs and docking | M4 | Optional if L3 is enough |
| L5 | Save and load layout | M3 | Everything looks the same after a restart |
| L6 | Scroll areas, nested | M1 | Behaves predictably |
| L7 | Full screen for one area | M3 | `Ctrl+Space` over an area |

### 4.4 Widgets

| ID | Requirement | From | Met when |
|---|---|---|---|
| W1 | **Number field** | M1 | Drag changes, double-click types, Shift fine, Ctrl in steps |
| W2 | Formulas, units and parameters in the number field | M3 | `width/2 + 3mm` shows a result or an error |
| W3 | Live preview with only one undo step | M1 | A drag creates one entry, Esc restores the old value |
| W4 | Text field with cursor, selection, undo | M1 | Behaves like the operating system's |
| W5 | Button, toggle, checkbox, segmented control, dropdown | M1 | Fully usable by keyboard |
| W6 | Context menu and nested menus | M1 | Does not close on diagonal mouse movement |
| W7 | Pie menu | M3 | Opens at the cursor, select by direction and release |
| W8 | Command search | M3 | Typing filters, Enter runs, shortcuts are shown alongside |
| W9 | **Tree view**, virtualized | M3 | 10,000 entries run smoothly, rename, drag and drop, multi-select |
| W10 | Feature list with status display | M3 | Error, suppressed, computing; order can be changed |
| W11 | Parameter table | M4 | Name, formula, value, unit editable in place |
| W12 | Slider with limits | M5 | Joint angle with visible stops |
| W13 | Timeline | M5 | Set a pose and play between poses |
| W14 | Tooltips with shortcut | M1 | Delay is adjustable |
| W15 | Messages and progress, non-blocking | M2 | A long computation is visible and can be cancelled |
| W16 | File dialog | M2 | System dialog or custom |
| W17 | Color picker | M3 | For part colors |

### 4.5 Viewport overlays

| ID | Requirement | From | Met when |
|---|---|---|---|
| V1 | Text and widgets at 3D positions | M1 | Follow the model without jitter or offset |
| V2 | Anti-aliased lines, arcs, arrows, dashed lines | M1 | Width in pixels, sharp at every zoom level |
| V3 | Status line for the active tool | M1 | Shows axis, value and available keys |
| V4 | Editable dimensions directly on the model | M3 | Double-clicking a dimension opens a number field |
| V5 | Gizmos and handles | M1 | Same size at every zoom level, with a hover state |
| V6 | Icons for sketch constraints and joints | M3 | Selectable, do not overlap into an unreadable mess |
| V7 | Snap points and guide lines | M3 | Appear in the same frame as the cursor |

### 4.6 Text and appearance

| ID | Requirement | From | Met when |
|---|---|---|---|
| T1 | Sharp text at small sizes | M1 | 11 to 13 px is easy to read |
| T2 | Tabular digits | M1 | Values do not jump around while dragging |
| T3 | Umlauts, ø, °, ±, µ, ² | M1 | Displayed and entered correctly |
| T4 | Theme through central values | M1 | Colors, spacing and radii in one place |
| T5 | Vector icons | M1 | Sharp at any scale |
| T6 | Animations are short and can be turned off | M3 | No input waits for an animation |
| T7 | German and English | M4 | All text in one place |

### 4.7 The five critical points

Without these, starting M1 is not worthwhile: **R1/R2** (shared device, viewport), **R3** (idle), **E3** (modal input), **E4** (cursor capture), **W1/W3** (number field with clean undo).

---

## 5. Architecture

```
app            window, tools, key bindings
 ├─ ui         existing UI framework
 ├─ render     Vulkan, viewport, picking
 ├─ io         STL, 3MF, OBJ, PLY, project file, later STEP
 └─ doc        document, features, parameters, undo
     ├─ sketch     2D constraints and solver
     ├─ assembly   joints, kinematics, collision
     └─ kernel     geometry
         └─ math   vectors, intervals, exact predicates
```

Rules:

- Dependencies only point downward. `kernel` knows nothing about Vulkan or UI.
- Everything from `doc` down runs without a window and is therefore testable.
- Every change is a command. That provides undo, command search and later scripting from a single source.
- Every new third-party library needs a written justification.

**Threads:** The main thread only handles input, UI and drawing. The kernel computes in workers and can be cancelled. Until a result is ready, the last valid model stays visible.

**Rendering:** Selection uses an ID buffer; within a radius of a few pixels, edges take priority over faces. The kernel computes in `f64` and millimeters, the GPU receives `f32` relative to the camera.

---

## 6. Geometry kernel

### Stage A: Mesh kernel with surface knowledge

Bodies are closed triangle meshes. Every triangle refers to its source surface: plane, cylinder, cone, sphere, torus or freeform.

- A hole remains a 5 mm cylinder that can be selected, measured and changed.
- Imported meshes go through the same kernel.
- Dimensions come from the surface definition and not from the triangles.
- Changes trigger a rebuild from the feature list, so errors do not accumulate.

Building blocks, in this order:

1. Exact predicates, so decisions never depend on rounding errors
2. Search tree (BVH) and triangle-triangle intersections
3. Booleans: union, subtract, intersect
4. Triangulation with adjustable tolerance
5. Extrude and revolve, then sweep and loft
6. Checking and repairing imported meshes
7. Offset and shell
8. Fillets on straight edges and hole rims

**Known weak spot:** When two round surfaces nearly coincide, such as a pin in a hole of the same diameter, sliver triangles appear. Countermeasure: identical surface definitions share the same subdivision.

### Stage B: Exact surfaces

- Exact intersection curves between plane, cylinder, cone, sphere and torus
- STEP export, then STEP import
- NURBS surfaces and general fillets
- Convert subdivision base meshes from Blender into smooth CAD surfaces

### Stable names

When an early dimension changes, later features must find their edges again. That is why every face gets a name based on its origin ("side face from sketch line 3 of extrusion 1") and not a running number. Edges are derived from their neighboring faces. **This must be in place from the start**; retrofitting it means a rewrite.

---

## 7. Sketches, assemblies, Blender

### Sketches

Line, arc, circle, rectangle, spline. Constraints: coincident, parallel, perpendicular, tangent, concentric, equal, symmetric, dimension. The solver shows what is still free and names conflicting constraints.

### Joints

| Joint | Example on the suit |
|---|---|
| Rigid | Plate on frame |
| Hinge | Finger segment, elbow, visor |
| Slider | Extending flap |
| Cylindrical | Rotation and travel at the forearm |
| Ball | Shoulder, wrist |
| Planar | Sliding scales |
| Coupling | One servo moves several slats |

Open chains are computed directly. Closed loops such as four-bar linkages in fingers need an iterative solver. Limits, saved poses and collision checking with minimum clearance come on top.

### Blender bridge

1. Import of STL, OBJ and PLY, with a check for holes.
2. Watch the file: after a new export, the part updates itself.
3. A small Blender add-on that exports automatically on save. This is Python, but it runs in Blender and not in the CAD.

Features on imported meshes are attached to a coordinate system and not to individual triangles. Otherwise the hole would be gone after every change in Blender.

### Suit tools

- Load a body scan as a reference
- Create an armor plate at a defined distance from the body
- Check range of motion: bend the arm, show collisions in color
- Check wall thickness, split parts to fit the print bed, generate alignment pins
- Clearance presets: press fit, sliding fit, printed hinge
- Placeholders for servos, magnets, screws and heat-set inserts

---

## 8. Milestones

The times are rough estimates for one person with Claude Code working regularly. M2, M4 and M7 are the most uncertain.

| | Content | Done when | Duration |
|---|---|---|---|
| **M0** | Check and extend the UI framework | All "from M1" items in Section 4 are met | depends on the gaps |
| **M1** | Feel: viewport, camera, selection, `G X 20`, undo | Feels better than Onshape after five minutes, budgets met | 3 to 8 weeks |
| **M2** | Mesh kernel, import, booleans, STL export | Load the real glove fingertip, add a 5 mm hole, drag it live to 6 mm, print it | 3 to 6 months |
| **M3** | Sketches, extrude, revolve, feature list | A servo mount is made entirely in the program | 3 to 6 months |
| **M4** | Parameters, stress test for stable names, simple fillets | 50 features, change an early dimension, nothing breaks | 4 to 8 months |
| **M5** | Assemblies, joints, limits, collision | A finger with three segments bends correctly | 3 to 6 months |
| **M6** | Suit tools, Blender add-on | Complete glove designed, printed and worn | 3 to 6 months |
| **M7** | Exact surfaces, STEP, general fillets | A part goes to a CNC shop as STEP | 1 to 2 years |

From M3 on, the program should be used for real parts of your own.

---

## 9. Tests

- **Volume check:** Volume A + B = union + intersection, with thousands of random bodies
- **Watertightness:** Every result is closed and does not intersect itself
- **Known values:** Volume of simple bodies against the formula, within tolerance
- **Nasty cases:** coincident faces, edge on edge, contact at a single point
- **Collection:** Every geometry that ever failed becomes a permanent test
- **Repeatability:** The same input gives the same result on every system
- **Performance:** Measure the budgets from Section 2 automatically

---

## 10. Risks

| Risk | Countermeasure |
|---|---|
| Booleans never become robust. The Rust project Fornjot was archived in 2026 without reaching its goals | Exact predicates first, random tests from day 1, no freeform surfaces before M7 |
| Feature references break | Stable names from the first boolean |
| The UI framework becomes a never-ending project | For each milestone, build only what Section 4 lists for it |
| Scope grows | New ideas go on a list, not into the current milestone |
| Motivation is lost | Every milestone ends with something you can print or feel |

**Checkpoint after M2:** If booleans are not reliable after six months, the kernel approach is reassessed before building further.

---

## 11. Open questions

1. Does the UI framework draw with Vulkan itself, and who owns the device?
2. Does it work in immediate or retained mode?
3. What other in-house libraries exist (math, windowing, text, Vulkan)?
4. Windows, Linux or both first?
5. Which license? Free of charge does not automatically mean open source.
6. What is the program called?

---

## 12. Starter prompt for Claude Code

Put this file in the project, then:

```
Read PLAN_EN.md completely. Then analyze my UI framework at <PATH>.

Do not change anything and do not write any code yet.

1. Answer questions 1 to 3 from Section 11 based on the code.
2. Check every requirement in Section 4 and output a table:
   ID | present / partial / missing | location (file:line) | what is missing | effort S/M/L
   Only rate what you can prove from the code. Mark anything that can only
   be verified by running it as "to be tested".
3. Assess each of the five critical points from 4.7 individually.
4. Name any architectural decisions in the framework that stand in the way
   of the plan, each with a proposed solution and its drawbacks.
5. Propose an order for everything still missing before M1.

Then wait for my decision.
```
