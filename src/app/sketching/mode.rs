//! The state of sketch mode: the sketch as the document holds it and as it
//! is shown, the running tool and its placed points, what is hovered and
//! selected, a drag and a typed value. It knows nothing of the window: the
//! App side (`super`) gives it the pointer in the sketch's plane.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    time::{Duration, Instant},
};

use crate::{
    doc::{Command, Document, Feature, FeatureId, FeatureKind, ModelRef, SketchFeature, SketchPlane, SketchRegion},
    math::Transform,
    render::EditedSketch,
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
    /// A dimension whose value is being typed, and the text so far; none
    /// before the first key, while its value shows selected.
    editing: Option<(ConstraintId, Option<String>)>,
    /// A dimension `D` added, shown but not in the document until Enter or
    /// a click.
    placing: Option<Placing>,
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
    /// Where it was last moved to.
    at: Option<[f64; 2]>,
    /// What a dragged point snapped to there, which the release joins it to.
    snap: Option<Anchor>,
    /// A detached end, which follows the pointer without a held button
    /// until a click places it.
    hanging: bool,
}

/// A new dimension that follows the pointer: where its label goes, and
/// for two points or a line what it measures, along the way between them,
/// or across them horizontally where the pointer is above or below them,
/// vertically where it is beside them.
struct Placing {
    /// What it dimensions.
    selected: Vec<EntityId>,
    /// The pointer when it started; the label follows once it left.
    from: Option<[f64; 2]>,
    label: Option<[f64; 2]>,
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
            placing: None,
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
        self.placed.retain(|anchor| match *anchor {
            Anchor::Point(p) | Anchor::Middle(p) | Anchor::On { curve: p, .. } => base.entity(p).is_some(),
            Anchor::Free(_) => true,
        });
        self.base_moving = base.freedom().moving;
        self.conflicts = base.unsatisfied();
        self.base = base;
        self.references = references;
        self.update_shown();
        if let Some((id, _)) = self.editing
            && self.shown().constraint(id).is_none()
        {
            self.editing = None;
        }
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
        if let (Some(placing), Some(at)) = (&mut self.placing, at)
            && placing.from.is_none_or(|from| (at[0] - from[0]).hypot(at[1] - from[1]) >= reach * 0.5)
        {
            placing.from = None;
            placing.label = Some(at);
            self.update_shown();
            return true;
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

    /// Shows the dimension being placed, else draws the running tool's
    /// curve from the placed points to the cursor.
    fn update_shown(&mut self) {
        let placed = self.placed_dimension();
        if let Some((_, id)) = placed
            && let Some((edited, _)) = &mut self.editing
        {
            *edited = id;
        }
        let next = match (placed, self.drawing(), self.cursor_anchor) {
            (Some((sketch, _)), ..) => Some(sketch),
            (None, Some(tool), Some(cursor)) if !self.placed.is_empty() => {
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
                self.editing = Some((*id, None));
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
        self.drag = Some(Drag { what, start: self.base.clone(), from, moved: false, at: None, snap: None, hanging: false });
        true
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Whether a detached end hangs on the cursor.
    pub fn hanging(&self) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.hanging)
    }

    /// The curve `V` would detach and its end: the last selected curve's
    /// end joined to another selected curve, or with one curve selected
    /// to anything; of two such ends the one nearer the pointer.
    fn detach_target(&self) -> Result<(EntityId, EntityId), &'static str> {
        let curves: Vec<EntityId> = (self.selected.iter())
            .filter_map(|item| match *item {
                Item::Entity(id) if self.base.point(id).is_none() && !self.base.is_reference(id) => Some(id),
                _ => None,
            })
            .collect();
        let Some((&curve, others)) = curves.split_last() else {
            return Err("Select a line or arc to detach");
        };
        let ends = self.base.joined_ends(curve, others);
        let distance = |&p: &EntityId| match (self.pointer, self.base.point(p)) {
            (Some(at), Some(p)) => (p[0] - at[0]).hypot(p[1] - at[1]),
            _ => 0.0,
        };
        let end = ends.into_iter().min_by(|a, b| distance(a).total_cmp(&distance(b)));
        end.map(|end| (curve, end)).ok_or(match others.is_empty() {
            true => "The selected curve shares no end",
            false => "The last selected curve shares no end with the others",
        })
    }

    pub fn can_detach(&self) -> bool {
        self.drag.is_none() && self.detach_target().is_ok()
    }

    /// `V`: takes the curve off its end (`detach_target`) and hangs the end
    /// on the cursor; a click places it, Esc puts it back. Refused, saying
    /// why, where the selection shares no end.
    pub fn start_detach(&mut self) -> Result<(), &'static str> {
        if self.drag.is_some() {
            return Ok(());
        }
        let (curve, end) = self.detach_target()?;
        let mut start = self.base.clone();
        let point = start.detach(curve, end).ok_or("The selected curve shares no end")?;
        let from = self.pointer.or(start.point(point)).unwrap_or_default();
        self.set_tool(None);
        self.drag = Some(Drag { what: Dragged::Point(point), start, from, moved: true, at: None, snap: None, hanging: true });
        Ok(())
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

    /// Where the drag was last moved to; a hover there again (after a
    /// frame) has nothing to move.
    pub fn drag_at(&self) -> Option<[f64; 2]> {
        self.drag.as_ref().and_then(|drag| drag.at)
    }

    /// The sketch with the dragged point or label moved toward `at`, a
    /// point snapped as a drawn one is; `None` while the pointer stays
    /// within half the snap reach of the press.
    pub fn drag_to(&mut self, at: [f64; 2]) -> Option<Sketch> {
        let drag = self.drag.as_mut()?;
        if !drag.moved && (at[0] - drag.from[0]).hypot(at[1] - drag.from[1]) < self.reach * 0.5 {
            return None;
        }
        drag.moved = true;
        drag.at = Some(at);
        let mut sketch = drag.start.clone();
        let moved = match drag.what {
            Dragged::Point(point) => {
                let anchor = drag.start.anchor(at, self.reach, &drag.start.attached(point));
                let to = drag.start.anchor_at(anchor).unwrap_or(at);
                drag.snap = Some(anchor).filter(|anchor| !matches!(anchor, Anchor::Free(_)));
                self.cursor = Some((to, drag.snap.is_some()));
                sketch.drag(point, to)
            }
            Dragged::Label { constraint, grab } => sketch.place_label(constraint, [at[0] + grab[0], at[1] + grab[1]]),
        };
        if !moved {
            return None;
        }
        self.shown = Some(sketch.clone());
        Some(sketch)
    }

    /// `moved`, the sketch a point's drag ends with, joined to what the
    /// point snapped to; where the join is refused, `moved` as it is and why.
    pub fn dropped(&self, moved: Sketch) -> (Sketch, Option<Refused>) {
        let Some(Drag { what: Dragged::Point(point), snap: Some(anchor), .. }) = &self.drag else {
            return (moved, None);
        };
        let mut joined = moved.clone();
        match joined.attach(*point, *anchor) {
            Ok(()) => (joined, None),
            Err(refused) => (moved, Some(refused)),
        }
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
            self.placing = None;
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

    /// The sketch with the selected curves made construction, or all back
    /// when all are; `None` when no curve of the sketch's own is selected.
    pub fn toggling_construction(&self) -> Option<Sketch> {
        let mut sketch = self.base.clone();
        sketch.toggle_construction(&self.selected_entities()).then_some(sketch)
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

    /// `D`: places the dimension that measures the selection, which then
    /// follows the pointer while its value is typed; `None` when the
    /// selection takes none, a refusal when it takes none more.
    pub fn dimensioned(&mut self) -> Option<Result<(), Refused>> {
        let selected = self.selected_entities();
        let aligned = self.base.dimension(&selected);
        if aligned.is_none() && self.base.span_ends(&selected).is_none() {
            return None;
        }
        self.placing = Some(Placing { selected, from: self.pointer, label: None });
        self.editing = Some((ConstraintId(0), None));
        if self.placed_dimension().is_none() {
            self.placing = None;
            self.editing = None;
            let refused = aligned.map_or(Refused::Invalid, |d| self.base.clone().constrain(d).err().unwrap_or(Refused::Invalid));
            return Some(Err(refused));
        }
        self.selected.clear();
        self.update_shown();
        Some(Ok(()))
    }

    /// Whether a dimension `D` added is being placed.
    pub fn placing(&self) -> bool {
        self.placing.is_some()
    }

    /// The sketch with the dimension being placed and its id: what the
    /// pointer chooses, else the first the sketch takes of the way between
    /// the points, horizontally and vertically, its label at the pointer.
    fn placed_dimension(&self) -> Option<(Sketch, ConstraintId)> {
        let placing = self.placing.as_ref()?;
        let selected = &placing.selected;
        let across = |vertical| self.base.axis_dimension(selected, vertical);
        let chosen = placing.label.and_then(|at| {
            let (a, b) = self.base.span_ends(selected)?;
            let (p, q) = (self.base.point(a)?, self.base.point(b)?);
            let within = |k: usize| at[k] >= p[k].min(q[k]) && at[k] <= p[k].max(q[k]);
            match (within(0), within(1)) {
                (true, false) => across(false),
                (false, true) => across(true),
                _ => None,
            }
        });
        let fallbacks = [self.base.dimension(selected), across(false), across(true)];
        chosen.into_iter().chain(fallbacks.into_iter().flatten()).find_map(|dimension| {
            let mut sketch = self.base.clone();
            let id = sketch.constrain(dimension).ok()?;
            if let Some(at) = placing.label {
                sketch.place_label(id, at);
            }
            Some((sketch, id))
        })
    }

    /// The dimension being typed, its constraint and the text so far (none
    /// before the first key).
    pub fn editing(&self) -> Option<(&Constraint, Option<&str>)> {
        let (id, text) = self.editing.as_ref()?;
        Some((self.shown().constraint(*id)?, text.as_deref()))
    }

    /// Types `text`; the first key replaces the value shown.
    pub fn type_text(&mut self, text: &str) {
        if let Some((_, typed)) = &mut self.editing {
            typed.get_or_insert_default().push_str(text);
        }
    }

    /// Takes the last character back; the first key clears the value shown.
    pub fn backspace(&mut self) {
        if let Some((_, typed)) = &mut self.editing {
            typed.get_or_insert_default().pop();
        }
    }

    /// Ends typing: the sketch with the dimension at `value`, `None` for no
    /// change.
    /// A dimension being placed goes in at `value`, or as it measures; on
    /// a refusal it stays placed, its text cleared.
    pub fn finish_editing(&mut self, value: Option<f64>) -> Option<Result<Sketch, Refused>> {
        let (id, _) = self.editing.take()?;
        if self.placing.is_none() {
            let mut sketch = self.base.clone();
            return Some(sketch.set_value(id, value?).map(|()| sketch));
        }
        let mut sketch = self.shown().clone();
        let set = value.map_or(Ok(()), |value| sketch.set_value(id, value));
        match set {
            Ok(()) => {
                self.placing = None;
                self.update_shown();
            }
            Err(_) => self.editing = Some((id, None)),
        }
        Some(set.map(|()| sketch))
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
            cursor: self.cursor.filter(|_| self.drawing().is_some() || self.drags_point()),
            editing: self.editing.as_ref().map(|(id, text)| (*id, text.as_deref())),
            conflicts: &self.conflicts,
            guides: if self.drawing().is_some() { &self.guides } else { &[] },
        }
    }

    /// What the status line says while sketching.
    pub fn write_status(&self, t: &mut String, separator: &str) -> std::fmt::Result {
        write!(t, "Sketch{separator}")?;
        if let Some((constraint, _)) = self.editing() {
            return match self.placing {
                Some(_) => write!(
                    t,
                    "{}{separator}Move to place: beside measures upright, above or below level{separator}Type the value{separator}Enter or click set{separator}Esc drop",
                    constraint.name()
                ),
                None => write!(t, "{}{separator}Type the value{separator}Enter set{separator}Esc keep", constraint.name()),
            };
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
            None if self.hanging() => write!(t, "Detach{separator}Click places the end{separator}Esc or right click puts it back"),
            None if self.drag_moved() => match self.drags_point() {
                true => write!(t, "Drag the point{separator}Esc cancel"),
                false => write!(t, "Drag the label{separator}Esc cancel"),
            },
            None => {
                if !self.selected.is_empty() {
                    write!(t, "{} selected{separator}X delete{separator}Q construction{separator}", self.selected.len())?;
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

/// The end point of the newest line.
fn last_point(sketch: &Sketch) -> Option<EntityId> {
    sketch.entities().filter_map(|(_, e)| match e {
        Entity::Line { end, .. } => Some(*end),
        _ => None,
    }).last()
}
