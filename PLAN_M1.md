# Plan M1: Feel

As of December 8, 2026. M0 is done (`PLAN_M0.md`, step 11). This plan is meant to be read cold: the starting point, the decisions and the order of work are all in here.

M1 from `PLAN_EN.md` Section 8: **viewport, camera, selection, `G X 20`, undo. Done when it feels better than Onshape after five minutes and the budgets are met.** The interaction it implements is `PLAN_EN.md` Sections 3.1 to 3.3; the budgets are Section 2.

Paths are relative to `src/` unless stated otherwise. Effort: S up to about a day, M days to two weeks, L several weeks.

---

## 1. Starting point

- The document holds one value, the cube's edge length, changed through `Command`s with preview, commit, cancel, undo and redo (`doc`). The renderer draws one hard-coded cube mesh scaled by it.
- `render::OrbitCamera` orbits around the origin (middle drag), with view presets on Home. No pan, no zoom, no orthographic view.
- `app` has the pieces M1 builds on: the modal router with `PointerGrab` (raw motion, endless drags), contexts for shortcuts, the redraw flags `UI`, `SURFACE`, `CAMERA`, `DOCUMENT`, `OVERLAY`, and the status line.
- `render` has the A2 pass structure (scene pass into the viewport, then UI), the overlay for 2D lines and text at 3D positions, and an axis gizmo with a hover state.
- Measured at the end of M0 (Windows, RTX 5080, release): idle 0 frames; 94 MB private working set, of which about 86 MB is the driver; frames 0.2 to 0.5 ms. Measurements so far were taken by hand.

---

## 2. Decisions

| Topic | Decision | Reason |
|---|---|---|
| What `G`, `R`, `S` move | **Whole bodies.** Faces, edges and vertices can be hovered, selected, framed and used as the pivot; a transform moves the bodies they belong to. Push/pull on a face comes with the kernel in M2 (`PLAN_EN.md` 3.4). | Mesh editing now would be replaced by feature-based push/pull later. |
| Platforms | **Windows.** Linux must keep compiling: the budget run includes `cargo check` for the Linux target. No Linux hardware tests in M1. | — |
| Bodies | `kernel::Mesh`: triangles, each referring to its face; faces with their surface (plane, cylinder, sphere); edges as polylines between two faces; vertices where edges meet. Built from parametric primitives (box, cylinder, sphere) whose faces are named by origin ("box +X"). | This is the start of Stage A (`PLAN_EN.md` 6), and stable names must be there from the start. |
| Picking | **ID pass on demand**, not part of a drawn frame: the scene drawn into a small `R32G32Uint` (body, element) + depth target, scissored to a square around the cursor, submitted on its own and read back at once. One pick answers what is under the cursor and the world point there (pivot, zoom to cursor). Box select reads the box's rectangle. | `PLAN_EN.md` 5 asks for an ID buffer. Hover changes must not cost a frame unless the highlight changes. A small scissor keeps a pick far below a frame. |
| Pick priority | Within 6 logical px of the cursor: vertex before edge before face. | `PLAN_EN.md` 5: edges take priority over faces near the cursor. |
| Precision | Geometry and transforms stay f64. Each frame, model-view matrices are computed in f64 relative to the eye and only then converted to f32. | `PLAN_EN.md` 5: the GPU gets f32 relative to the camera, so large coordinates do not jitter. |
| Selection and undo | Selection lives in `doc` (tools and scripts read it there) but is **not an undo step**. Undo drops selected ids that no longer exist. | Undo history stays a list of model changes. Revisit if it feels wrong next to Blender. |
| Scale | `S` sets the body's transform scale. The panel shows it apart from the shape's dimensions, which it never changes. | `PLAN_EN.md` 3.5: dimensions are never silently falsified. |
| Transform modals | Run on `PointerGrab` with a **virtual cursor** summed from raw motion, drawn in the overlay and wrapped at the viewport edge. | Rotation needs a cursor position around the pivot; raw motion keeps the drag endless (E4). |
| Typed input in a tool | Numbers in the display unit, decimal comma and minus (`parse_number`). Unit suffixes and formulas come with W2 in M3. | `G X 20` needs only numbers. |
| Animations | View changes (numpad views, frame selection) animate for 150 ms; a setting turns them off. They enter the `animations` set from `PLAN_M0.md` Section 4, the first user of it. | `PLAN_EN.md` T6: short, optional, no input waits for one. |
| New redraw flags | `GEOMETRY` (a mesh changed: upload that mesh), `TRANSFORMS` (body transforms changed: rewrite instance data only), `SELECTION` (hover or selection highlight changed). `PICK` from `PLAN_M0.md` Section 4 is not a flag: a pick is a query, not a frame. | Each flag names the cheapest work that answers it. |
| Budget measurement | `cad --bench`: the app itself runs scripted scenarios with synthetic input events and prints every budget with its measured value; it exits non-zero when one is broken. | Repeatable, does not take over the mouse, and every later step runs it. |

---

## 3. Order of work

Each step ends with something that runs, a passing `cad --bench`, and idle at 0 frames.

1. **Budget run** (M). `cad --bench`, before any feature, so every following step is measured.
   - Scenarios driven in process: synthetic `WindowEvent`s and `DeviceEvent::MouseMotion` through the same handlers as real input (winit 0.30 has `DeviceId::dummy`); keys through their actions, because `KeyEvent` cannot be built outside winit.
   - Measures: program size, launch to first present, idle frames and wakeups over 5 s, private working set (Windows `K32GetProcessMemoryInfo` with `PROCESS_MEMORY_COUNTERS_EX2`, `windows-sys` features only), camera frame CPU time and frames presented per vblank during an orbit, UI CPU time, input to image in frames.
   - Input to image: the frame waits until its image is shown (`VK_KHR_present_id` + `VK_KHR_present_wait`, `Renderer::wait_shown`), so at most one image is queued. The bench reports the wait ("shown after") per frame. First hand measurement, orbit at 143 Hz: median 5.2 ms, max 11.8 ms (under 2 refreshes, the compositor's frame included).
   - Results also go to `bench/history.csv`, one line per run, so a trend is visible.
   - `cargo check --target x86_64-unknown-linux-gnu` in the same run.
   - Done when the run reproduces the M0 numbers by hand (94 MB, 0 idle frames, 0.2 to 0.5 ms).
2. **Bodies in the document** (M).
   - `kernel` and `math` modules: `kernel::Mesh` and the box, cylinder and sphere primitives, with tests in `src/tests/kernel.rs` (closed, outward normals, face and edge counts).
   - `doc`: bodies with ids that are never reused, a shape and a transform. Commands `AddBody`, `RemoveBodies`, `SetTransforms`, `SetShape`, each with a history name. The cube edge command and its field go.
   - `render`: one GPU mesh per distinct shape, uploaded under `GEOMETRY`; per-body instance data under `TRANSFORMS` and `CAMERA`, computed relative to the eye. Edges and vertices drawn in the scene pass with depth and a constant pixel width.
   - `Shift+A` opens the add menu (box, cylinder, sphere) and adds at the origin.
   - Bench: a 1M-triangle scene (1000 spheres): camera at full refresh rate, render data near 25 MB, memory against the 100 MB additional budget.
3. **Picking** (M). The ID pass and its readback, hover with the vertex, edge, face priority, the highlight under `SELECTION`, the world point under the cursor. Bench: pick time, at most 0.5 ms with the 1M-triangle scene.
4. **Camera** (M). `PLAN_EN.md` 3.1 in full:
   - Pan (Shift+middle), zoom to cursor on the wheel (towards the picked point, else along the cursor ray), smooth zoom (Ctrl+middle), high-resolution wheel deltas.
   - Numpad 1, 3, 7 with Ctrl for the opposite side; numpad 5 toggles orthographic; numpad period frames the selection; Home frames everything.
   - The pivot is the selection's centre, else the point under the cursor at the press.
   - View changes animate (decision above). Alt+left orbit stays out: it collides with Alt+click.
5. **Selection** (M). `PLAN_EN.md` 3.2, normal mode:
   - Click replaces, Shift+click toggles, a click on empty space clears; `B` box select (visible elements only, through the ID pass); `A` all, Alt+A none.
   - `1`, `2`, `3`, `4` pick vertices, edges, faces or bodies. Alt+click selects the edge chain: in M1 it continues through vertices where exactly two edges meet.
   - `X` and `Delete` remove the selected bodies. The shortcut context `Scene` appears here.
6. **Modal transforms** (L). `PLAN_EN.md` 3.3:
   - `G`, `R`, `S` on the selected bodies; `X`, `Y`, `Z` constrain to an axis (twice: the body's own axis); Shift with an axis excludes it (`G Shift+Z`).
   - Typed values; Ctrl toggles snapping (grid step, 15° for rotation), Shift gives fine steps. Left click or Enter confirms, right click or Esc cancels.
   - One `SetTransforms` preview per step, one commit: a whole move is one undo step.
   - Overlay: the virtual cursor, the constraint axis through the pivot, the typed value. The status line shows the axis, the value and the keys.
   - The axis gizmo moves to the selection's pivot, and dragging an axis starts `G` constrained to it (V5's handle drag).
   - `Shift+D` duplicates and starts `G`.
   - The shortcut context `Transform` appears here; number keys belong to the tool while it runs.
7. **Adjust after confirm and properties** (M).
   - `Document::amend` replaces the last undo step's command and keeps its inverse. The panel that stays open after a transform or an add (`PLAN_EN.md` 3.3) edits that step through it.
   - `N` panel: the active body's transform and dimensions as number fields. The dimension annotation follows the active body.
8. **M1 exit** (S).
   - The bench passes. A five-minute session, written down beforehand: add bodies, arrange them with `G X 20` and friends, orbit, zoom, frame, undo.
   - The same session in Onshape for comparison, judged by the user.
   - `CLAUDE.md` describes every new module.

M1 is done when step 8 passes. Then `PLAN_M2.md`: the mesh kernel (exact predicates first), import, booleans, STL export.

---

## 4. Not in M1

They go on this list, not into a step (`PLAN_EN.md` 10, scope):

- `H` / `Alt+H`, isolate, `Alt+D` linked copies, the `Z` display menu, `Tab` editing modes: with the features that need them.
- Command search (W8), pie menus (W7), outliner (W9): M3.
- Units and formulas in typed values (W2): M3.
- Alt+left mouse orbit.
- Rebindable keys (E10): M4.
- The DXGI present path's memory cost on NVIDIA (`PLAN_M0.md` step 11): outside cad; watched by the bench.
