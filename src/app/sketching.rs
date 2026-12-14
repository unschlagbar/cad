//! Sketch mode: editing one sketch on its plane. A tool places points with
//! clicks, snapped to what lies near the cursor, and each finished curve is
//! one undo step; without a tool a click selects and a drag moves a point.
//! The document holds the sketch; this holds what is drawn toward the cursor.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    time::{Duration, Instant},
};

use iron_oxide::ui::parse_number;
use winit::{
    dpi::PhysicalPosition,
    event::{ElementState, KeyEvent},
    keyboard::{Key, NamedKey},
};

use super::{App, redraw::RedrawFlags};
use crate::{
    doc::{Command, Document, FaceRef, Feature, FeatureId, FeatureKind, ModelRef, OriginPlane, Recipe, Selected, SketchFeature, SketchPlane, SketchRegion},
    kernel::{Element, Surface},
    math::{Transform, Vec3, ray_plane},
    render::{EditedSketch, Renderer, sketch_marks},
    ui,
    sketch::{Anchor, Constraint, ConstraintId, ConstraintKind, Entity, EntityId, Item, Picked, Reference, Refused, Sketch},
};

/// Two clicks on one item within this are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// The drawing tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SketchTool {
    /// Lines from point to point, each starting where the last ended.
    Line,
    /// A centre, then a point on the circle.
    Circle,
    /// A centre, the start, then the end's direction, counter-clockwise.
    Arc,
    /// Two opposite corners.
    Rectangle,
}

impl SketchTool {
    pub fn name(self) -> &'static str {
        match self {
            Self::Line => "Line",
            Self::Circle => "Circle",
            Self::Arc => "Arc",
            Self::Rectangle => "Rectangle",
        }
    }

    /// The clicks one curve takes.
    fn clicks(self) -> usize {
        match self {
            Self::Line | Self::Circle | Self::Rectangle => 2,
            Self::Arc => 3,
        }
    }
}

/// What clicks do while sketching, instead of selecting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Draw(SketchTool),
    /// Each click picks an entity, and the constraint applies once the
    /// picks (the selection) make it.
    Constrain(ConstraintKind),
}

/// What a click in sketch mode came to.
pub enum Clicked {
    Nothing,
    /// A finished curve or an applied constraint, to commit.
    Done(Sketch),
    Refused(Refused),
    /// A pick the running constraint can never take.
    Wrong(ConstraintKind),
}

pub struct SketchMode {
    /// The sketch's feature; `None` until its first curve is drawn.
    pub feature: Option<FeatureId>,
    pub plane: SketchPlane,
    /// From the sketch's plane to the world.
    pub frame: Transform,
    pub tool: Option<Tool>,
    /// The points the running tool has placed.
    placed: Vec<Anchor>,
    /// The sketch as the document evaluates it, and what of the model its
    /// references are.
    document: Sketch,
    document_references: BTreeMap<EntityId, ModelRef>,
    /// What of the model lies on the sketch's plane, as references.
    model: Vec<(ModelRef, Reference)>,
    /// `document` with a reference for each of `model` it does not hold,
    /// which is what tools snap to and draw on; a commit keeps the
    /// references something uses.
    base: Sketch,
    references: BTreeMap<EntityId, ModelRef>,
    /// What can still move in `base`.
    base_moving: BTreeSet<EntityId>,
    /// The constraints `base` does not hold: it could not follow its references.
    conflicts: Vec<ConstraintId>,
    /// `base` with the tool's next curve drawn to the cursor.
    shown: Option<Sketch>,
    /// Where a click would put a point, and whether it snapped.
    pub cursor: Option<([f64; 2], bool)>,
    cursor_anchor: Option<Anchor>,
    /// What a click would select: a constraint's mark before an entity,
    /// before the region around the pointer.
    pub hovered: Option<Item>,
    pub selected: Vec<Item>,
    /// The document's regions of the sketch.
    regions: Vec<SketchRegion>,
    /// A dimension whose value is being typed, and the text so far.
    editing: Option<(ConstraintId, String)>,
    /// The last click without a tool, for double clicks.
    last_click: Option<(Item, Instant)>,
    /// Where the hovered dimension's label stands.
    hovered_label: Option<[f64; 2]>,
    /// The points the cursor lines up with, each drawn as a guide to it.
    guides: Vec<[f64; 2]>,
    /// The pointer in the plane, unsnapped, and how near snaps.
    pointer: Option<[f64; 2]>,
    reach: f64,
    /// What can still move in what is shown.
    pub moving: BTreeSet<EntityId>,
    drag: Option<Drag>,
}

/// A press on a point or a dimension's label, which drags it once the
/// pointer moves.
struct Drag {
    what: Dragged,
    /// The sketch before the drag.
    start: Sketch,
    /// Where the press was, and whether the pointer has left it.
    from: [f64; 2],
    moved: bool,
}

enum Dragged {
    Point(EntityId),
    /// A label, held at `grab` from the pointer.
    Label { constraint: ConstraintId, grab: [f64; 2] },
}

impl SketchMode {
    /// Edits the sketch of `feature`, or a new one on `plane`.
    pub fn new(doc: &Document, feature: Option<FeatureId>, plane: SketchPlane, frame: Transform) -> Self {
        let mut mode = Self {
            feature,
            plane,
            frame,
            tool: None,
            placed: Vec::new(),
            document: Sketch::new(),
            document_references: BTreeMap::new(),
            model: Vec::new(),
            base: Sketch::new(),
            references: BTreeMap::new(),
            base_moving: BTreeSet::new(),
            conflicts: Vec::new(),
            shown: None,
            cursor: None,
            cursor_anchor: None,
            hovered: None,
            selected: Vec::new(),
            regions: Vec::new(),
            editing: None,
            last_click: None,
            hovered_label: None,
            guides: Vec::new(),
            pointer: None,
            reach: 0.0,
            moving: BTreeSet::new(),
            drag: None,
        };
        mode.refresh(doc);
        mode
    }

    /// Takes the document's sketch after it changed; false when the sketch
    /// is gone (an undo before it).
    pub fn refresh(&mut self, doc: &Document) -> bool {
        if self.drag.is_some() {
            return true;
        }
        let Some(id) = self.feature else {
            self.regions.clear();
            self.set_document(Sketch::new(), BTreeMap::new());
            return true;
        };
        let (Some(Feature { kind: FeatureKind::Sketch(feature), .. }), Some(evaluated)) = (doc.feature(id), doc.sketch(id)) else {
            return false;
        };
        if let Some(frame) = doc.frame(id) {
            self.frame = frame;
        }
        self.plane = feature.plane.clone();
        self.regions = doc.regions(id).to_vec();
        self.set_document(evaluated.clone(), feature.references.clone());
        true
    }

    fn set_document(&mut self, sketch: Sketch, references: BTreeMap<EntityId, ModelRef>) {
        self.document = sketch;
        self.document_references = references;
        self.rebuild_base();
    }

    /// The document's sketch with a reference for each of the model's
    /// edges and corners on the plane it does not refer to yet.
    fn rebuild_base(&mut self) {
        let mut base = self.document.clone();
        let mut references = self.document_references.clone();
        for &(model, geometry) in &self.model {
            if !references.values().any(|&m| m == model) {
                references.insert(base.add_reference(geometry), model);
            }
        }
        let regions = &self.regions;
        let exists = |item: &Item| match item {
            Item::Entity(id) => base.entity(*id).is_some(),
            Item::Constraint(id) => base.constraint(*id).is_some(),
            Item::Region(name) => regions.iter().any(|r| r.name == *name),
        };
        self.selected.retain(exists);
        self.editing.take_if(|(id, _)| base.constraint(*id).is_none());
        self.placed.retain(|anchor| match *anchor {
            Anchor::Point(p) | Anchor::On { curve: p, .. } => base.entity(p).is_some(),
            Anchor::Free(_) => true,
        });
        self.base_moving = base.freedom().moving;
        self.conflicts = base.unsatisfied();
        self.base = base;
        self.references = references;
        self.update_shown();
    }

    /// What is shown: the sketch, with the running tool's next curve.
    pub fn shown(&self) -> &Sketch {
        self.shown.as_ref().unwrap_or(&self.base)
    }

    /// The cursor at `at` in the sketch's plane, `None` off the viewport;
    /// `reach` is how near a point or curve snaps, and `mark` the constraint
    /// whose mark is under it, with where its label stands if it is a
    /// dimension. True when what is shown changed.
    pub fn hover(&mut self, at: Option<[f64; 2]>, reach: f64, mark: Option<(ConstraintId, Option<[f64; 2]>)>) -> bool {
        let before = (self.cursor, self.hovered.clone());
        self.pointer = at;
        self.reach = reach;
        self.hovered_label = mark.and_then(|(_, place)| place);
        let mark = mark.map(|(id, _)| id);
        match at {
            Some(at) => {
                let mut anchor = self.base.anchor(at, reach, &[]);
                let entity = self.base.nearest(at, reach, &[]).map(Item::Entity);
                let region = || self.regions.iter().find(|r| r.filled.contains(at)).map(|r| Item::Region(r.name.clone()));
                let hovered = match self.tool {
                    Some(Tool::Constrain(_)) => entity,
                    Some(Tool::Draw(_)) => mark.map(Item::Constraint).or(entity),
                    None => mark.map(Item::Constraint).or(entity).or_else(region),
                };
                self.hovered = hovered;
                self.guides.clear();
                if self.drawing().is_some()
                    && let Anchor::Free(free) = anchor
                {
                    anchor = Anchor::Free(self.align(free, reach));
                }
                let snapped = !matches!(anchor, Anchor::Free(p) if p == at);
                self.cursor = Some((self.base.anchor_at(anchor).unwrap_or(at), snapped));
                self.cursor_anchor = Some(anchor);
            }
            None => {
                self.cursor = None;
                self.cursor_anchor = None;
                self.hovered = None;
                self.guides.clear();
            }
        }
        if self.drawing().is_some() {
            self.update_shown();
            return true;
        }
        (self.cursor, &self.hovered) != (before.0, &before.1)
    }

    /// `at` lined up with the points within `reach` of being level with it
    /// or upright from it (the sketch's, the model's corners, the points the
    /// tool placed), the nearest on each axis; those points become guides.
    fn align(&mut self, at: [f64; 2], reach: f64) -> [f64; 2] {
        let points: Vec<[f64; 2]> = (self.base.entities())
            .filter(|&(id, _)| !self.base.is_handle(id))
            .filter_map(|(id, _)| self.base.point(id))
            .chain(self.placed.iter().filter_map(|&anchor| self.base.anchor_at(anchor)))
            .collect();
        let mut aligned = at;
        for axis in 0..2 {
            let nearest = (points.iter())
                .map(|p| (p, (p[axis] - at[axis]).abs()))
                .filter(|&(_, d)| d <= reach)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((p, _)) = nearest {
                aligned[axis] = p[axis];
                self.guides.push(*p);
            }
        }
        aligned
    }

    /// Draws the running tool's curve from the placed points to the cursor.
    fn update_shown(&mut self) {
        let next = match (self.drawing(), self.cursor_anchor) {
            (Some(tool), Some(cursor)) if !self.placed.is_empty() => {
                let mut anchors = self.placed.clone();
                anchors.push(cursor);
                draw(&self.base, tool, &anchors)
            }
            _ => None,
        };
        let shown = next.as_ref().unwrap_or(&self.base);
        let mut moving = self.base_moving.clone();
        moving.extend(shown.entities().map(|(id, _)| id).filter(|id| self.base.entity(*id).is_none()));
        self.moving = moving;
        self.shown = next;
    }

    pub fn set_tool(&mut self, tool: Option<Tool>) {
        self.tool = tool;
        self.placed.clear();
        self.update_shown();
    }

    /// The running drawing tool.
    pub fn drawing(&self) -> Option<SketchTool> {
        match self.tool {
            Some(Tool::Draw(tool)) => Some(tool),
            _ => None,
        }
    }

    /// A constraint button: applies `kind` to the selection when it makes
    /// one, else runs its tool with the selection as the first picks (none
    /// when they can never make it). The same button again ends the tool.
    pub fn start_constraint(&mut self, kind: ConstraintKind) -> Option<Result<Sketch, Refused>> {
        if self.tool == Some(Tool::Constrain(kind)) {
            self.set_tool(None);
            self.selected.clear();
            return None;
        }
        let picked = self.selected_entities();
        match self.base.pick(kind, &picked) {
            Picked::Complete(constraint) => return Some(self.constrained(constraint)),
            Picked::Partial => self.selected = picked.into_iter().map(Item::Entity).collect(),
            Picked::Wrong => self.selected.clear(),
        }
        self.set_tool(Some(Tool::Constrain(kind)));
        None
    }

    /// A click while a constraint's tool runs: picks the hovered entity
    /// (again: drops it), and applies the constraint once the picks make it.
    /// A pick that cannot belong with the others starts the picks over.
    fn pick(&mut self, kind: ConstraintKind) -> Clicked {
        let Some(Item::Entity(id)) = self.hovered else { return Clicked::Nothing };
        let mut picked = self.selected_entities();
        match picked.iter().position(|&p| p == id) {
            Some(i) => drop(picked.remove(i)),
            None => picked.push(id),
        }
        let mut result = self.base.pick(kind, &picked);
        if result == Picked::Wrong {
            picked = vec![id];
            result = self.base.pick(kind, &picked);
        }
        self.selected = picked.iter().copied().map(Item::Entity).collect();
        match result {
            Picked::Partial => Clicked::Nothing,
            Picked::Complete(constraint) => match self.constrained(constraint) {
                Ok(sketch) => Clicked::Done(sketch),
                Err(refused) => {
                    self.selected.clear();
                    Clicked::Refused(refused)
                }
            },
            Picked::Wrong => {
                self.selected.clear();
                Clicked::Wrong(kind)
            }
        }
    }

    /// A left click at `now`: the running tool places a point, else what is
    /// hovered is selected (`toggle` adds or removes it), and a double click
    /// on a dimension starts typing its value. Returns a finished curve's
    /// sketch to commit.
    pub fn click(&mut self, toggle: bool, now: Instant) -> Clicked {
        let tool = match self.tool {
            Some(Tool::Constrain(kind)) => return self.pick(kind),
            Some(Tool::Draw(tool)) => Some(tool),
            None => None,
        };
        let Some(tool) = tool else {
            let double = matches!((&self.hovered, &self.last_click), (Some(item), Some((last, at))) if item == last && now - *at <= DOUBLE_CLICK);
            self.last_click = self.hovered.clone().map(|item| (item, now));
            if let (true, Some(Item::Constraint(id))) = (double, &self.hovered)
                && self.base.constraint(*id).is_some_and(|c| c.value().is_some())
            {
                self.editing = Some((*id, String::new()));
                return Clicked::Nothing;
            }
            match (self.hovered.clone(), toggle) {
                (Some(id), true) => match self.selected.iter().position(|s| *s == id) {
                    Some(i) => drop(self.selected.remove(i)),
                    None => self.selected.push(id),
                },
                (Some(id), false) => self.selected = vec![id],
                (None, true) => {}
                (None, false) => self.selected.clear(),
            }
            return Clicked::Nothing;
        };
        let Some(anchor) = self.cursor_anchor else { return Clicked::Nothing };
        self.placed.push(anchor);
        if self.placed.len() < tool.clicks() {
            self.update_shown();
            return Clicked::Nothing;
        }
        let drawn = draw(&self.base, tool, &self.placed);
        self.placed.clear();
        let Some(sketch) = drawn else { return Clicked::Nothing };
        // A line goes on from where it ended.
        if tool == SketchTool::Line
            && let Some(end) = last_point(&sketch)
        {
            self.placed.push(Anchor::Point(end));
        }
        Clicked::Done(sketch)
    }

    /// A press without a tool on the hovered point or dimension label,
    /// which drags it once the pointer moves; false when neither is hovered.
    pub fn start_drag(&mut self) -> bool {
        let Some(from) = self.pointer.filter(|_| self.tool.is_none()) else { return false };
        let what = match self.hovered {
            Some(Item::Entity(id)) if self.base.point(id).is_some() && !self.base.is_fixed(id) => Dragged::Point(id),
            Some(Item::Constraint(constraint)) => match self.hovered_label {
                Some(place) => Dragged::Label { constraint, grab: [place[0] - from[0], place[1] - from[1]] },
                None => return false,
            },
            _ => return false,
        };
        self.drag = Some(Drag { what, start: self.base.clone(), from, moved: false });
        true
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Whether the drag moves a point, which the features on the sketch follow.
    pub fn drags_point(&self) -> bool {
        matches!(self.drag, Some(Drag { what: Dragged::Point(_), .. }))
    }

    /// Whether the pointer has moved since the press: a press it never left
    /// is a click.
    pub fn drag_moved(&self) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.moved)
    }

    /// The sketch with the dragged point or label moved toward `at`; `None`
    /// while the pointer stays within half the snap reach of the press.
    pub fn drag_to(&mut self, at: [f64; 2]) -> Option<Sketch> {
        let drag = self.drag.as_mut()?;
        if !drag.moved && (at[0] - drag.from[0]).hypot(at[1] - drag.from[1]) < self.reach * 0.5 {
            return None;
        }
        drag.moved = true;
        let mut sketch = drag.start.clone();
        let moved = match drag.what {
            Dragged::Point(point) => sketch.drag(point, at),
            Dragged::Label { constraint, grab } => sketch.place_label(constraint, [at[0] + grab[0], at[1] + grab[1]]),
        };
        if !moved {
            return None;
        }
        self.shown = Some(sketch.clone());
        Some(sketch)
    }

    /// What of the model lies on the sketch's plane, as references for
    /// points to snap to.
    pub fn set_model(&mut self, model: Vec<(ModelRef, Reference)>) {
        if model != self.model {
            self.model = model;
            if self.drag.is_none() {
                self.rebuild_base();
            }
        }
    }

    /// Ends a drag; the document then holds the result, or the sketch as it was.
    pub fn end_drag(&mut self, doc: &Document) {
        self.drag = None;
        self.refresh(doc);
    }

    /// Esc: ends the running curve, then the tool, then the selection.
    /// False when there was nothing to end, and the mode itself ends.
    pub fn back(&mut self) -> bool {
        if self.editing.is_some() {
            self.editing = None;
        } else if !self.placed.is_empty() {
            self.placed.clear();
        } else if self.tool.is_some() {
            self.tool = None;
        } else if !self.selected.is_empty() {
            self.selected.clear();
        } else {
            return false;
        }
        self.update_shown();
        true
    }

    /// The sketch without the selected entities and constraints.
    pub fn removing_selected(&mut self) -> Option<Sketch> {
        if self.selected.is_empty() {
            return None;
        }
        let mut sketch = self.base.clone();
        let constraints: Vec<ConstraintId> = (self.selected.iter())
            .filter_map(|item| match *item {
                Item::Constraint(id) => Some(id),
                _ => None,
            })
            .collect();
        sketch.unconstrain(&constraints);
        sketch.remove(&self.selected_entities());
        self.selected.clear();
        Some(sketch)
    }

    fn selected_entities(&self) -> Vec<EntityId> {
        (self.selected.iter())
            .filter_map(|item| match *item {
                Item::Entity(id) => Some(id),
                _ => None,
            })
            .collect()
    }

    /// The constraints the selected entities can take.
    pub fn offered(&self) -> Vec<Constraint> {
        self.base.offered(&self.selected_entities())
    }

    /// The sketch with `constraint` added.
    pub fn constrained(&mut self, constraint: Constraint) -> Result<Sketch, Refused> {
        let mut sketch = self.base.clone();
        sketch.constrain(constraint)?;
        self.selected.clear();
        Ok(sketch)
    }

    /// `D`: the sketch with the dimension that measures the selection, whose
    /// value is then typed; `None` when the selection takes none.
    pub fn dimensioned(&mut self) -> Option<Result<Sketch, Refused>> {
        let dimension = self.base.dimension(&self.selected_entities())?;
        let mut sketch = self.base.clone();
        Some(sketch.constrain(dimension).map(|id| {
            self.selected.clear();
            self.editing = Some((id, String::new()));
            sketch
        }))
    }

    /// The dimension being typed, its constraint and the text so far.
    pub fn editing(&self) -> Option<(&Constraint, &str)> {
        let (id, text) = self.editing.as_ref()?;
        Some((self.base.constraint(*id)?, text))
    }

    pub fn type_text(&mut self, text: &str) {
        if let Some((_, typed)) = &mut self.editing {
            typed.push_str(text);
        }
    }

    pub fn backspace(&mut self) {
        if let Some((_, typed)) = &mut self.editing {
            typed.pop();
        }
    }

    /// Ends typing: the sketch with the dimension at `value`, `None` for no
    /// change.
    pub fn finish_editing(&mut self, value: Option<f64>) -> Option<Result<Sketch, Refused>> {
        let (id, _) = self.editing.take()?;
        let mut sketch = self.base.clone();
        Some(sketch.set_value(id, value?).map(|()| sketch))
    }

    /// The command that makes the document hold `sketch`, without the
    /// references nothing uses: its feature changed, or the feature added
    /// at the rollback marker.
    pub fn command(&mut self, doc: &mut Document, mut sketch: Sketch) -> Command {
        sketch.prune_references();
        let references = (self.references.iter()).filter(|(id, _)| sketch.is_reference(**id)).map(|(&id, &m)| (id, m)).collect();
        let kind = FeatureKind::Sketch(SketchFeature { plane: self.plane.clone(), sketch, references });
        match self.feature {
            Some(id) => Command::SetFeatures(vec![Feature { id, kind }]),
            None => {
                let feature = doc.new_feature(kind);
                self.feature = Some(feature.id);
                doc.adding(vec![feature])
            }
        }
    }

    /// What the renderer draws of the sketch.
    pub fn edited(&self) -> EditedSketch<'_> {
        EditedSketch {
            sketch: self.shown(),
            frame: self.frame,
            feature: self.feature,
            moving: &self.moving,
            hovered: self.hovered.as_ref(),
            selected: &self.selected,
            regions: &self.regions,
            cursor: self.cursor.filter(|_| self.drawing().is_some()),
            editing: self.editing.as_ref().map(|(id, text)| (*id, text.as_str())),
            conflicts: &self.conflicts,
            guides: if self.drawing().is_some() { &self.guides } else { &[] },
        }
    }

    /// What the status line says while sketching.
    pub fn write_status(&self, t: &mut String, separator: &str) -> std::fmt::Result {
        write!(t, "Sketch{separator}")?;
        if let Some((constraint, _)) = self.editing() {
            return write!(t, "{}{separator}Type the value{separator}Enter set{separator}Esc keep", constraint.name());
        }
        match self.tool {
            Some(Tool::Constrain(kind)) => {
                write!(t, "{}{separator}Click {}", kind.name(), kind.takes())?;
                if !self.selected.is_empty() {
                    write!(t, "{separator}{} picked", self.selected.len())?;
                }
                write!(t, "{separator}Esc ends the tool")
            }
            Some(Tool::Draw(tool)) => {
                let step = match (tool, self.placed.len()) {
                    (SketchTool::Line, 0) => "Click the start",
                    (SketchTool::Line, _) => "Click the next point",
                    (SketchTool::Circle, 0) | (SketchTool::Arc, 0) => "Click the centre",
                    (SketchTool::Circle, _) => "Click the radius",
                    (SketchTool::Arc, 1) => "Click the start",
                    (SketchTool::Arc, _) => "Click the end",
                    (SketchTool::Rectangle, 0) => "Click a corner",
                    (SketchTool::Rectangle, _) => "Click the opposite corner",
                };
                let back = match self.placed.is_empty() {
                    true => "Esc ends the tool",
                    false => "Esc ends the curve",
                };
                write!(t, "{}{separator}{step}{separator}{back}", tool.name())
            }
            None if self.drag_moved() => match self.drags_point() {
                true => write!(t, "Drag the point{separator}Esc cancel"),
                false => write!(t, "Drag the label{separator}Esc cancel"),
            },
            None => {
                if !self.selected.is_empty() {
                    write!(t, "{} selected{separator}X delete{separator}", self.selected.len())?;
                }
                write!(
                    t,
                    "L line{separator}C circle{separator}A arc{separator}R rectangle{separator}D dimension{separator}Shift+C constrain{separator}Click select{separator}Drag a point or label{separator}Double-click a dimension to type it{separator}Tab or Esc leave"
                )
            }
        }
    }
}

/// `base` with `tool`'s curve through `anchors`, or `None` where they make none.
fn draw(base: &Sketch, tool: SketchTool, anchors: &[Anchor]) -> Option<Sketch> {
    let mut sketch = base.clone();
    let at = |i: usize| sketch.anchor_at(anchors[i]);
    match tool {
        SketchTool::Line => {
            sketch.draw_line(anchors[0], anchors[1])?;
        }
        SketchTool::Circle => {
            let (c, p) = (at(0)?, at(1)?);
            sketch.draw_circle(anchors[0], (p[0] - c[0]).hypot(p[1] - c[1]))?;
        }
        SketchTool::Arc if anchors.len() == 2 => {
            // Before the end is placed: the circle it lies on.
            let (c, p) = (at(0)?, at(1)?);
            sketch.draw_circle(anchors[0], (p[0] - c[0]).hypot(p[1] - c[1]))?;
        }
        SketchTool::Arc => {
            sketch.draw_arc(anchors[0], anchors[1], anchors[2])?;
        }
        SketchTool::Rectangle => {
            sketch.draw_rectangle(anchors[0], anchors[1])?;
        }
    }
    Some(sketch)
}

/// What an edge's polyline is, roughly: a line where its points lie in
/// one within `near`, else the circle through its first, middle and last
/// points (a third of the way round for a closed one).
fn edge_shape(points: &[[f64; 2]], near: f64) -> Option<Reference> {
    let (a, b) = (points[0], points[points.len() - 1]);
    let chord = (b[0] - a[0]).hypot(b[1] - a[1]);
    let off_chord = |p: &[f64; 2]| ((p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])).abs() / chord;
    if chord > 0.0 && points.iter().all(|p| off_chord(p) <= near) {
        return Some(Reference::Line(a, b));
    }
    let n = points.len();
    let [p, q, r] = match chord > 0.0 {
        true => [a, points[n / 2], b],
        false => [points[0], points[n / 3], points[2 * n / 3]],
    };
    // The circle through three points.
    let d = 2.0 * (p[0] * (q[1] - r[1]) + q[0] * (r[1] - p[1]) + r[0] * (p[1] - q[1]));
    if d == 0.0 {
        return None;
    }
    let s = |v: [f64; 2]| v[0] * v[0] + v[1] * v[1];
    let center = [
        (s(p) * (q[1] - r[1]) + s(q) * (r[1] - p[1]) + s(r) * (p[1] - q[1])) / d,
        (s(p) * (r[0] - q[0]) + s(q) * (p[0] - r[0]) + s(r) * (q[0] - p[0])) / d,
    ];
    Some(Reference::Circle { center, radius: (p[0] - center[0]).hypot(p[1] - center[1]) })
}

/// The end point of the newest line.
fn last_point(sketch: &Sketch) -> Option<EntityId> {
    sketch.entities().filter_map(|(_, e)| match e {
        Entity::Line { end, .. } => Some(*end),
        _ => None,
    }).last()
}

/// How near the cursor a point or curve snaps, in logical pixels.
const SNAP_REACH: f64 = 8.0;

impl App {
    /// Tab: enters a sketch on the selected flat face (its existing sketch,
    /// else a new one), or on the selected origin plane, else the one facing
    /// the view most (its newest sketch, else a new one); leaves the sketch
    /// being edited.
    pub(super) fn toggle_sketch(&mut self) {
        if self.sketching.is_some() {
            return self.leave_sketch();
        }
        let on = (self.selection.items().iter().rev()).find(|item| matches!(item, Selected::Element(_, Element::Face(_)) | Selected::Plane(_)));
        let (feature, plane, frame) = match on.cloned() {
            Some(Selected::Element(body, Element::Face(face))) => {
                let (Some(face), Some(frame)) = (self.doc.face_ref(body, face), self.doc.face_frame(body, face)) else {
                    self.notice = Some("A sketch goes on a flat face".into());
                    return;
                };
                let existing = self.doc.features().iter().find(|f| match &f.kind {
                    FeatureKind::Sketch(SketchFeature { plane: SketchPlane::OnFace { face: on, .. }, .. }) => *on == face,
                    _ => false,
                });
                let feature = existing.map(|f| f.id);
                let frame = feature.and_then(|id| self.doc.frame(id)).unwrap_or(frame);
                (feature, SketchPlane::OnFace { face, fallback: frame }, frame)
            }
            on => {
                // The selected origin plane, else the one facing the view
                // most, and its newest sketch.
                let forward = self.camera.forward();
                let facing = |plane: &OriginPlane| plane.frame().rotation.rotate(Vec3::Z).dot(forward).abs();
                let plane = match on {
                    Some(Selected::Plane(plane)) => plane,
                    _ => (OriginPlane::ALL.into_iter()).max_by(|a, b| facing(a).total_cmp(&facing(b))).expect("three planes"),
                };
                let frame = plane.frame();
                let existing = (self.doc.features().iter().take(self.doc.rollback()).rev()).find(|f| {
                    matches!(&f.kind, FeatureKind::Sketch(SketchFeature { plane: SketchPlane::Placed(on), .. }) if *on == frame)
                });
                (existing.map(|f| f.id), SketchPlane::Placed(frame), frame)
            }
        };
        self.sketching = Some(SketchMode::new(&self.doc, feature, plane, frame));
        self.refresh_sketch_snaps();
        self.selection.clear();
        self.picking = false;
        self.pending_click = None;
        self.set_hover(None, None);
        // Straight at the plane, around the point of it nearest the view centre.
        let normal = frame.rotation.rotate(Vec3::Z);
        let mut to = self.view_animation.map_or(self.camera, |(_, to, _)| to);
        to.face(normal, frame.rotation.rotate(Vec3::X));
        to.target = to.target - normal * (to.target - frame.translation).dot(normal);
        self.set_view(to);
        self.redraw.mark(RedrawFlags::SELECTION | RedrawFlags::OVERLAY);
        self.refresh_hover();
    }

    /// Gives the sketch being edited what of the model lies on its plane,
    /// as references: each edge on it as the section of the face beside it
    /// that is not the plane, each corner where two such faces meet. Faces
    /// of features after the sketch are left out, since it cannot refer to them.
    pub(super) fn refresh_sketch_snaps(&mut self) {
        let Some(mode) = &self.sketching else { return };
        let frame = mode.frame;
        let Some(to_plane) = frame.matrix().inverse() else { return };
        let normal = frame.rotation.rotate(Vec3::Z);
        let features = self.doc.features();
        let end = mode.feature.and_then(|id| features.iter().position(|f| f.id == id)).unwrap_or(self.doc.rollback());
        let before = |face: &FaceRef| features[..end].iter().any(|f| f.id == face.feature);
        // On the plane within a hundredth of the meshing tolerance.
        let near = self.doc.tolerance() * 0.01;
        let mut model: Vec<(ModelRef, Reference)> = Vec::new();
        for body in self.doc.tops() {
            let (mesh, placement) = match &body.recipe {
                Recipe::Solid(solid) => (solid.source.mesh(self.doc.tolerance()), solid.transform),
                Recipe::Boolean { .. } => match self.derived.shown(body.id) {
                    Some(shown) => (shown.mesh.clone(), Transform::IDENTITY),
                    None => continue,
                },
            };
            let matrix = placement.matrix();
            let on_plane = |point: u32| {
                let local = to_plane.transform_point(matrix.transform_point(mesh.points[point as usize]));
                (local.z.abs() <= near).then_some([local.x, local.y])
            };
            let flat = |face: u32| match mesh.faces[face as usize].surface.placed(&placement) {
                Surface::Plane { origin, normal: n } => n.cross(normal).length() < 1e-9 && (origin - frame.translation).dot(normal).abs() <= near,
                _ => false,
            };
            // The faces of the edges on the plane at each of their ends.
            let mut ends: Vec<(u32, [f64; 2], FaceRef)> = Vec::new();
            for edge in &mesh.edges {
                let Some(line) = edge.points.iter().map(|&p| on_plane(p)).collect::<Option<Vec<_>>>() else { continue };
                let Some(&face) = edge.faces.iter().find(|&&f| !flat(f)) else { continue };
                let Some(face) = self.doc.face_ref(body.id, face).filter(before) else { continue };
                if !edge.closed {
                    ends.extend([(edge.points[0], line[0], face), (*edge.points.last().unwrap(), line[line.len() - 1], face)]);
                }
                let Some(along) = edge_shape(&line, near) else { continue };
                let section = ModelRef::Section(face);
                if let Some(placed) = self.doc.place_reference(&section, frame, along) {
                    model.push((section, placed));
                }
            }
            ends.sort_by_key(|&(point, ..)| point);
            for run in ends.chunk_by(|a, b| a.0 == b.0) {
                let (_, at, a) = run[0];
                let Some(&(.., b)) = run.iter().find(|(.., f)| *f != a) else { continue };
                let corner = ModelRef::Corner(a, b);
                if let Some(placed) = self.doc.place_reference(&corner, frame, Reference::Point(at)) {
                    model.push((corner, placed));
                }
            }
        }
        if let Some(mode) = &mut self.sketching {
            mode.set_model(model);
        }
    }

    /// Leaves sketch mode; the regions selected in it stay selected, for
    /// the tools that take them.
    pub(super) fn leave_sketch(&mut self) {
        self.cancel_sketch_drag();
        let Some(mode) = self.sketching.take() else { return };
        if let Some(feature) = mode.feature
            && self.selection.mode().picks_sheets()
        {
            let regions = (mode.selected.into_iter()).filter_map(|item| match item {
                Item::Region(name) => Some(Selected::Region(feature, name)),
                _ => None,
            });
            if self.selection.replace(regions) {
                self.redraw.mark(RedrawFlags::SELECTION);
            }
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
        self.refresh_hover();
    }

    /// The cursor in the sketch's plane and how near it snaps, both in
    /// millimetres; `None` off the viewport or along the plane.
    fn sketch_cursor(&self, cursor: Option<PhysicalPosition<f64>>) -> Option<([f64; 2], f64)> {
        let mode = self.sketching.as_ref()?;
        let viewport = self.renderer.as_ref().and_then(Renderer::viewport)?;
        let (near, along) = self.camera.ray(viewport, [cursor?.x, cursor?.y])?;
        let normal = mode.frame.rotation.rotate(Vec3::Z);
        let world = ray_plane(near, along, mode.frame.translation, normal)?;
        let local = mode.frame.matrix().inverse()?.transform_point(world);
        let pixel = self.camera.world_per_pixel(viewport.extent.height, world);
        Some(([local.x, local.y], pixel * SNAP_REACH * self.ui.scale_factor as f64))
    }

    /// The pointer over the viewport while sketching: snapping, the tool's
    /// curve to the cursor, or the dragged point.
    pub(super) fn sketch_hover(&mut self, cursor: Option<PhysicalPosition<f64>>) {
        let at = self.sketch_cursor(cursor);
        let Some(mode) = &mut self.sketching else { return };
        if mode.dragging() {
            let Some(sketch) = at.and_then(|(at, _)| mode.drag_to(at)) else { return };
            if !mode.drags_point() {
                self.redraw.mark(RedrawFlags::OVERLAY);
                return;
            }
            let command = mode.command(&mut self.doc, sketch);
            let before = self.doc.mark();
            self.doc.preview(command);
            self.document_previewed(before);
            return;
        }
        let mark = self.sketch_mark(cursor);
        let Some(mode) = &mut self.sketching else { return };
        if mode.hover(at.map(|(at, _)| at), at.map_or(0.0, |(_, reach)| reach), mark) {
            self.redraw.mark(RedrawFlags::OVERLAY);
        }
    }

    /// A left press on the viewport while sketching: the tool places a
    /// point, else a point or a dimension's label starts a drag, or the
    /// hovered item is selected.
    pub(super) fn sketch_press(&mut self, toggle: bool) {
        let Some(mode) = &mut self.sketching else { return };
        if !toggle && mode.start_drag() {
            return;
        }
        let clicked = mode.click(toggle, Instant::now());
        self.redraw.mark(RedrawFlags::OVERLAY);
        match clicked {
            Clicked::Nothing => {}
            Clicked::Done(sketch) => self.commit_sketch(sketch),
            Clicked::Refused(refused) => self.notice = Some(refusal(mode.shown(), "constraint", &refused)),
            Clicked::Wrong(kind) => self.notice = Some(format!("{} takes {}", kind.name(), kind.takes())),
        }
    }

    /// The release that ends a drag commits where the point or label went;
    /// after a press that never moved, it is a click.
    pub(super) fn sketch_release(&mut self) {
        let at = self.sketch_cursor(Some(self.cursor));
        let Some(mode) = &mut self.sketching else { return };
        if !mode.dragging() {
            return;
        }
        if !mode.drag_moved() {
            mode.end_drag(&self.doc);
            mode.click(false, Instant::now());
            self.redraw.mark(RedrawFlags::OVERLAY);
            return;
        }
        let previewed = !mode.drags_point() || self.doc.previewing();
        let moved = at.and_then(|(at, _)| mode.drag_to(at)).filter(|_| previewed);
        match moved {
            Some(sketch) => {
                let command = mode.command(&mut self.doc, sketch);
                self.commit(command);
            }
            None => self.cancel_sketch_drag(),
        }
        if let Some(mode) = &mut self.sketching {
            mode.end_drag(&self.doc);
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// Puts a dragged point or label back where it was.
    pub(super) fn cancel_sketch_drag(&mut self) {
        let Some(mode) = &self.sketching else { return };
        if !mode.dragging() {
            return;
        }
        let before = self.doc.mark();
        if mode.drags_point() && self.doc.cancel() {
            self.document_previewed(before);
        }
        if let Some(mode) = &mut self.sketching {
            mode.end_drag(&self.doc);
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// A drawing tool's button or key: starts it, or ends it when it runs.
    /// `None` is the select button, which ends any tool.
    pub(super) fn sketch_tool(&mut self, tool: Option<SketchTool>) {
        let Some(mode) = &mut self.sketching else { return };
        let tool = tool.map(Tool::Draw).filter(|&tool| mode.tool != Some(tool));
        if tool.is_some() || mode.tool.is_some() {
            mode.selected.clear();
        }
        mode.set_tool(tool);
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// A constraint's button: applies it to a selection that makes it, else
    /// runs its tool.
    pub(super) fn sketch_constraint_tool(&mut self, kind: ConstraintKind) {
        let Some(mode) = &mut self.sketching else { return };
        match mode.start_constraint(kind) {
            Some(Ok(sketch)) => self.commit_sketch(sketch),
            Some(Err(refused)) => self.notice = Some(refusal(mode.shown(), "constraint", &refused)),
            None => {}
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// Esc while sketching, which leaves once nothing else is left to end.
    pub(super) fn sketch_back(&mut self) {
        if self.sketching.as_ref().is_some_and(SketchMode::dragging) {
            return self.cancel_sketch_drag();
        }
        match self.sketching.as_mut().map(SketchMode::back) {
            Some(true) => self.redraw.mark(RedrawFlags::OVERLAY),
            Some(false) => self.leave_sketch(),
            None => {}
        }
    }

    /// The constraint whose mark lies under `cursor`, with where its label
    /// stands if it is a dimension.
    fn sketch_mark(&self, cursor: Option<PhysicalPosition<f64>>) -> Option<(ConstraintId, Option<[f64; 2]>)> {
        let (mode, cursor) = (self.sketching.as_ref()?, cursor?);
        let viewport = self.renderer.as_ref().and_then(Renderer::viewport)?;
        let scale = self.ui.scale_factor;
        let marks = sketch_marks(mode.shown(), mode.frame, &self.camera, viewport, scale);
        let pixel = iron_oxide::primitives::Vec2::new(cursor.x as f32, cursor.y as f32);
        marks.iter().find(|mark| mark.contains(pixel, scale)).map(|mark| (mark.constraint, mark.place()))
    }

    /// `D`: dimensions the selection as it measures, and starts typing the value.
    pub(super) fn sketch_dimension(&mut self) {
        let Some(mode) = &mut self.sketching else { return };
        match mode.dimensioned() {
            Some(Ok(sketch)) => self.commit_sketch(sketch),
            Some(Err(refused)) => self.notice = Some(refusal(mode.shown(), "dimension", &refused)),
            None => self.notice = Some("D dimensions a line, two points, a point and a line, two lines or a curve".into()),
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// `Shift+C`: the constraints the selection can take, in a pie at the cursor.
    pub(super) fn sketch_constrain_menu(&mut self) {
        let Some(mode) = &self.sketching else { return };
        let offered = mode.offered();
        if offered.is_empty() {
            self.notice = Some("No constraint fits the selection".into());
            return;
        }
        let entries = ui::constrain_menu(offered.iter().map(Constraint::name));
        self.sketch_offered = offered;
        self.open_pie(entries);
    }

    /// The `i`-th constraint the menu offered.
    pub(super) fn sketch_constrain(&mut self, i: usize) {
        let Some(constraint) = self.sketch_offered.get(i).cloned() else { return };
        let Some(mode) = &mut self.sketching else { return };
        match mode.constrained(constraint) {
            Ok(sketch) => self.commit_sketch(sketch),
            Err(refused) => self.notice = Some(refusal(mode.shown(), "constraint", &refused)),
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// A key while a dimension's value is typed: text, Backspace, Enter
    /// sets it (`5`, `12/2 + 3mm`, `30°`), Esc keeps the value. False for a
    /// key it does not take.
    pub(super) fn type_into_sketch(&mut self, key: &KeyEvent) -> bool {
        let Some(mode) = &mut self.sketching else { return false };
        let Some((constraint, typed)) = mode.editing().map(|(c, t)| (c.clone(), t.to_owned())) else { return false };
        if key.state != ElementState::Pressed {
            return !matches!(key.logical_key, Key::Named(NamedKey::Tab));
        }
        match &key.logical_key {
            Key::Named(NamedKey::Enter) => {
                let angle = matches!(constraint, Constraint::Angle { .. });
                let units = if angle { ui::angle_units() } else { ui::length_units(&self.display) };
                let value = match (typed.is_empty(), parse_number(&typed, &units)) {
                    (true, _) => None,
                    (false, Some(shown)) if angle => Some(shown.to_radians()),
                    (false, Some(shown)) => Some(self.display.unit.to_mm(shown)),
                    (false, None) => {
                        self.notice = Some(format!("{typed} is not a number"));
                        return true;
                    }
                };
                match mode.finish_editing(value) {
                    Some(Ok(sketch)) => self.commit_sketch(sketch),
                    Some(Err(refused)) => self.notice = Some(refusal(mode.shown(), "value", &refused)),
                    None => {}
                }
            }
            Key::Named(NamedKey::Backspace) => mode.backspace(),
            Key::Named(NamedKey::Escape) => {
                mode.back();
            }
            _ => match &key.text {
                Some(text) if !text.chars().any(char::is_control) => mode.type_text(text),
                _ => return false,
            },
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
        true
    }

    pub(super) fn sketch_delete(&mut self) {
        let Some(mode) = &mut self.sketching else { return };
        if let Some(sketch) = mode.removing_selected() {
            self.commit_sketch(sketch);
        }
    }

    fn commit_sketch(&mut self, sketch: Sketch) {
        let Some(mode) = &mut self.sketching else { return };
        let command = mode.command(&mut self.doc, sketch);
        self.commit(command);
    }
}

/// Why the sketch did not take a constraint, naming the constraints it
/// follows from or contradicts.
fn refusal(sketch: &Sketch, what: &str, refused: &Refused) -> String {
    let names = |ids: &[ConstraintId]| {
        let names: Vec<&str> = ids.iter().filter_map(|&id| sketch.constraint(id)).map(Constraint::name).collect();
        names.join(", ")
    };
    match refused {
        Refused::Invalid => format!("The {what} does not fit the selection"),
        Refused::Redundant(by) => format!("The {what} already follows from {}", names(by)),
        Refused::Conflicting(with) => format!("The {what} contradicts {}", names(with)),
        Refused::Unsolved => format!("No solution with that {what}"),
    }
}
