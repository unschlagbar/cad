# Plan M3, sketch: everything a sketch needs

As of December 13, 2026. The subplan of `PLAN_M3.md` step 5 (sketch mode), meant to be read cold. It lists what a sketch has, what it still needs, and the order of the work. Work follows the order below; anything new that comes up goes into this plan first, not straight into code. `PLAN_M3.md`'s decisions hold here; this plan adds the ones marked **proposed**, which wait for the user.

The measure is `PLAN_EN.md` Section 7 (line, arc, circle, rectangle, spline; coincident, parallel, perpendicular, tangent, concentric, equal, symmetric, dimension; the solver shows what is free and names conflicts), the overlay items V4, V6, V7 and W7, and the M3 exit: a servo mount made entirely in the program. Items the servo mount needs are marked **(exit)**; the others make the sketch complete for real parts but may follow the exit.

Paths are relative to `src/`. Effort: S up to about a day, M days to two weeks.

---

## 1. What a sketch has (December 13)

- **Model** (`sketch`): points, lines, circles, arcs in the sketch's own axes, a fixed origin point; ids never given out twice. Constraints: coincident, point on line, point on curve, horizontal, vertical, parallel, perpendicular, tangent (inside or outside), concentric, equal, symmetric, midpoint; dimensions: distance, point to line, length, angle, radius, diameter. Placed dimension labels that follow what they measure.
- **Solver**: least-norm damped Newton over the points' coordinates and radii, sparse; refuses what does not fit and names the constraints a new one conflicts with or follows from; degrees of freedom and the entities that can still move. A drag of 50 linked rectangles solves in 0.45 ms.
- **References to the model**: the model's edges and corners on the sketch's plane are fixed references, named by faces, placed again at every evaluation; a sketch that cannot follow keeps its positions and draws in red what no longer holds.
- **Profiles**: the closed regions of the curves, holes included, named by their curves.
- **Sketch mode** (`app/sketching.rs`): Tab enters on a flat face or the origin plane facing the view; the view turns to it in orthographic projection, and leaving restores the projection chosen before. Tools `L` (chained lines), `C`, `A`, `R`; snapping to points, curves and references within 8 px; guide lines level or upright from points; inferred coincident, on-curve, horizontal and vertical. A click selects (Shift toggles); a point or a label drags; `X` deletes; `D` dimensions and types the value (units, arithmetic); a double click types it again; `Shift+C` offers constraints in a pie menu. Colours: free blue, defined white, references violet, conflicts red. Each change is one undo step.
- **Project file**: entities, constraints, labels, references.

## 2. What it still lacks

Grouped by subject. The order of work is Section 4.

**Selecting and editing**
- Box select in sketch mode, select all, and the entities of a selected constraint shown when it is hovered. **(exit)**
- Dragging a line (both ends move), a circle or arc by its rim (the radius changes) and the whole selection at once. **(exit)**
- Construction geometry: an entity drawn dashed that constrains but bounds no region (centre lines, symmetry axes). **(exit)**
- Copy, paste and duplicate of entities with the constraints among them.

**Drawing**
- Rectangle from its centre; a point on its own; a slot; a regular polygon. **(exit: centre rectangle, point)**
- Arc by three points, and a tangent arc continuing a line chain. **(exit: tangent arc)**
- Snapping to midpoints, centres and circle quadrants; inferring tangent where an arc leaves a line, and midpoint where a point snapped to one. **(exit)**

**Editing tools**
- Trim and extend at the nearest crossings, keeping the constraints that still apply. **(exit: trim)**
- Fillet a sketch corner with an arc of a radius (tangent and coincident constraints, the radius dimension), because 3D fillets are M4. **(exit)**
- Offset a chain of curves; mirror entities across a line; a linear and a circular pattern.

**Dimensions**
- Horizontal and vertical distance; point to circle, circle to circle and line to circle (to the rim); the angle of a line to the sketch's axes; arc length. **(exit: horizontal and vertical distance)**
- Driven dimensions: a value shown but not imposed, offered when a dimension would be redundant instead of refusing it.
- Dimensions to references (the model's edges and corners) work like any dimension; check them.

**The model and planes**
- A model edge as sketch geometry: a command that turns a reference into a curve of the sketch constrained onto it, so it can bound a region. **(exit)**
- Projecting edges that do not lie on the plane (an edge parallel to it, a circle above it) into the sketch as references.
- Sketches on a plane offset from a face or an origin plane (a plane feature), for features that start in the air.

**Regions and the sketch outside its mode**
- Regions shown while sketching (a faint tint of each closed region) and picked by a click inside, after points, curves and marks. **(exit)**
- Sketches visible outside sketch mode (dim, as now) with a way to hide them; a sketch's status in the status line: fully defined, or how many degrees of freedom are left. **(exit: status)**

**Solver and scale**
- Splitting the solver into independent clusters; the dependence check made sparse (dense now, a few ms at 350 constraints).
- A bench scenario: a drag in a sketch of 200 constraints, against the proposed budget of 2 ms of solving and a frame within the refresh.

**Not in this plan**: splines (unless the servo mount needs one), ellipses, text, sketch blocks, equations and named parameters (M4), 3D sketches.

---

## 3. Decisions

| Topic | Decision | Reason |
|---|---|---|
| Keys in sketch mode | **Proposed**: `L` line, `C` circle, `A` arc, `R` rectangle (as now); `P` point, `S` slot, `Shift+P` polygon; `Q` toggles construction on the selection (as in Onshape); `T` trim, `Shift+T` extend, `F` fillet, `O` offset, `M` mirror; `B` box selects as in the scene, and Ctrl+A selects all, because `A` draws an arc; Ctrl+C, Ctrl+V and Shift+D copy, paste and duplicate. | Sketch keys name what they draw; the scene's selection keys stay where they do not collide. |
| Tool variants | **Proposed**: a variant is chosen while the tool runs, not by another key: in `R`, Ctrl at the first click draws from the centre; in `A`, Ctrl draws through three points; in the line tool, `A` switches the next segment to a tangent arc and back. The status line shows the variant keys. | Fewer keys to learn; the variant is visible where it is used. |
| Construction geometry | Decided by the user (December 14): a flag on a line, circle or arc (a set of ids beside the references, not a separate kind), saved in the project file; it is constrained, dimensioned and snapped to like any curve, drawn dashed, and never bounds a region. `Q` and a toolbar button toggle it on the selected curves only (all become construction, or all back when all are); there is no construction mode for drawing. Outside sketch mode construction curves are drawn dim and dashed like the sketch's others. | One mechanism, so every tool and constraint works on it unchanged. |
| Trim | **Proposed**: a click on a piece of a curve removes that piece up to the nearest crossings or ends; a piece between two crossings splits the curve in two, each keeping the constraints that still apply to it, the others dropped (listed in the status line). | What Onshape and Fusion do; a removed constraint is said, never silent. |
| Driven dimensions | **Proposed**: a dimension that would be redundant is added as driven (shown in brackets, dimmed, updated by the solve, never imposed) instead of being refused; one that conflicts is still refused. | The user asks for a value to see it; refusing it is surprising. |
| Region picking | Decided by the user (December 13): inside a closed region a click selects the region when no point, curve or mark is within reach; the hovered region is tinted. Outside sketch mode a sketch's regions are picked in the viewport like a body's faces, in front of the face they lie on. | Points and curves stay easy to pick; regions are what extrude takes. |

---

## 4. Order of work

Each sub-step ends with its tests in `src/tests/` (`sketch.rs` for the model, `sketching.rs` for the mode without a window, `render.rs` for marks and overlays), a debug run without validation warnings after render changes, CLAUDE.md updated, and one commit. Sub-steps marked **(exit)** come first.

1. **Toolbar and command search** (M) (decided by the user, December 13, 2026: the keys are hard to remember, so the tools need UI). A toolbar along the top edge of the viewport, floating over it like the adjust panel: icon buttons whose set follows the mode (the scene: sketch, add, hole, difference, union, intersection, import, export; sketch mode: line, circle, arc, rectangle, then dimension and constrain, then finish), each with a tooltip of its name and key, the running tool lit, and a button that cannot act now dimmed. The buttons run the same `Action`s as the keys, so one list names each command, its icon and its key, and both the toolbar and the search read it. Command search (W8, moved here from `PLAN_M3.md` step 7.6): `F3` opens a field over the viewport; typing filters every command of the current mode by name, each row shows its key, Enter or a click runs it. Tests: every toolbar button and search row runs its action; the toolbar follows the mode; a disabled command is not run.
   - Done (December 13): the toolbar (scene: sketch, add, hole, the three booleans, import, export, search; sketch mode: line, circle, arc, rectangle, dimension, constrain, finish, search) and command search on F3 and the search button, listing only what can run now with its key. Names, icons and toolbar groups are one table (`app/commands.rs`), keys come from the bindings. In iron_oxide: `ToolButton`, `Ui::open_search`, and the file dialog and the search built on one shared panel. Tests: every toolbar icon is in the font, keys are written out from the bindings, the search lists each command once; in iron_oxide the search filters, chooses and closes. The menus still write their keys as text; they move onto the same table when the File menu (`PLAN_M3.md`) is built.
2. **The user's tryout** (S). The user uses sketch mode with the toolbar and lists what feels wrong; those fixes come next. Nothing is added here beyond the list.
   - Found (December 13): constraints were not understood. Clicks while a drawing tool runs draw instead of selecting, and nothing shows that a tool runs; Constrain acts only on a selection and says only in the status line when nothing fits. Decided by the user: constraint tools as in Onshape and Fusion. The sketch toolbar gets a Select button (ends any tool, lit while none runs) and a button per geometric constraint (horizontal, vertical, coincident, parallel, perpendicular, tangent, equal, concentric, midpoint, symmetric), drawn with the same icons as their marks in the sketch. A constraint button with a selection that fits applies it at once; otherwise its tool runs: each click picks a point or curve (shown as selected), the constraint applies as soon as the picks make it, the tool stays for the next one, and the status line says what to pick. A pick that cannot belong starts the picks over with it, or is refused with what the constraint takes. Coincident covers a point on a line or curve. `sketch::ConstraintKind` and `Sketch::pick` decide what picks make which constraint, and `Sketch::offered` (Shift+C) is built on them. Tests: each kind from its picks, a wrong pick, a fitting selection applied at once, the tool staying. Done the same day.
   - Found (December 13): a finished sketch's rectangle cannot be selected as a face. Regions are not picked anywhere yet (step 11), the proposed decision keeps them out of the scene (reached only through the tools), and nothing can use a sketch yet, because the extrude tool is `PLAN_M3.md` step 6.2, after this whole subplan. Decided by the user: regions pickable in the scene as faces of the sketch (tinted on hover, selected by a click inside, like a body's face) and in sketch mode; step 11 comes next, then the extrude tool (`PLAN_M3.md` steps 6.2 and 6.3) right after it.
   - Found (December 15), done next, each with its tests and one commit:
     1. Done (December 15). A dragged point does not snap: dropped on another point it stays a separate point beside it. While a point is dragged it snaps as a drawn point does (`Sketch::anchor`, skipping itself and the curves on it), with the snap marker; the release joins it to what it snapped to as drawing would: onto a point the two become one (`Sketch::join`: every curve and constraint on the dragged point takes the other, constraints that then name one point twice are dropped, refused where a curve would collapse or the sketch does not solve), onto a line's middle a midpoint constraint, onto a curve a point on it. A refused join leaves the point where it was dropped and says why in the status line; one step either way. Tests: `src/tests/sketch.rs` (joining, attaching), `src/tests/sketching.rs` (a drag snapping and joining, onto a middle, never onto its own line's end).
     2. Done (December 15). Detaching connected ends (decided by the user, December 15: `V` and a toolbar button "Detach", as Blender's rip): the last selected curve is taken off the end it shares with another selected curve, or, with one curve selected, off its end nearest the pointer that another curve shares. It gets a point of its own there (a Coincident constraint between them is removed instead), the constraints on the shared point stay with the curves that keep it, and the new point hangs on the cursor as a drawn line's end does: it follows the pointer with snapping (1.'s), a click places it as one step (a join where it snapped), Esc or a right click puts it back. Refused with a reason in the status line where the selection shares no end. Tests: `src/tests/sketch.rs` (joined ends, detaching a shared point or a coincidence), `src/tests/sketching.rs` (`V` to the click as one step, Esc putting it back, a line alone refused).
     3. Done (December 15). Leaving a sketch brings back the view from before it (asked by the user, December 15): the direction, centre, distance and projection the view had when the mode started, animated as a view change, by any way the mode ends (Tab, Esc, `E` and Shift+R, which then start in that view, an undo that removes the sketch). `View::before_sketch`; checked by building only, because the app is not built without a window in tests.
3. **Selecting** (S) **(exit)**: box select, select all, the hovered constraint's entities highlighted, the sketch's status (fully defined, or the degrees of freedom left) in the status line.
4. **Dragging** (S) **(exit)**: lines by their middle, circles and arcs by the rim, the whole selection; each a preview while it runs and one step at the release, as a point's drag.
5. **Construction geometry** (S) **(exit)**: the flag, `Q`, dashed drawing, left out of regions; saved in the project file. Taken before steps 3 and 4 by the user's choice (December 14).
   - Parts: `Sketch::construction` (the set, `is_construction`, `set_construction`, kept by `restore` and copies, emptied of removed entities, left out of `profiles`); `Action::Construction` on `Q` in `Sketch` and a toolbar button (one step, `SetFeatures` of the sketch; a selection without a curve is refused in the status line); dashed curves in the edited sketch and outside sketch mode; `io::project` version 5 (version 4 read with none). A construction line stays a revolve axis. Tests: `src/tests/sketch.rs` (no region from construction, removal, restore), `src/tests/sketching.rs` (`Q` toggles the selection as one step), `src/tests/project.rs` (version 5 round trip, version 4 read).
   - Done (December 14). The dash is 8 px with gaps of 4, longer than a guide's. Checked by tests only; its look waits for the user's tryout.
6. **Snapping and inference** (S) **(exit)**: midpoints, centres, quadrants; tangent and midpoint inferred.
   - Midpoints done (December 14), asked for by the user: a line's middle snaps as a point does (`Anchor::Middle`; the nearer of a point and a middle wins), and a point drawn there gets a midpoint constraint. Only the sketch's own lines: a reference line's ends are handles. Tests: `src/tests/sketch.rs`. Centres are points already; quadrants and tangent inference remain.
7. **More drawing** (M) **(exit, then the rest)**: centre rectangle, point, tangent arc in the line chain; then three-point arc, slot, polygon.
8. **Dimensions** (M) **(exit, then the rest)**: horizontal and vertical distance; then point, line and circle to a circle's rim, angle to the axes, arc length; driven dimensions; dimensions to references checked.
   - Horizontal and vertical distance done (December 14), asked for by the user (a house's roof height from its tip and a corner, without a construction line). Decided by the user: the pointer chooses, as in Onshape and Fusion. `D` places the new dimension, shown only, its label following the pointer; for two points or a line, beside them it measures upright, above or below them level, else along the way between them. Typing works meanwhile; Enter or a click puts it in with its value as one step (it was two), Esc drops it. `Constraint::AxisDistance` (signed, its points ordered positive; project tags 18 and 19), `Measured::Span` measured along a direction. Tests: `src/tests/sketch.rs` (`axis_dimension`), `src/tests/sketching.rs` (the pointer's choice, one step, Esc), `src/tests/project.rs` (both tags).
9. **Trim and fillet** (M) **(exit)**: trim, then extend, then the sketch fillet.
10. **Model edges as geometry** (S) **(exit)**: a reference turned into a sketch curve constrained onto it; then projected edges off the plane.
11. **Regions** (S) **(exit)**: tinted while sketching, picked by a click inside; this is `PLAN_M3.md` step 6.1, done here.
   - Done (December 14), moved up by the tryout: regions are hovered (tinted) and selected in the scene as faces (`Selected::Region`, in front of the face they lie on) and in sketch mode when no point, curve or mark is within reach (`Item::Region`); those selected in sketch mode stay selected when it ends. Open: the tint and every sketch's curves are drawn over the model (the overlay has no depth), so a region behind a face shows through it, though a click there takes the face.
12. **Copy, offset, mirror, patterns** (M): copy, paste, duplicate; offset of a chain; mirror; linear and circular patterns.
13. **Planes and visibility** (S): offset planes as features; hiding sketches outside sketch mode.
14. **Solver at scale** (M): clusters, sparse dependence, the bench's sketch drag against the budget.

After step 11 the sketch has everything the servo mount needs, and `PLAN_M3.md` goes on with step 6 (the extrude and revolve tools) while steps 12 to 14 may follow in parallel or after the exit.
