# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Where things stand

- `PLAN_EN.md`: the overall plan (goals, budgets, interaction, requirements, kernel, milestones).
- `PLAN_M1.md`: the current work (milestone M1: viewport, camera, selection, modal tools). It records the starting point, the decisions already made and the order of the steps. Read it before starting anything. Do not reopen a decision recorded there unless the user asks.
- `PLAN_M0.md`: the finished UI framework work, with its decisions and measurements. Its decisions still hold.

The UI framework is `iron_oxide` at `../iron_oxide` (own crate, used through a path dependency). `../slice` is an existing app built on it and the reference for how the framework is used. Breaking `iron_oxide`'s API is allowed; `slice` gets updated afterwards.

## Commands

```bash
cargo build [--release]
cargo run [--release]
cargo check --tests --examples
cargo test --release -- <module>::   # narrow filter, never the whole suite
```

## Rules

- Dependencies only point downward: `app → ui / render / io → doc → sketch / assembly → kernel → math`. `kernel` knows nothing about Vulkan or UI, and everything from `doc` down runs without a window.
- Every change to the document is a command. That gives undo, command search and scripting from one source.
- Every new third-party crate needs a written justification. A crate already in the dependency tree (for example `windows-sys 0.52`, which winit pulls in) only needs its features enabled.
- No redraw without a reason. Every frame has to be traceable to a dirty flag, an input event, a running animation or a worker message (see `PLAN_M0.md`, redraw system).
- Performance budgets from `PLAN_EN.md` Section 2 are hard limits. A feature that breaks one does not go in as is.

## Design

Build the proper architecture directly. Do not patch around a problem: before changing code, look at the whole picture (the callers, the neighbouring modules, the plan) and put the change where it belongs, even if that means restructuring what is there. A fix that only works at one call site is not a fix.

- No duplicated code. When the same logic is needed twice, it gets one home that both use. Before writing a helper, check whether one already exists, in this crate or in `iron_oxide`.
- Every module has one clear responsibility. If a change does not fit any module cleanly, the structure is wrong; fix the structure rather than forcing the change in.
- Prefer a small number of general mechanisms over many special cases (one redraw system, one event queue, one command path for undo).
- Code must stay organized and maintainable for years: clear names, clear ownership, no dead code, no temporary workarounds left behind.
- When the right fix is larger than the task at hand, say so and propose it instead of quietly patching.

## Style

Unit tests live in `src/tests/`, one file per module under test (`src/tests/math.rs` tests `math`), never in inline `mod tests` blocks.

Do not write `0.0_f32` or similar suffixes. Always prefer the plain number: `0.0`.
All comments need to be in English, not in German.

Comments describe the code, not the edit. Never write a comment about what you
changed, added, moved, or why you changed it: no "was X, now Y", no "kept for
compatibility", no "moved here from foo.rs", no "NEW:". That belongs in the commit
message or the chat, not in the file. The next reader has no idea what the previous
version looked like and does not care.

Keep comments short. Only comment what is not immediately understandable from the
code: a non-obvious invariant, a unit, a reason the naive approach fails, a
reference to a paper or reference implementation. Do not restate what the line
already says, and do not write a paragraph where a line does.

No banner or separator lines in comments: no `// =====`, no `// -----`, no boxed
headers. They add lines without adding information and make the file look more
verbose than it is. A section heading is one plain comment line.

## Architecture

Extend this section as modules appear: one paragraph per module, describing what it owns, its invariants and file formats. Do not describe the history of how it got there.

`app`: the winit event loop, the redraw state, input routing and the frame stats. Event handlers never draw or do frame work. They only mark `RedrawFlags` in `Redraw` (`app/redraw.rs`): `UI` when the UI tree is dirty, `SURFACE` when the window size changed, `CAMERA` when the camera moved, `DOCUMENT` when the document changed, `OVERLAY` when only the 3D overlay changed (a hovered handle). `about_to_wait` drains the UI's event queue (`Ui::pop_event`; the queue is unbounded, so it must be drained every wakeup), applies the UI's cursor icon (a hover alone dirties nothing, so this cannot wait for a frame) and runs the UI's due deadlines (`Ui::run_due`), requests one frame if anything is dirty, and sleeps with `ControlFlow::Wait`, or `WaitUntil(Ui::next_deadline())`. A minimized window never requests a frame. On `RedrawRequested` the frame applies the flags it takes (swapchain rebuild only on `SURFACE`, a no-op if the size is unchanged), then draws. If nothing was presented, the flags are marked again. A frame with no flags counts as `system`. After the events, `app/status.rs` writes the status line: the running modal, the value a field is changing, the hovered handle, or the default keys. It reuses its text buffer, and an unchanged text dirties nothing. New kinds of frame work (camera, transforms, geometry, picking, overlays, animations) get a flag in `RedrawFlags` and are applied in the same place. Every drawn frame prints one stats line to stdout, and exit prints the totals. Debug builds count heap allocations per frame through a counting global allocator (`app/alloc_count.rs`). The stats never go into the window title, because `set_title` wakes the event loop itself.

Input routing (`app/mod.rs`) has one order:
1. A running `Modal` (`app/modal.rs`) gets every input event and the UI gets none. Its start clears the UI hover (`Ui::clear_hover`), and its end sends a move at the restored cursor position (`Ui::pointer_moved`).
2. `CursorMoved` is coalesced. The latest position is stored and given to the UI once, before the next other event or in `about_to_wait`.
3. Keys go to the UI first (open menu, then the focused element, then the captured one; an unused Tab moves the focus). Only a key the UI did not use goes to the shortcuts (`app/shortcuts.rs`): bindings of a `KeyCode` plus modifiers, in a `Context`, looked up from the active modal's context down to `Global`. A bound chord is swallowed whole, its releases and repeats included. The `KeyCode` comes from `iron_oxide::ui::shortcut_key`, which text fields use for their Ctrl keys too: a letter key counts as the Latin letter its layout puts on it (Ctrl+Z is the key labelled Z on QWERTZ), any other key, and any key of a non-Latin layout, by its position.
4. Everything else goes to the UI. What lands on the Canvas with id `VIEWPORT_CANVAS` (`Ui::hovered_canvas`) belongs to the viewport. A middle press there starts the orbit modal.

A UI drag that asks for a pointer lock (`Ui::pointer_lock_requested`, from a number field) gets the same `PointerGrab`, started and ended in `about_to_wait`. While it is held, the app reports it with `Ui::set_pointer_locked` and forwards raw motion through `Ui::pointer_motion`. A field's `ValueChange` events map onto the document: `Preview` previews, `Commit` commits, `Cancel` cancels, and the scene is redrawn under `RedrawFlags::DOCUMENT`. Ctrl+Z undoes, Ctrl+Y and Ctrl+Shift+Z redo, unless a focused text field uses them for its own history. A right press on the viewport opens the context menu (`ui::context_menu`); its items arrive as `UiEvent::Menu(id)` with the message `CONTEXT_MENU` and are mapped to actions in `menu_chosen`. The display settings (`render::Display`: dimensions, gizmo, unit, decimals) live in the app, not the document; a change from either the panel or the menu goes through `set_display`, which updates the controls (`ui::show_display`) and marks `OVERLAY`.

A modal that drags holds a `PointerGrab`: the cursor is locked where the platform allows it (confined on Windows and X11) and hidden, deltas come from `DeviceEvent::MouseMotion`, and the cursor returns to its start position at the end. Device events are only listened to during a grab (`DeviceEvents::Never` otherwise), because raw motion anywhere on the desktop would wake the loop. Losing window focus ends a modal, and `Escape` cancels the orbit, restoring the camera.

`render`: owns the Vulkan device (discrete GPU preferred), the swapchain, one frame in flight and the GPU resources. Each frame does two passes over the swapchain image (decision A2):
- **Scene pass** (`scene_pass.rs`): 4x MSAA color and D32 depth, reverse Z (clear 0, compare `GREATER`), resolved into the swapchain image. Its render area is the viewport: the `Canvas` with id `VIEWPORT_CANVAS`, as `Resources::custom_draws` reports it after the UI update, intersected with its clip.
- **UI pass** (`ui_pass.rs`): loads the image and clears everything outside the viewport to the background. It then draws the UI over the whole window. Without a viewport, a barrier replaces the scene pass.

`Renderer::create` gives the window the viewport's background (`scene_pass::BACKGROUND`, through `iron_oxide::graphics::set_window_background`), which Windows shows in the strip a live resize exposes before the next present. The MSAA and depth images are transient, window-sized and allocated on their own (`memory.rs`, lazily allocated memory where the GPU has it). After the UI update, the frame refills the overlay (`Ui::overlay`) for the viewport: `annotations.rs` dimensions the cube's edge, and `gizmo.rs` draws the axis gizmo at the origin at a constant pixel size, with the axis under the cursor (`Renderer::hover_gizmo`) drawn wider. Overlay content is projected with `OrbitCamera::project` and is never part of the UI tree, so the camera never dirties it. `mesh.rs` holds the shaded mesh pipeline: position and normal vertices, view and projection as push constants, headlight shading. `camera.rs` holds the orbit camera (Z up, f64). Shaders are Slang in `shaders/`, compiled to `spv/` by `build.rs` through `iron_oxide::shader_build`. `draw_frame` returns `Ok(None)` when nothing was presented (minimized, or an out-of-date swapchain rebuilt). A rebuild takes the surface's current size as the extent, not the one the app last heard of. Frame pacing: where the device has `VK_KHR_present_id` and `VK_KHR_present_wait` (`VkBase::present_wait`), every present carries an increasing id, and after the frame the app calls `Renderer::wait_shown`, which blocks until that image is on screen (at most 100 ms). So at most one image waits in the queue, and the next frame samples input as late as possible; the frame stats print the wait as "shown after". Without the extensions the wait is skipped. `DeviceLost` and `SurfaceLostKHR`, from the fence wait, acquire, submit, present, the surface query or swapchain creation (iron_oxide's `Swapchain::update_caps` and `recreate` return them), become `render::Lost`; any other Vulkan error panics. On `Lost` the app (`renderer_lost`) destroys the renderer, creates a new one on the same window (about 340 ms), marks the UI dirty, because its draw data lived in the old renderer, and draws the failed frame again.

Worker threads (none yet) report through winit's `EventLoopProxy`: the event loop gets a user event type, a worker holds a proxy and sends its result, and `user_event` stores it and marks the matching `RedrawFlags`; it never draws. The `Ui` is not `Send` and stays on the main thread. A sent event wakes a sleeping loop within about 0.1 ms.

`math`: f64 `Vec3` and column-major `Mat4` (`look_at`, `perspective_reverse_z` for Vulkan clip space with infinite far). Geometry stays f64; conversion to f32 happens only for the GPU.

`ui`: builds the application's panels into the `iron_oxide::ui::Ui` tree (`build`): a `Splitter` with the side panel (a `ScrollPanel` of collapsible `Section`s) and the viewport canvas, above the status bar. It shows the status line (`show_status`), the document's values after a change that did not come from a field, such as undo (`show_document`), and the undo history (`show_history`, rebuilt after every commit, undo, redo and display change). `toggle_panel` collapses the side panel (`N`). Each control's events carry a message constant from this module (`CUBE_EDGE`, `DIMENSIONS`, ...), and the context menu's items an id from `ui::menu`. Controls that the app updates are found by element name.

`doc`: the document. Its state changes only through `Command`s; applying a command returns its inverse. `preview` applies a command without recording it, `commit` applies one and records it as one undo step together with the preview before it (a commit that changes nothing records nothing), and `cancel` undoes the running preview. `undo` and `redo` cancel a running preview first. The previews between two commits change one value, so the inverse of the first preview is the whole undo step. For now the document holds the cube's edge length; `render` draws the cube scaled by it.

iron_oxide draws through `DrawList` (`Resources::ui` and `Resources::overlay`): batches are reused from frame to frame, and one grow-only `HostBuffer` holds every material's instances, vertices and indices, so a steady frame allocates nothing. GPU memory has two homes: host-visible data (draw lists, meshes, uniforms, staging for an upload) lives in `HostBuffer`s of its own, sized to need, and textures are sub-allocated from `MemManager`'s device-local pool. Nothing keeps a large host-visible pool, because the driver makes such memory resident in full. `graphics::as_bytes` is the one view of GPU data as bytes. UI roots have a `Layer` (`Base`, `Overlay`, `Popup`, `Tooltip`, `Drag`), drawn and hit-tested in that order. The overlay list is drawn between `Base` and `Overlay`, and its `line`, `polyline`, `arc`, `arrow` and `text` take widths in logical pixels and positions in physical ones. `UiUnit::FILL` is the whole parent; the space left over is `UiUnit::Fill(1.0)`.

UI shaders, the UI materials (`Resources::add_ui_materials`), the font-atlas upload and shader compilation for build scripts (`iron_oxide::shader_build`) live in iron_oxide and are shared with slice. The font is `font/harness.arfont` (msdf-atlas-gen, "Inter Medium").

`iron_oxide::ui::NumberField` is the number field: a `Container` frame with a `TextInput` child that shows the value and is only reachable (not `Transparent`) while typing. A drag past 3 px changes the value by `speed` per pixel, Shift by a tenth, and Ctrl snaps to `step`. Esc or `CaptureLost` (`Ui::cancel_capture`, which cad calls when the window loses focus) cancels a drag. A double click starts typing; Enter or a click outside commits, Esc or text that is not a number (`ui::parse_number`, which takes a decimal comma) cancels. It reports `UiEvent::Value(ValueChange)`: `Begin`, `Preview` per step, then exactly one `Commit` or `Cancel`. `NumberField::set_value` shows a value without reporting it.

iron_oxide routes keys in `ui/focus.rs` (`Ui::key_input`): the innermost open menu, then the focused element, then the captured one, each through `Widget::key_event`; a Tab nobody used calls `focus_next`. `Widget::focusable` is `No`, `Ring` or `Caret`; the UI draws the ring around a `Ring` element itself, only while `focus_visible` (set by Tab, cleared by a press). `TextInput` edits through one primitive that records `text_edit::History` (its own undo), keeps the caret visible by scrolling single-line text, and uses `iron_oxide::clipboard` (Windows via `windows-sys`, behind the `clipboard` feature). `ClickCounter` (`ui/click.rs`) counts double and triple clicks for every widget. The controls `Toggle`, `Segmented` and `Dropdown` share sizes and colors in `ui/control.rs` and report `UiEvent::Toggle`, `Choice` and `Menu`; their `set_*` functions show a value without reporting it.

iron_oxide has no look of its own: the application passes a `Theme` (`Palette` and `Metrics`, logical pixels) to `Ui::create`, and widgets read it from `BuildContext::theme` and `DrawInfo::theme`. A widget defines no colour and no size the theme covers; only proportions of its own drawing and interaction timings are constants in it. cad's theme and its panel colours are in `src/ui/theme.rs`.

Text sizes are roles: `FontSize::Body`, `Small` and `Icon` resolve through the theme's `Metrics`, so `Ui::set_theme` resizes all text at runtime; `FontSize::Px` is a fixed size. `TextLayout` caches a layout keyed on the available width, the text length and the physical font size (resolved size times scale factor), so a theme change and a monitor change both re-lay out text. `tabular_digits` gives digits the widest digit's advance; values that change during a drag use it. A character the atlas lacks draws U+FFFD (or `?`). Icons are glyphs: `ArteryFont::combined` merges the atlas's `Icons` variant into the text font, and cad names the code points it uses in `ui::icons`. `font/atlas.sh` builds the atlas (msdf-atlas-gen, Inter Medium and Lucide, the charsets beside it); a new character or icon goes into its charset, then the atlas is rebuilt. Sizes in widgets are logical pixels scaled at draw time: lines and borders through `line_px` (rounded, at least 1 px), shadows through `Shadow::instance`, boxes through `draw_box`. `Ui::set_scale_factor` takes a scale change, which cad calls on `ScaleFactorChanged`. The atlas is 40 px per em with a distance range of 8, which keeps 11 px text above 2 screen pixels of range for msdfgen's reference formula in the text shader.

Layout containers: `Splitter` (`ui/splitter.rs`) lays its two children out as panes along an axis with a draggable divider in the gap between them; the `fixed` pane keeps its logical size and can be collapsed. `ScrollPanel` (`ui/scroll_panel.rs`) lays its children out in a column and moves them by `scroll_offset` without a layout pass; a scrollbar takes a gutter beside the content on each overflowing axis, so it never overlaps a child. `Widget::child_clip` is the one clipping mechanism: drawing, the hover test and the focus ring all honour it. `Ui::set_shown` hides a subtree (the `Disabled` flag) and ends the focus, capture and hover inside it; `Section` and `Splitter::set_collapsed` use it. The wheel bubbles from the hovered element up to the first scroll area that moves; `Selection::scrolling` keeps a gesture with the area that took its first step, and `Ui::scroll_into_view` (called by Tab) reveals an element in every area around it. A widget passes `UiEvent::Scroll` on (returns `None`) unless it scrolls. A press or wheel with nothing hovered runs the hover test first, and an event that finds a new hover is delivered to it.

Popups (`ui/popup.rs`) are menus and the tooltip. Adding or removing a root moves the other roots in memory, so popup changes are queued and applied by `settle_popups` at the end of `handle_input`, `key_input` and `run_due`, at the start of `update` and in `clear_hover`; never add or remove a root during dispatch. `Ui::open_menu(entries, at, message)` opens a `MenuPanel` (`ui/menu.rs`) on `Layer::Popup`; a submenu stays open while the pointer aims at it (triangle test, 300 ms grace), and an open menu swallows every key. A menu reports to its owner: the app (`UiEvent::Menu(id)` with the given message) or an element (a dropdown). `UiElement::with_tooltip(text, shortcut)` shows a tooltip after `Ui::tooltip_delay`; its due time is part of `next_deadline`, and the tooltip root is `Transparent`, so it never takes the hover.
