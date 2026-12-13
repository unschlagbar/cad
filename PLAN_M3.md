# Plan M3: Sketches and features

As of December 12, 2026. Draft, written while M2 waits for its exit test (`PLAN_M2.md`, step 9). This plan is meant to be read cold: the starting point, the decisions and the order of work are all in here.

M3 from `PLAN_EN.md` Section 8: **sketches, extrude, revolve, feature list. Done when a servo mount is made entirely in the program.** From M3 on, the program is used for real parts. The sketch is `PLAN_EN.md` Section 7; the kernel is Section 6, Stage A, building block 5 (extrude and revolve; sweep and loft come later); stable names are Section 6. The framework items due are those Section 4 marks M3: L3, L5, L7, W2, W7, W8, W9, W10, W17, V4, V6, V7, T6.

Paths are relative to `src/` unless stated otherwise. Effort: S up to about a day, M days to two weeks, L several weeks.

---

## 1. Starting point

- `kernel`: closed triangle meshes whose faces carry a `Surface` (plane through an exact point and normal, cylinder, sphere, freeform) and a stable name; primitives (`Shape`: box, cylinder, sphere) tessellated by chord tolerance and at most 5° per segment; exact booleans over any number of operands in one arrangement (`boolean::evaluate`), with results rounded once; import with repair; the export's checks (`soup`).
- `doc`: bodies are recipes: a `Solid` (a `Shape` or an `Import`, with a `Transform`) or a `Boolean` of an op on two other bodies. The Hole is a cylinder and a difference. Commands with preview, commit, amend, undo and redo; `Derived` computes booleans in workers, keyed by recipe, and keeps the last results per body. The selection names faces, edges and vertices by index; a boolean's faces are its solids' faces in order.
- `io`: STL, OBJ and PLY import, binary STL export, the project file (version 1: tolerance, imports, bodies with ids and recipes).
- `ui` and iron_oxide: field panels (the side panel's "Body" section, the adjust panel), menus and submenus, the file dialog over a virtualized `ListView`, number fields with drag and typing, the overlay list for lines, arcs, arrows and text in the viewport.
- There is no sketch, no part, no feature list, no 2D solver, no cone or torus surface. The recipe tree is the seed of the feature list (`PLAN_M2.md`, decisions).
- Development moves to Linux (Wayland) in the week of December 14, 2026, before or at the start of M3.

---

## 2. Decisions

The user confirmed the recommended decisions on December 13, 2026 ("reasonable for now"); entries still marked **proposed** wait for a separate answer.

| Topic | Decision | Reason |
|---|---|---|
| Parts and features | **Decided** (December 13, 2026): a part is an ordered list of features (sketch, extrude, revolve, hole, boolean of bodies, imported mesh), evaluated top to bottom. A feature that adds material makes a new body or joins, cuts or intersects bodies before it; its result is the same recipe tree as in M2 (a feature's op becomes a `Boolean` of the bodies it touches), so a body's whole expression is still evaluated in one arrangement and never from a rounded result. The M2 commands keep working on the bodies the features make. | `PLAN_EN.md` 6: changes rebuild from the feature list, so errors do not accumulate. Keeping the recipe tree under the list reuses `Derived`, its cache and its workers. |
| Rollback | **Decided** (December 13, 2026): a marker in the feature list (as in Onshape and Fusion) up to which the part is evaluated; features after it are dimmed and not computed. New features go after the marker. | Lets an early feature be edited while seeing the part as it was then; the order of the list is the order of evaluation. |
| The `sketch` module | Below `doc`, above `kernel` (`PLAN_EN.md` 5): points, lines, arcs, circles and, later, splines in a plane, with constraints, and a solver; no window, tested alone. Entities have ids never given out twice within a sketch, so references to them survive edits. | `PLAN_EN.md` 5 and 7. |
| Solver | **Decided** (December 13, 2026): own code. Unknowns are the entities' coordinates and radii; each constraint is a residual with an analytic Jacobian; damped Newton (Levenberg-Marquardt) solves the whole sketch, starting from the current positions, so a drag moves the least it can. The Jacobian's rank (a QR with column pivoting) says what is still free, per entity, and which constraints are redundant or conflict; a conflicting constraint is named and refused, not applied. Large sketches are later split into independent clusters. | `PLAN_EN.md` 1 (own solvers) and 7 (the solver shows what is still free and names conflicting constraints). LM on a few hundred unknowns takes well under a millisecond per step. |
| Constraints | Coincident, horizontal, vertical, parallel, perpendicular, tangent, concentric, equal, symmetric, midpoint, point on curve, and dimensions (distance, angle, radius, diameter). Dimensions are shown on the model and edited there (V4). Horizontal and vertical are relative to the sketch's own axes. | `PLAN_EN.md` 7. |
| Where a sketch lies | **Decided** (December 13, 2026): on a planar face of any body, or on one of the three origin planes. A sketch on a face refers to it by the face's stable name and takes its exact plane (`Surface::Plane`); its axes come from the plane and a rule fixed per surface, so the sketch does not turn when the part changes. When the face is gone after an edit, the sketch keeps its last plane and the feature list shows the error (W10), never a crash. | `PLAN_M2.md`, decisions: every planar face of a result is sketchable. Stable names, `PLAN_EN.md` 6. |
| Profiles | A sketch's closed regions are found from its curves: the curves split at their crossings, the regions of the planar arrangement, holes inside regions included. Extrude and revolve take one or more regions. Regions are named by the curves around them, so a profile survives an edit that keeps those curves. | Picking regions, not loops, is what users expect from Onshape and Fusion. |
| Extrude | A distance (blind, symmetric, or up to a face) and an op (new body, join, cut, intersect). The result's faces: a cap at each end (`Plane`) and a side per curve (`Plane` for a line, `Cylinder` for an arc or circle), named by the sketch entity ("Extrude 2: side from line 7", "Extrude 2: end cap"). Arcs are tessellated by the cylinder's rule, with angles on a grid fixed to the arc's centre and axis, so a pin and a hole of one radius still share points. | `PLAN_EN.md` 6, building block 5, and its known weak spot. |
| Revolve | A profile around a sketch line, by an angle. New surfaces in `kernel`: `Cone` (a line not parallel to the axis) and `Torus` (an arc not centred on the axis); a line parallel to it gives a `Cylinder`, one at right angles a `Plane`, an arc centred on the axis a `Sphere`. Tessellated by the same chord and angle rules. | Building block 5; cones and tori are in `PLAN_EN.md` 6's list of surfaces. |
| Push and pull | `G` on a face of an extrude moves its cap and edits the extrude's distance; on a side face it edits the sketch dimension that places that curve when there is one, else nothing (the status line says why). The edit is a preview of the feature, so the drag works like the hole's. | `PLAN_EN.md` 3.4: a face edits the existing feature where possible. |
| Sketch mode | **Decided** (December 13, 2026): Tab on a selected planar face or origin plane enters a sketch (a new one, or the face's existing sketch); Tab again or Esc leaves it. The view turns to face the plane (animated, T6). Tools by key: `L` line (chained), `C` circle, `A` arc, `R` rectangle; `D` adds a dimension to what is selected, other constraints from a pie menu (W7) on `Shift+C`. Snap points and guide lines (V7) appear in the same frame as the cursor; inferred constraints (coincident, horizontal, tangent) are added as drawn and shown as icons (V6). Free entities are drawn in one colour, fully defined ones in another, conflicting ones in red. | Blender's modal feel (`PLAN_EN.md` 3); the keys follow 3.5's first proposal where it has one. |
| Units and formulas (W2) | **Decided** (December 13, 2026): in M3 a number field takes units (`mm`, `cm`, `m`, `in`, `°`, `rad`) and arithmetic (`+ - * / ( )`, `width/2 + 3mm` once names exist). Named parameters and their table are M4 (`PLAN_EN.md` 8). | W2 is due in M3; parameters are M4's subject. |
| Objects and operations in the UI | **Required by the user** (December 13, 2026): the UI shows which objects there are and which operations made each one, and every operation is editable there, including the faces, edges and vertices it operates on (picked again in the viewport). Every operation has an icon, in the feature list, the menus and its tool. | Editing a part means editing its history; without its references being editable, a wrong pick can only be undone, not fixed. |
| Feature list (W10) and tree view (W9) | The feature list is a tree view in the side panel: each feature with its status (computing, error with its reason, suppressed), double click to edit, drag to reorder (refused where a feature would come before what it uses), the rollback marker, rename. The tree view is iron_oxide's, virtualized like `ListView`, and also serves the outliner of bodies. | `PLAN_EN.md` 4: W9 and W10. |
| Other framework items | **Decided** (December 13, 2026): W8 (command search) and W7 (pie menu) in M3, because sketch mode needs many commands and few keys; L3, L5 and L7 (areas as in Blender) and W17 (colour picker) at the end of M3, after the exit, or moved to M4 if the exit needs the time. | `PLAN_EN.md` 10: build only what Section 4 lists for the milestone, and put first what the exit needs. |
| Project file | Version 2: parts with their feature lists, sketches with entities, constraints and solved positions, the rollback marker. Version 1 files are read and turned into one part whose features are the M2 bodies. | The exit spans sessions; old projects keep opening. |
| Budgets | **Proposed**, new: a sketch drag re-solves and redraws within the frame (under 2 ms of solving for 200 constraints); dragging an extrude distance on a simple part under 16 ms per step, like the hole; rebuilding a part of 50 features after an early change under 1 s (the M4 exit's scale). | `PLAN_EN.md` 2: the program responds instantly; a feature list that rebuilds slowly breaks that. |
| Determinism | As in M2: the solver, the profiles and the features depend only on their input; no iteration order of a randomly seeded map reaches a result. | `PLAN_EN.md` 9, repeatability. |

---

## 3. Order of work

Each step ends with something that runs, a passing `cad --bench`, and idle at 0 frames. Steps 1 to 3 are tested without a window (`src/tests/sketch.rs`, `src/tests/profile.rs`, `src/tests/extrude.rs`).

1. **Sketch and solver** (L). `sketch`: entities, constraints, the LM solver, the degrees of freedom left per entity, redundant and conflicting constraints named. Tests: each constraint alone and in combination against known positions; a rectangle with two dimensions fully defined; a conflicting dimension named; a drag of one point moving the least; the solving time for 200 constraints.
   - Progress (December 12, Windows, release): `sketch` (entities, constraints, the solver with forward-mode duals and least-norm damped Newton steps, dependence and freedom from the rank of the Jacobian's rows) and `math::linear` (sparse rows, the damped system by an envelope Cholesky after reverse Cuthill-McKee, the row basis). With dense algebra a drag of 50 linked rectangles (348 constraints, about 400 unknowns) took 39 ms; with the sparse solve it takes 0.45 ms. Adding a constraint still runs the dependence check densely (a few ms at that size), fine for now and the first thing to make sparse if sketches grow. Tests: `src/tests/sketch.rs` (a dimensioned rectangle fully defined, a conflicting and a redundant constraint named and refused with the sketch unchanged, each constraint holding, an arc's end following a drag, a drag moving the rest least, removal, invalid kinds, the large drag) and `src/tests/linear.rs`. Not yet: the solver's split into independent clusters, splines.
2. **Profiles** (M). The planar arrangement of a sketch's curves, its regions with holes, named by their curves. Tests: nested rectangles, a circle crossing a line, curves touching at a point, an open curve that makes no region.
3. **Extrude and revolve in the kernel** (M). Meshes from profiles with named faces and exact surfaces; `Cone` and `Torus`; the tessellation grid shared by equal arcs. Tests: volumes against formulas, a pin in a hole sharing points, every result a solid by the export's check, booleans of extrudes.
4. **Parts and features in `doc`** (L). The feature list, its evaluation into recipes, references by stable name with errors instead of failures, the rollback marker, commands for every change; project file version 2 and reading version 1. Tests: an early edit rebuilding the rest, a lost face reference reported, undo through feature edits, the round trip of a project.
5. **Sketch mode** (L). Entering and leaving a sketch, the drawing tools, snapping and guide lines (V7), inferred constraints and their icons (V6), dimensions on the model (V4), the colours of what is free; the pie menu (W7) for constraints. Units and formulas in number fields (W2).
6. **Extrude, revolve and push-pull tools** (M). Modal tools with typed values and the adjust panel, the op chosen by key, `G` on a face editing its feature; the bench's extrude drag.
7. **Feature list and tree view** (M). W9 and W10: status, editing, reordering, suppressing, renaming, the rollback marker; the outliner of bodies on the same tree view. Command search (W8).
8. **M3 exit** (S).
   - A servo mount (for a standard 9 g servo, SG90 size, unless the user names another), made entirely in the program from sketches and features, exported and printed; the servo fits.
   - The bench passes, with the new budgets. `CLAUDE.md` describes every new module.
9. **Comparison with Onshape** (M), once sketches behave fully and the basic operations exist (decided by the user, December 13, 2026): a format that describes only the operations (sketches, their constraints and dimensions, the features and their references), which Onshape exports and cad imports. The same parts are rebuilt from it in cad and compared with Onshape's result (volume, bounding box, the faces and their surfaces). Which format it is gets chosen then; candidates are Onshape's feature list as JSON from its REST API and FeatureScript.
10. **After the exit, or M4** (M): areas as in Blender (L3, L5, L7) and the colour picker (W17).

## 4. Not in M3

They go on this list, not into a step (`PLAN_EN.md` 10, scope):

- Named parameters and their table, fillets, the stress test of stable names over 50 features: M4.
- Sweep, loft, offset, shell: later building blocks of Stage A.
- Splines in sketches, unless the servo mount needs one.
- Sketching on imported (freeform) faces, and fitting planes, cylinders and spheres to imports.
- Assemblies and joints: M5.
- Exact surfaces, STEP: M7.
