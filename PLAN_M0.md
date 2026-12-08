# Plan M0: Bring iron_oxide up to M1

As of December 8, 2026. This picks up after the framework check against `PLAN_EN.md` Section 4. It is meant to be read cold: everything needed to start working is in here.

Paths are relative to `../iron_oxide/src` unless stated otherwise. Effort: S up to about a day, M days to two weeks, L several weeks.

---

## 1. What the framework is

- **Vulkan:** draws itself through `pyronyx` (own bindings). The app owns the device: `VkBase::create` (graphics/vk_base.rs:33) returns a plain struct. The UI writes its draw data in `Ui::update` (ui/system.rs:491) and records into a command buffer and render pass that the app provides (`Resources::draw_with`, graphics/ressource_manager.rs:494). Frame loop, fences, render pass and shaders live in the app (reference: `../slice/src/vulkan_render.rs`).
- **Mode:** retained. A tree of `UiElement` with `Box<dyn Widget>`, children in `Vec`s, raw pointers (`UiRef`). Dirty flags are global: any layout change re-lays-out the whole tree (3 passes), any change regathers all draw data and recreates the GPU buffers.
- **Other in-house code:** `primitives` (Vec2/3/4, a minimal Matrix4), `serial`, `storage`, `clipboard` (Wayland only), MSDF text from `.arfont` atlases (msdf-atlas-gen). Windowing is winit 0.30. No f64 geometry, no exact predicates, no BVH: those are new code in `math`/`kernel`.

---

## 2. Decisions

| Topic | Decision | Reason |
|---|---|---|
| 3D viewport | **A2**: the 3D pass runs first and resolves into the swapchain image, limited to the `Canvas` rectangle. Then the UI pass loads that image (`loadOp = LOAD`) and draws over it. The `Canvas` only provides its rectangle. | No changes to the framework, no extra copy, feels native. Several render passes exist anyway (ID buffer for picking). |
| Cost of A2 | Every drawn frame also redraws the 3D scene, because swapchain images do not keep their contents. Accepted. | UI-only redraws are rare. Re-check with the measurement shell once scenes get large. Fallback B (3D in its own image, shown as a quad) only changes the render target, not the renderer. |
| Pointer tree (`UiRef`) | **Stays.** Keep the UI minimal. | Not worth a rewrite. Revisit only if dynamic trees (W9, outliner) actually break. |
| API breaks in iron_oxide | **Allowed.** `slice` (and `home_storage_vulkan`) get updated afterwards. | — |
| Windows clipboard | **`windows-sys 0.52`** with the features `Win32_Foundation`, `Win32_System_DataExchange`, `Win32_System_Memory`. | winit 0.30.12 already depends on exactly this version, so no new crate enters the tree. |
| Frames in flight | **Stay at 1** for now. | `Resources::upload` rewrites one shared host buffer in place (memory_manager.rs:171). One frame in flight is also good for input latency. |
| Redraw system | **Built properly from the start** (Section 4). | Assembly animation and moving parts come later and must not need a rewrite of the frame loop. |
| Shortcut keys | **A letter key counts by its label, every other key by its position** (`iron_oxide::ui::shortcut_key`, for cad's shortcuts and the text field's Ctrl keys). Replaces "physical keys" from step 4. | By position, Ctrl+Z on QWERTZ was the key labelled Y, and a text field (which matched labels) undid where the app redid. Digits, numpad and F-keys stay positional; a non-Latin layout falls back to positions. |

Still open from `PLAN_EN.md` Section 11: Windows/Linux first, license, name.

---

## 3. Check results

Only the M1 items, and the ones with a known problem. Everything else from Section 4 of `PLAN_EN.md` is missing and is needed only from M2 on.

| ID | Status | Location | Gap | Effort |
|---|---|---|---|---|
| R1 | partial | vk_base.rs:157-236 | Device creation not configurable: no features, only the swapchain extension, integrated GPU preferred. | S |
| R2 | partial | ui/canvas.rs | With A2 only missing: input for the Canvas, and the app needs its rectangle after layout. | S |
| R3 | lib ok, to be tested | system.rs:487-493 | Depends on the app loop. slice wakes on a timer (`wait_duration`), the CAD needs `ControlFlow::Wait` / `WaitUntil`. Covered by Section 4. | S |
| R4 | missing in lib | — | `Ui` is not `Send`. Use winit's `EventLoopProxy` (slice/app.rs:62). | S |
| R5 | partial | element.rs:481; system.rs:79 | A new clip replaces the parent's instead of intersecting it. Layers are a hack (root `Absolute` gets z = 500). | M |
| R6 | partial | ressource_manager.rs:277, 321, 394; memory_manager.rs:154, 171 | Every dirty frame allocates new `Vec`s and destroys and recreates all `VkBuffer`s. Need persistent grow-only buffers and cleared, not reallocated, batches. | M |
| R7 | partial, to be tested | units.rs:28 | Borders (`[u8;4]`), shadow offset/blur and scroll steps are not scaled by `scale_factor`. | S |
| R8 | partial | swapchain.rs:130 | No device-loss handling (`unwrap` everywhere). Standby to be tested. | M |
| E1 | partial | events.rs:38-46 | **Middle button becomes `Press`** like left. Need `UiEvent::Press(MouseButton)` / `Release(MouseButton)`. | S |
| E2 | partial | element.rs:222; system.rs:412 | Unhandled scroll over a plain panel returns `None`, same as over the viewport. Need: any non-transparent element consumes, and the app checks whether the hovered element is the Canvas. | S |
| E3 | missing | selection.rs:10; system.rs:361 | No modal owner. | M |
| E4 | missing | — | No cursor grab, no warp, no raw motion. Windows: confine + `set_cursor_position`. Wayland: cannot warp, needs Locked mode + relative motion + a drawn cursor. | M |
| E5 | missing | — | No shortcut system. | M |
| E6 | partial | winit_input.rs:78; system.rs:335 | Keys go to the focused text field only; `has_focus()` is the building block. | S |
| E7 | partial | text_input.rs:762, 956 | `physical_key` unused. Shortcuts must use physical keys, text uses `event.text`. | S |
| E8 | partial, to be tested | system.rs:390 | Full hover hit test per `CursorMoved`, no coalescing, no raw deltas. | S |
| E9 | partial | clipboard.rs:19-28 | Windows clipboard is a stub. | S |
| L1 | missing | — | Splitter. | M |
| L2 | partial | element.rs:401 | `disable()` works, but the caller must call `layout_changed()`. | S |
| L6 | partial | scroll_panel.rs:30, 141 | Vertical only, no scrollbar, nested scroll broken by the R5 clip bug. | M |
| W1 | missing | — | Number field. | M |
| W3 | missing | events.rs:88-126 | Event queue holds **2 events and overwrites older ones**, payload is a `u16`, callbacks are `fn` pointers without state. Needs a typed, unbounded queue first. | M |
| W4 | partial | text_input.rs | Missing undo/redo, Ctrl+Arrow, double-click word select, horizontal scrolling, IME. | M |
| W5 | partial | button.rs | Only a button. No toggle, checkbox, segmented, dropdown, Tab focus, keyboard activation. | M |
| W6 | missing | — | Context menu, submenus that survive diagonal movement. | M |
| W14 | missing | — | Tooltips with adjustable delay. | S |
| V1 | partial | absolute.rs:32 | Positioning per frame works, but rebuilds the whole UI every camera frame. Use the overlay path (Section 5, step 5). | M |
| V2 | missing | materials/mod.rs:9 | No lines, arcs, arrows, dashes. Only rects, shadows, atlas images, MSDF text. | M |
| V3 | missing | — | Status line; built from Text + Container. | S |
| V5 | missing | — | Gizmos and handles, in `render`, not in the UI. | M |
| T1 | to be tested | text.rs:115 | MSDF without hinting may be soft at 11-13 px. | M if it fails |
| T2 | missing | text_layout.rs:196 | Tabular digits: force digits to the widest digit advance. | S |
| T3 | partial | font.rs:88 | A glyph missing from the atlas is drawn invisibly. Generate the atlas with ø ° ± µ ² äöüß etc. and add a visible fallback glyph. | S |
| T4 | missing | button.rs:197; text_input.rs:636 | Theme struct for colors, spacing, radii. | S |
| T5 | missing | image.rs | Vector icons, e.g. as an MSDF icon font in the existing pipeline. | M |

---

## 4. Redraw system

Goal: **no frame without a reason, and every reason is cheap to state.** Later, assembly animation and moving parts plug in without touching the frame loop.

### Principles

- Two separate questions: **is a frame drawn at all**, and **what CPU work does that frame need**. With A2 every drawn frame re-records the 3D pass, so the savings come from not drawing frames and from not redoing uploads.
- Animation is time based (`Instant`), never frame-count based. A dropped frame must not slow anything down.
- The event loop never polls. It uses `ControlFlow::Wait`, or `WaitUntil(deadline)` when something is scheduled.

### App side (`app`)

One `Redraw` state, owned by the main thread:

- `dirty: RedrawFlags`, bitflags for what has to be redone before the next frame:
  - `UI_LAYOUT`, `UI_COLOR`: from `Ui::is_dirty()`, as today
  - `CAMERA`: camera matrices only, no geometry upload
  - `TRANSFORMS`: part or body transforms changed. Upload only the per-instance matrices, never the meshes. This is what assembly motion and `G` on a part produce.
  - `GEOMETRY(ids)`: meshes changed (a kernel result arrived). Upload only those meshes.
  - `PICK`: the ID buffer is stale. It is only re-rendered on demand, when the cursor moved or something under it changed.
  - `OVERLAY`: 3D-anchored labels, gizmos, snap markers
- `animations`: the set of running animations (camera fly-to, pose playback, joint motion), each with a start time and a duration or "until stopped". While it is not empty, a frame is requested after every frame (`request_redraw` at the end of drawing), at the display's refresh rate.
- `next_deadline: Option<Instant>`: the earliest scheduled wake-up, the minimum of the UI's own deadlines (caret blink, tooltip delay) and the app's.
- Worker results come in through `EventLoopProxy`. The handler sets the matching flag; it never draws itself.

Frame loop:

1. Events set flags. Nothing is drawn in an event handler.
2. `about_to_wait`: if `dirty` is non-empty or `animations` is non-empty, `request_redraw`. Then set `ControlFlow::WaitUntil(next_deadline)` or `Wait`.
3. On redraw: advance animations to `now`, apply what the flags say (only the dirty parts upload), draw, clear the flags. An animation that finished removes itself, and the loop goes back to sleep.

### Framework side (`iron_oxide`)

Small changes only:

- `Ui::next_deadline() -> Option<Instant>`: replaces "tick every loop" (`process_ticks`, `needs_ticking`). Ticking widgets report when they next need to run. The caret blink becomes a deadline every 500 ms instead of continuous ticking. Tooltips use the same mechanism.
- `Ui::is_dirty()` stays. Split it into "layout" and "color only" if R6 shows the difference matters.
- No animation system inside the UI. `PLAN_EN.md` T6 requires UI animations to be short and optional; when they come, they register as a deadline like anything else.

### Measurement

The measurement shell (step 1 below) counts drawn frames, frames per reason, allocations per frame (debug-only counting global allocator) and UI CPU time per frame. Idle must show 0 frames and 0 allocations.

---

## 5. Order of work

Each step ends with something that runs. `slice` is updated whenever an API break lands.

Every step is built as proper architecture, not as a patch: look at the whole picture first, give each piece of logic one home, and restructure existing code where a change does not fit cleanly (see `CLAUDE.md`, Design).

1. **Measurement shell** (S). A minimal CAD window on iron_oxide: `VkBase`, swapchain, `ControlFlow::Wait`, frame and allocation counters, UI CPU time. Unlocks every "to be tested" item (R3, R6, R7, R8, T1, E8). **Done.** Results (Windows, NVIDIA, Fifo):
   - Idle: 0 frames, 0 wakeups. Moving the window, focus changes and mouse movement without a hover change draw nothing.
   - Startup frame: UI update 0.06 ms, whole frame 0.5 ms in release. Debug: 17–26 allocations per frame, even for a color-only change (confirms R6).
   - R3: a focused text field draws 2 frames/s for the caret blink, but wakes the loop about 60 times/s because ticks are polled every 16 ms. Step 2 removes this.
   - `Window::set_title` wakes the event loop, so the stats go to stdout and not into the title.
   - E2 seen in practice: a click on an area covered only by a transparent container does not end a text field's focus. Hover stays on the field, and the press goes to it. Belongs to step 4.
   - Still open: T1 (text at 11–13 px), R7 (scaling at a scale factor ≠ 1), R8 (standby, device loss), E8 (cost of the hover test with a large tree).
2. **Redraw system** (M). Section 4, including `Ui::next_deadline()` and the caret blink as a deadline. From here on, idle is verified with every change. **Done.**
   - iron_oxide: `Ui::schedule(element, at)`, `cancel`, `next_deadline` and `run_due(now)` replace the tick queue. `Widget::tick` gets `now` and returns its next deadline. `Ticking<T>` and `UiEvent::Tick` are gone (only home_storage_vulkan used them, and it already no longer builds). `Ui::window_event` no longer calls `request_redraw`; the caller checks `is_dirty`.
   - cad has `UI` and `SURFACE` as flags. The other flags from Section 4 and the animation set come with the first code that produces them, starting with the camera and the rotating cube in step 3.
   - Measured: idle 0 frames, 0 wakeups. A focused text field costs 2 frames/s and about 4–5 wakeups/s (before: about 60 wakeups/s). Debug frames still allocate about 25 times (R6, step 6).
3. **Vulkan base and viewport** (M). `VkBase` config (prefer the discrete GPU, features, extensions); the A2 pass structure: 3D pass with its own MSAA and depth into the Canvas rectangle, then the UI pass with `LOAD`; input for the Canvas. A rotating test cube orbited by the middle mouse button is the done criterion. (R1, R2) **Done.**
   - iron_oxide: `VkBase::create` takes a `DeviceConfig` (GPU preference, extra extensions, which also filter out GPUs lacking them, features). `IRON_OXIDE_GPU` still overrides. `Resources::custom_draws()` gives the Canvas rectangles after the UI update.
   - The cube does not spin by itself: a permanent animation would end idle at 0 frames. It turns only while the middle button orbits it.
   - Measured: a camera frame costs 0.3–0.5 ms in total, with no UI work and 0 allocations. Idle is 0 frames. No validation messages.
4. **Input core** (M). **Done.**
   - Mouse buttons in `UiEvent` (E1): `Press(MouseButton)` / `Release(MouseButton)`. Widgets react to the left button only. `RightPress`, `RightRelease`, `TouchRelease` and `From<TouchPhase>` are gone; they were never produced or used.
   - Routing rule (E2):
     - The hover test clears the hover first, so a move onto nothing ends it with `HoverEnd`. This fixes the press that went to a stale hovered text field.
     - `Ui::hovered_canvas()` says whether the cursor is over a Canvas, and the app routes viewport input by it. This replaces the rectangle test.
     - `CursorLeft` clears the hover.
   - Event queue: an unbounded FIFO (`push_event` / `pop_event`), drained by the app every wakeup. It replaces the 2-slot `QueuedEventHandler`. The typed payload (f64 values, commands) comes with its first producer, the number field (step 5).
   - Modal router (E3): `app/modal.rs`, with the orbit drag as the first modal.
   - Pointer grab (E4): Locked, falling back to Confined, a hidden cursor, raw motion, and the cursor restored at the end. With raw deltas an edge warp is not needed. Device events are off outside a grab, so the loop doesn't wake on every mouse move on the desktop.
   - Move coalescing (E8): one hover test per batch of events.
   - Shortcuts (E5, E6, E7): `app/shortcuts.rs`, physical keys plus modifiers, contexts `Global` and `Orbit`. Home resets the view, F11 toggles fullscreen, Escape cancels the orbit. A focused text field gets every key first.
   - Tested with posted messages (Windows):
     - Clicking the field starts the 2 frames/s blink.
     - A click on the empty panel ends the focus and the blink; that is E2.
     - Home and Escape during the orbit each draw one camera frame; F11 there and back draws one surface frame each way.
     - A middle press on the panel starts no orbit.
   - Still open: the orbit with a real mouse (raw motion cannot be posted); the scene/part/tool contexts, which come with their tools; the E8 cost with a large tree.
5. **Number field** (M). **Done.** Drag changes, double-click types, Shift fine, Ctrl stepped. Emits `Begin`, `Preview(value)` per step, `Commit` or `Cancel`; the doc layer makes one undo entry on `Commit`, and `Esc` restores the value from `Begin`. (W1, W3)
   - iron_oxide `NumberField`: a `Container` frame and a `TextInput` child, so no layout or text code is duplicated. Drag with a 3 px threshold, Shift for a tenth, Ctrl snapped to `step`, Esc cancels. A double click types; Enter or a click outside commits, Esc or text that is not a number cancels.
   - Events: `UiEvent::Value(ValueChange)` with `Begin`, `Preview`, `Commit`, `Cancel`. This is the typed payload the step 4 queue was waiting for. Commands as a payload come when a widget first produces one.
   - Endless drag: the field asks for a pointer lock (`Ui::request_pointer_lock`). cad grants it with the `PointerGrab` from step 4, and while it is held the field gets raw `UiEvent::Motion` and no cursor moves. An app that grants nothing (slice) keeps sending `Move`.
   - Keys reach a captured element when nothing has focus, so Esc reaches a running drag. `Ui::wants_keyboard()` covers both cases.
   - Losing window focus cancels a running drag: `Ui::cancel_capture()` sends `UiEvent::CaptureLost`.
   - cad: the first `doc` layer. A `Document` changes only through `Command`s, with preview, commit, cancel, undo and redo. A drag is one undo step and Esc restores the value from before the drag (W3). Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z. The field drives the cube's edge length, and the scene redraws under the new `DOCUMENT` flag.
   - Tests: 4 for the undo history in `src/tests/doc.rs`.
   - Posted messages: a double click starts typing. Typing "3.5" and Enter gives one `document` frame, the field shows 3.50 and the cube grows. Press, a 10 px move and Esc give no document frame, because there was no preview.
     - The posted test is unreliable. Windows sends a mouse-leave whenever the real cursor is outside the window, and when it lands between a posted move and the press, the press finds no hover.
     - Dragging with raw motion, and Ctrl+Z, cannot be posted.
   - Still open:
     - The drag with a real mouse, and undo by key.
     - Ctrl+Z inside a focused text field goes to the field, which has no undo of its own yet (W4, step 7).
6. **Drawing costs, layers and overlays** (M). **Done.**
   - Persistent buffers (R6): iron_oxide's `DrawList` keeps its batches and resets a length, and one grow-only `HostBuffer` (power-of-two growth, mapped for its whole life) holds every material's instances, vertices and indices. The per-material buffers and the `PERSISTENT_BUFFERS` switch are gone. `HostBuffer`, `find_memory_type` and `allocate` are shared with cad's mesh and depth images and with slice's chart texture.
   - Layers (R5): `Layer` is `Base`, `Overlay`, `Popup`, `Tooltip` or `Drag`, given to `add_child_to_root`. Roots are drawn and hit-tested in layer order, and batches never merge across layers. The `Absolute` → z 500 special case is gone; slice's 13 popups are on `Popup`. `DrawInfo::clip` intersects with the parent's clip.
   - Overlay (V1): `Resources::overlay`, a second `DrawList` that `Ui::overlay` refills each frame. It is drawn after the UI's `Base` layer and before its `Overlay` layer, and it shares the UI's font and materials. The camera only marks `CAMERA`, never the UI tree.
   - Primitives (V2): the `Line` material (`shaders/ui/line.slang`), an instanced, anti-aliased capsule with dashes. `Overlay` has `line`, `polyline` (the dash continues around corners), `arc`, `arrow` and `text`. Widths and dashes are logical pixels.
   - cad `render`: `annotations.rs` dimensions the cube's edge (extension lines, a dimension line with arrows, the label); `gizmo.rs` draws a constant-size axis gizmo at the origin and highlights the axis under the cursor (V5). Hover changes mark the new `OVERLAY` flag.
   - Status line (V3): a bar along the bottom (`ui::show_status`), filled by `app/status.rs` after each batch of events: the orbit, the value of a field being changed, the hovered handle, or the default keys. The text is rebuilt into a buffer it keeps, and an unchanged text dirties nothing.
   - Measured (Windows, release):
     - A caret-blink UI frame makes 0 allocations once the buffers have grown (about 25 before). The first frame makes 40 to 52.
     - A camera frame with annotations and gizmo: 0 allocations, UI update 0.00 ms.
     - Hovering a gizmo axis: one frame with `overlay` and `ui` (the status text), UI 0.01 ms.
   - Still open:
     - Dragging the gizmo handles: they come with the first tool that moves something.
     - The field's status text during a real-mouse drag (raw motion cannot be posted).
     - `UiUnit::FILL` is `Relative(1.0)`, the whole parent, not the space left over (`Fill(1.0)`). The name invites the mistake; rename it with the theme work in step 9.
7. **Widgets** (M). Text field completion including the Windows clipboard via `windows-sys` (W4, E9); toggle, checkbox, segmented, dropdown, Tab focus and keyboard activation (W5); context menu with submenus (W6); tooltips (W14). **Done.**
   - Text field (W4): word moves and word deletes with Ctrl, Home/End (Ctrl for the text ends), double click selects a word, triple click all, focus by Tab selects all. Its own undo and redo (`text_edit::History`, 100 steps, typing and erasing merge into word-sized steps), so step 5's open Ctrl+Z item is closed. A single-line field scrolls horizontally to keep the caret visible and clips its text. Control characters are not typed; a paste into a single-line field keeps the first line.
   - Clipboard (E9): `iron_oxide::clipboard` on Windows through `windows-sys` 0.52 (already in the tree; features `Win32_System_DataExchange` and `Win32_System_Memory`), behind the `clipboard` feature. `CF_UNICODETEXT`, `\r\n` converted both ways, a busy clipboard retried 10 times.
   - Keyboard (W5): the UI gets every key first, routed to the open menu, then the focused element, then the captured one. A Tab nobody used moves the focus (`Ui::focus_next`, Shift backwards). `Widget::focusable` says `No`, `Ring` or `Caret`; the UI draws the ring itself, only after Tab, and a mouse press hides it. Buttons activate with Space and Enter. cad's shortcuts get only the keys the UI did not use, so `Ui::wants_keyboard` is gone.
   - Controls: `Toggle` (checkbox and switch), `Segmented`, `Dropdown` (opens a menu; Space, Enter or Alt+Down open it, Up and Down change it). They report `UiEvent::Toggle`, `Choice` and `Menu`, and share their layout helpers in `ui::control`. cad's panel uses them for the display settings (dimensions, gizmo, units, precision) and a Reset view button.
   - Menus (W6): `Ui::open_menu` with items, shortcuts, checks, disabled items, separators and submenus. A submenu stays open while the pointer moves towards it (a triangle test, 300 ms grace), so a diagonal move across other rows does not close it. Menus flip and clamp at the window edges and are fully keyboard driven. Popups are added and removed in `settle_popups`, never in the middle of dispatch, because a new root moves the others. cad opens a context menu with a right click on the viewport.
   - Tooltips (W14): `UiElement::with_tooltip(text, shortcut)`, shown after `Ui::tooltip_delay` (600 ms by default; 80 ms when moving on from a tooltip that just closed), hidden by a press. The tooltip's deadline goes into `next_deadline`, so waiting costs no frames.
   - Tests: iron_oxide now has `src/tests/` (text edit history and word moves, click counting, popup placement), 10 tests; cad has one more `doc` test.
   - Measured (posted messages, Windows, release): frames 0.2 to 0.5 ms, UI update 0.01 to 0.14 ms. Tab focus, Space toggling, the dropdown, the context menu with the submenu aim, menu activation, tooltips and the field's scrolling all work.
   - Still open:
     - Ctrl shortcuts in fields and the clipboard round trip with a real keyboard (Ctrl cannot be posted).
     - IME composition.
     - Dragging after a double click extends by characters, not by words.
     - Tabbing out of a number field commits and redraws the document even when the value is unchanged.
     - Menu mnemonics (Alt+letter).
     - The focus ring is not clipped by a scrolling parent (scrolling comes in step 8).
8. **Layout** (M). Splitter (L1), collapsible panels with `layout_changed` built in (L2), horizontal and nested scrolling with a scrollbar (L6). **Done.**
   - Splitter (L1): iron_oxide `Splitter`, two panes with a 5 px divider between them. One pane (`fixed`) keeps its size in logical pixels when the window changes, the other takes the rest, and neither goes below `min`. Dragging marks only the layout, and the scene's viewport follows in the same frame, so nothing flickers. Esc during the drag restores the size. A too-small window clamps the size it shows, not the one it keeps.
   - Collapsing (L2): `Ui::set_shown` hides an element with everything inside it. It takes no space, gets no input, loses the focus, capture and hover inside it, and marks the layout and the hover itself. `Section` is a collapsible group (a click, Space or Enter toggles it; Left closes, Right opens) and reports `UiEvent::Toggle`. `Splitter::set_collapsed` hides the fixed pane; cad binds it to `N` and to the context menu's "Side panel".
   - Scrolling (L6): `ScrollPanel` scrolls vertically, horizontally or both (`ScrollAxes`). A scrollbar takes its own strip beside the content on each axis that overflows, so it never covers the content or takes its clicks. The thumb can be dragged, a click on the track moves a page, and Shift turns the wheel horizontal. It moves its children without a layout pass, as before. The wheel goes to the innermost area that can still move that way. A gesture (events less than 250 ms apart) stays with the area that took its first step, so an inner list at its end never hands the rest of a flick to the panel around it. Tab scrolls every area around the focused element so the element shows.
   - Clipping: `Widget::child_clip` gives the rectangle children are drawn and hit in. Drawing, the hover test and the focus ring all use it, so content scrolled out of view cannot be clicked, and step 7's unclipped focus ring is fixed.
   - Input fixes:
     - A press or wheel event with nothing hovered (a tap, or the first event after the pointer re-enters) now runs the hover test first.
     - An event that finds a new hover target now reaches it; before, the target only got the hover's `Move`.
     - Toggle, Segmented, Dropdown and Section passed the wheel on to nothing; they now let it through to the scroll area.
   - cad: the side panel is a `Splitter` pane holding a `ScrollPanel` with the sections Text, Cube, Display, View and History. History lists the undo steps (`Document::history`) in a nested area that scrolls both ways, with the newest step in view and undone steps dimmed.
   - Tests: 5 in iron_oxide (`src/tests/scroll_panel.rs`, `src/tests/splitter.rs`), 1 in cad (`history`).
   - Measured (posted messages, Windows):
     - Release: a frame while dragging the divider takes 0.2 to 0.3 ms, of which the UI takes 0.01 ms.
     - Debug: the same frames make 0 allocations, with the UI under 0.3 ms.
     - Scrolling, the nested gesture latch, horizontal overflow, collapsing and Tab reveal were checked on screenshots.
   - Still open:
     - Keyboard scrolling (Page Up/Down) needs a focusable scroll area.
     - The divider cannot be reached by keyboard.
     - A drag below the minimum does not collapse the pane.
     - Pane sizes are not saved (L5, M3).
     - Touch scrolling is not tested.
   - Theme (T4, pulled forward from step 9): iron_oxide has no look of its own. `iron_oxide::ui::Theme` holds a `Palette` (surface, border, accent, text, dim, disabled, tooltip and focus colours) and `Metrics` (font sizes, control and row heights, corners, scrollbar and divider widths, in logical pixels). The application passes it to `Ui::create`; widgets read it from `BuildContext` and `DrawInfo`, and `Ui::set_theme` restyles everything at the next update. Proportions inside one widget's drawing and interaction timings stay in the widget. cad's look is in `src/ui/theme.rs`, slice's in its palette module.
9. **Text and appearance** (S each). Theme struct (T4, done early, see step 8), tabular digits (T2), atlas charset and visible fallback glyph (T3), MSDF icon font (T5), DPI scaling of borders, shadows and scroll steps (R7), the 11-13 px text test (T1). **Done.**
   - Text size at runtime: text gets its size from a role, `FontSize::Body` or `Small`, which the theme's `Metrics` resolve, or a fixed `FontSize::Px`. `Ui::set_theme` with other sizes re-lays out all text, controls and menus in one UI frame (measured 0.02 to 0.03 ms). A settings page can change the text size while the program runs.
   - T2: `TextLayout::tabular_digits` gives every digit the widest digit's advance (`Font::digit_advance`), centred. Number fields, cad's status line and the dimension label use it.
   - T3: a character missing from the atlas draws U+FFFD, or `?` where the atlas lacks that. cad's test `font_covers_cad_text` checks the atlas for äöüÄÖÜß ø ° ± µ ² ³ × ÷ ≈ ≤ ≥ € … – — quotes ½ ¼ ∅ Δ π, all of ASCII and every icon. Inter 4.1 has neither ⌀ nor U+FFFD: ∅ stands in for the diameter, and a missing character draws `?`.
   - R7: borders and 1 px lines are scaled through one rule (`line_px`: rounded, never below 1 px), and shadow offset and blur through `Shadow::instance`. `Container`, `Button` and `Absolute` draw through one `draw_box`. The text cache is keyed on the physical font size, so a scale change re-lays out text. `Ui::set_scale_factor` takes the change; cad calls it on `ScaleFactorChanged`, which is what moving the window to another monitor sends. Checked on screenshots at 100, 150 and 200 % by switching at runtime: one UI frame, no stray frame. The menu shadow now has a colour (`Palette::shadow`).
   - T1: the old atlas (80 px per em, a distance range of 4 atlas px) gave 0.55 screen px of range at 11 px and 0.65 at 13 px; msdfgen needs at least 1, about 2 for small text, and the shader compensated with `pxRange * sd * 1.4`, which made 11 px thin and soft. The atlas is now built by `font/atlas.sh` with msdf-atlas-gen 1.4: 40 px per em and a range of 8, so 2.2 screen px at 11 px. The shader uses msdfgen's reference formula, `clamp(max(pxRange, 1) * (sd - 0.5) + 0.5, 0, 1)`. Checked on screenshots: 11 and 13 px are sharp and full, 200 % too. The atlas shrank from 825 to 444 KB; its unused "JetBrains Mono" variant is gone.
   - T5: icons are glyphs. The atlas has an `Icons` variant (Lucide, ISC) beside Inter Medium (OFL); `ArteryFont::combined` merges it into the text font, so any text can hold an icon at its code point. `FontSize::Icon` resolves to `Metrics::icon_size`. `MenuEntry::icon` shows one in a menu's left column, centred on its ink, where a check mark would be. cad names its icons in `src/ui/icons.rs` and uses them in the context menu; `font/icons.charset` lists what the atlas holds. slice ships the same atlas. The licences are in `font/`.
10. **Robustness** (M). Device loss, standby, minimize (R8). Worker wake-up through `EventLoopProxy` documented (R4). **Done, except a standby test on real hardware.**
   - R8: device and surface loss are reported where Vulkan reports them (fence wait, acquire, submit, present, surface query, swapchain creation) as `render::Lost`; the app destroys the renderer and creates a new one on the same window, then redraws everything. iron_oxide's `Swapchain::update_caps` and `recreate` return their Vulkan error instead of panicking, and `recreate` keeps the old swapchain when creation fails. A rebuild uses the surface's current size, so a window minimized before `Resized` arrived draws nothing instead of creating a zero-sized swapchain.
   - Measured with a temporary hook that reported `Lost` on demand (a real driver reset cannot be triggered here): 41 losses in a row, each followed by one complete frame; recreation takes 330 to 400 ms (median 340 ms), mostly instance and device creation; working set 181, 179 and 188 MB after 1, 21 and 41 losses, so no leak. Minimize: 0 frames while minimized, one frame on restore. Resize through `SetWindowPos`: no error.
   - R4: documented in `CLAUDE.md` (app). Checked with a temporary worker thread sending through an `EventLoopProxy`: each message woke the sleeping loop within 0.05 to 0.14 ms and drew exactly one frame under its flag. No user event type is added until the first worker exists.
   - Still open:
     - Standby and resume on real hardware (sleep the machine with cad open; the log shows a `lost` line if the GPU was lost).
     - A real driver reset (`dxcap -forcetdr`, from the Windows Graphics Tools, needs admin).
     - Allocation failures inside iron_oxide (`Resources`, uploads) still panic; per the Vulkan spec they only report out of memory, not loss.
11. **M0 exit check.** Every "from M1" item of `PLAN_EN.md` Section 4, with its proof. "Live" means driven on December 8 with real input through `SendInput` (raw mouse motion, scancodes on the German layout), which posted messages could not do.

    | ID | Proof | Open |
    |---|---|---|
    | R1, R2 | Step 3: one device, scene pass into the viewport rectangle, UI on top. | — |
    | R3 | Idle again: 1 startup frame, then 0 frames in 10 s (release). | — |
    | R4 | Step 10: a proxy message wakes the loop in 0.05–0.14 ms, one frame. | — |
    | R5 | Step 6: layers; menus and tooltips above panels and viewport. | — |
    | R6 | Step 6: 0 allocations per steady frame, UI and camera. | — |
    | R7 | Step 9: screenshots at 100, 150, 200 %, switched at runtime. | — |
    | R8 | Step 10: 41 simulated losses, minimize, resize. | Standby on real hardware. |
    | E1 | Step 4: `Press(MouseButton)`; modifiers are separate state. | Shift/Ctrl + middle get meanings with the camera (M1, 3.1). |
    | E2 | Steps 4, 8: viewport input only through `Ui::hovered_canvas`; the wheel bubbles to scroll areas. | — |
    | E3 | Step 4: orbit modal gets every event. Live: 100 camera frames, UI untouched. | — |
    | E4 | Live: a 2000 px raw drag on the number field changed the value by the full 19.8 while the cursor stayed at the field; the orbit the same over 3000 px. | — |
    | E5 | Step 4: contexts with lookup order. | Scene, sketch and part contexts come with their tools. |
    | E6 | Steps 4, 7: the UI gets keys first. | — |
    | E7 | Live, German layout: `3,5` typed commits 3.50 (`parse_number`); Ctrl + the key labelled Z undoes, Ctrl + labelled Y redoes. Tests `tests::number_field`, `tests::keys`. | — |
    | E8 | Step 4: moves coalesced, one hover test per batch. | Cost with a large tree (W9, M3). |
    | L1 | Step 8: divider drag, viewport follows in the same frame. | Window resize flicker, by eye. |
    | L2, L6 | Step 8. | — |
    | W1 | Live: drag, double click and typing. Step 5: Shift, Ctrl. | — |
    | W3 | Live: the drag made one history entry; a second drag cancelled by Esc restored 21.80 and added none. | — |
    | W4 | Step 7. | IME. Ctrl keys inside a field with a real keyboard (now drivable with `SendInput`). |
    | W5, W6 | Step 7. | — |
    | W14 | `Ui::tooltip_delay` is adjustable at runtime. | A user setting comes with preferences. |
    | V1, V2, V3, V5 | Step 6. | Handle drags come with the first tool. |
    | T1–T5 | Step 9. | — |

    Found on the way:
    - Memory budget (`PLAN_EN.md` Section 2, < 100 MB including the driver). Measured as the private working set (Task Manager's "Memory"): the working set also counts driver code pages shared with every other process that uses the GPU. Measured stage by stage (Windows, RTX 5080, release):

      | Stage | Private working set |
      |---|---|
      | Process, window, font | 2 MB |
      | Vulkan instance and device | +30 MB (driver) |
      | First swapchain | +45 MB (driver: NVIDIA presents windowed Vulkan through DXGI, loading D3D12, DirectComposition and its D3D driver) |
      | First present | +11 MB (driver) |
      | iron_oxide's 16 MB host-visible pool | +16 MB, resident in full although it held a 64-byte uniform after start-up |

      Fixed: the pool is gone. `MemManager` is only the device-local texture pool; uniforms, meshes and chart data are `HostBuffer`s sized to need, and an upload stages through a `HostBuffer` freed after the copy. **109 → 94 MB** private working set (working set 179 → 165 MB). The rest is driver; the levers left are outside cad: NVIDIA's "Vulkan/OpenGL present method" setting (native instead of DXGI layered) and the Intel Vulkan driver the loader loads alongside (about 7 MB). 94 MB leaves little room: M1's budget measurement watches it.
    - `KeyModifiers::Ctrg` in iron_oxide renamed to `Ctrl` (slice updated). The dead `graphics/buffer.rs`, `graphics/camera.rs` and `VulkanImage::save_to_png` are removed; `graphics::as_bytes` replaces five hand-written byte casts.

M0 is done when every "from M1" item of `PLAN_EN.md` Section 4 is met and the idle measurement shows 0 frames.

    - Resize flicker (L1): the swapchain is recreated with `old_swapchain`, so what remains is Windows filling the strip a live resize exposes before the next present. winit registers its window class without a background brush; `iron_oxide::graphics::set_window_background` gives it one, and cad uses the viewport's colour, which is what that strip shows once drawn. During a scripted border drag the strip sampled as the viewport colour every time; a one-frame flash is still judged by eye. The brush makes Windows wait for the frame at the new size, so a resize step lasts one frame: 15 to 21 ms, of which recreating the swapchain is 7 to 10 ms and reallocating the MSAA and depth targets 3 ms. Tried and reverted: a monitor-sized swapchain presented one-to-one (`VK_*_swapchain_maintenance1` with present scaling), recreated only when the window outgrows it. Resize steps fell to 7 to 10 ms (one vblank at 143 Hz), but VRAM rose by 115 MB, GPU-shared memory by 32 MB at start, and the resize felt slower.

M0 is done. Next: `PLAN_M1.md`.

Open on the side: standby on real hardware (step 10); slice's `text()`/`label()` helpers in `order_tab.rs` take fixed pixel sizes, so slice's text does not follow a theme size change.
