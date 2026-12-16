//! What the sweep tools (extrude, revolve) share: the values every sweep
//! feature has, its op on a body, and the regions a key takes from the
//! selection.

use super::{App, modal::Modal};
use crate::{
    doc::{BodyId, Combine, Command, Document, Feature, FeatureId, FeatureKind, Op, Selected, SketchFeature, SketchPlane},
    kernel::region::RegionName,
    sketch::Item,
};

/// What the swept solid does with the body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SweepOp {
    New,
    Join,
    Cut,
    Intersect,
}

impl SweepOp {
    /// The op of the adjust panel's choice `index`.
    pub fn chosen(index: f64) -> Self {
        Self::ALL[(index as usize).min(Self::ALL.len() - 1)]
    }

    /// In the order the adjust panel offers them (`ui::Field::Op`).
    pub const ALL: [SweepOp; 4] = [Self::New, Self::Join, Self::Cut, Self::Intersect];

    pub fn name(self) -> &'static str {
        match self {
            Self::New => "New body",
            Self::Join => "Join",
            Self::Cut => "Cut",
            Self::Intersect => "Intersect",
        }
    }

    fn of(combine: Combine) -> Self {
        match combine {
            Combine::New => Self::New,
            Combine::With(Op::Union, _) => Self::Join,
            Combine::With(Op::Difference, _) => Self::Cut,
            Combine::With(Op::Intersection, _) => Self::Intersect,
        }
    }

    fn op(self) -> Option<Op> {
        match self {
            Self::New => None,
            Self::Join => Some(Op::Union),
            Self::Cut => Some(Op::Difference),
            Self::Intersect => Some(Op::Intersection),
        }
    }

    /// Why `self` cannot be taken without a body.
    pub fn refusal(self) -> String {
        format!("{} needs a body: sketch on its face", self.name())
    }
}

/// The values every sweep feature has.
#[derive(Clone, Debug)]
pub struct Sweep {
    id: FeatureId,
    pub sketch: FeatureId,
    pub regions: Vec<RegionName>,
    /// Where the feature goes in the list; `None` when it is there, and
    /// the step edits it.
    at: Option<usize>,
    /// The body join, cut and intersect take, if any.
    target: Option<BodyId>,
    pub op: SweepOp,
    /// The sketch lies on a face of `target`.
    pub on_face: bool,
}

impl Sweep {
    /// A sweep of `regions` of `sketch` with a fresh feature id of `doc`, at
    /// the rollback marker. It joins the body whose face the sketch lies on,
    /// else makes a new body; join, cut and intersect take that body, else
    /// the only body there is.
    pub fn new(doc: &mut Document, sketch: FeatureId, regions: Vec<RegionName>) -> Option<Self> {
        let (face, only) = bodies_for(doc, sketch)?;
        Some(Self {
            id: doc.new_feature_id(),
            sketch,
            regions,
            at: Some(doc.rollback()),
            target: face.or(only),
            op: if face.is_some() { SweepOp::Join } else { SweepOp::New },
            on_face: face.is_some(),
        })
    }

    /// The values of sweep feature `id` of `doc`, which is there: its step
    /// edits it. Join, cut and intersect take its body, else the one `new`
    /// would take.
    pub fn editing(doc: &Document, id: FeatureId, sketch: FeatureId, regions: Vec<RegionName>, combine: Combine) -> Option<Self> {
        let (face, only) = bodies_for(doc, sketch)?;
        let target = match combine {
            Combine::With(_, target) => Some(target),
            Combine::New => face.or(only),
        };
        Some(Self { id, sketch, regions, at: None, target, op: SweepOp::of(combine), on_face: face.is_some() })
    }

    /// Takes `op`; join, cut and intersect only with a body to take. Returns
    /// whether it did.
    pub fn set_op(&mut self, op: SweepOp) -> bool {
        let fits = op == SweepOp::New || self.target.is_some();
        if fits {
            self.op = op;
        }
        fits
    }

    /// The op's index in [`SweepOp::ALL`], as the adjust panel's choice
    /// shows it.
    pub fn op_index(&self) -> f64 {
        SweepOp::ALL.iter().position(|&op| op == self.op).unwrap_or(0) as f64
    }

    /// Takes the op of the panel's choice `index`, or says why it cannot.
    pub fn choose_op(&mut self, index: f64) -> Result<(), String> {
        let chosen = SweepOp::chosen(index);
        match self.set_op(chosen) {
            true => Ok(()),
            false => Err(chosen.refusal()),
        }
    }

    /// The feature's id.
    pub fn id(&self) -> FeatureId {
        self.id
    }

    /// Takes `body` for join, cut and intersect; a new body's op becomes
    /// join, since only a combining op takes a body. Refused for the body
    /// the sweep itself makes.
    pub fn take_body(&mut self, body: BodyId) -> Result<(), &'static str> {
        if body == self.id.body() {
            return Err("The sweep cannot take the body it makes");
        }
        self.target = Some(body);
        if self.op == SweepOp::New {
            self.op = SweepOp::Join;
        }
        Ok(())
    }

    pub fn combine(&self) -> Combine {
        match (self.op.op(), self.target) {
            (Some(op), Some(target)) => Combine::With(op, target),
            _ => Combine::New,
        }
    }

    /// The middle of the regions' bounds, in the sketch; `None` when `doc`
    /// has none of them.
    pub fn middle(&self, doc: &Document) -> Option<[f64; 2]> {
        let points = (doc.regions(self.sketch).iter())
            .filter(|region| self.regions.contains(&region.name))
            .flat_map(|region| region.filled.points.iter());
        let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in points {
            low = [low[0].min(p[0]), low[1].min(p[1])];
            high = [high[0].max(p[0]), high[1].max(p[1])];
        }
        (low[0] <= high[0]).then(|| [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0])
    }

    /// The feature of `kind`.
    pub fn feature(&self, kind: FeatureKind) -> Feature {
        Feature { id: self.id, kind }
    }

    /// What previews `kind`: the feature's add the first time, then its
    /// change.
    pub fn preview(&self, doc: &Document, kind: FeatureKind) -> Command {
        match doc.feature(self.id) {
            Some(_) => Command::SetFeatures(vec![self.feature(kind)]),
            None => self.command(kind),
        }
    }

    /// The step, which takes the document from before the first preview
    /// to `kind`: the feature's add, or its change where it was there.
    pub fn command(&self, kind: FeatureKind) -> Command {
        match self.at {
            Some(at) => Command::AddFeatures(vec![(at, self.feature(kind))]),
            None => Command::SetFeatures(vec![self.feature(kind)]),
        }
    }
}

/// For a sweep of `sketch`: the body whose face it lies on, and the only
/// body there is. `None` without the sketch.
fn bodies_for(doc: &Document, sketch: FeatureId) -> Option<(Option<BodyId>, Option<BodyId>)> {
    let face = match &doc.feature(sketch)?.kind {
        FeatureKind::Sketch(SketchFeature { plane: SketchPlane::OnFace { face, .. }, .. }) => doc.face_body(face),
        _ => None,
    };
    let only = match doc.tops().map(|body| body.id).collect::<Vec<_>>()[..] {
        [only] => Some(only),
        _ => None,
    };
    Some((face, only))
}

impl App {
    /// Whether a sweep key finds regions, without gathering them.
    pub(super) fn can_sweep(&self) -> bool {
        let Some(sketch) = self.sweep_sketch() else { return false };
        let selected = match &self.sketching {
            Some(mode) => mode.selected.iter().any(|item| matches!(item, Item::Region(_))),
            None => true,
        };
        selected || self.doc.regions(sketch).len() == 1
    }

    /// The sketch a sweep key takes: the edited one, else the one of the
    /// region selected last.
    fn sweep_sketch(&self) -> Option<FeatureId> {
        match &self.sketching {
            Some(mode) => mode.feature,
            None => (self.selection.items().iter().rev()).find_map(|item| match item {
                Selected::Region(sketch, _) => Some(*sketch),
                _ => None,
            }),
        }
    }

    /// The regions a sweep key takes, with their sketch: the selected ones
    /// (in sketch mode, else those of the sketch of the one selected last),
    /// else the sketch's only region.
    pub(super) fn sweep_regions(&self) -> Option<(FeatureId, Vec<RegionName>)> {
        let sketch = self.sweep_sketch()?;
        let mut regions: Vec<RegionName> = match &self.sketching {
            Some(mode) => (mode.selected.iter())
                .filter_map(|item| match item {
                    Item::Region(name) => Some(name.clone()),
                    _ => None,
                })
                .collect(),
            None => (self.selection.items().iter())
                .filter_map(|item| match item {
                    Selected::Region(of, name) if *of == sketch => Some(name.clone()),
                    _ => None,
                })
                .collect(),
        };
        if regions.is_empty()
            && let [only] = self.doc.regions(sketch)
        {
            regions.push(only.name.clone());
        }
        (!regions.is_empty()).then_some((sketch, regions))
    }

    /// An op key during a sweep tool.
    pub(super) fn sweep_op(&mut self, op: SweepOp) {
        let taken = match &mut self.modal {
            Some(Modal::Extrude { tool, .. }) => tool.set_op(op),
            Some(Modal::Revolve { tool, .. }) => tool.values.sweep.set_op(op),
            _ => return,
        };
        if !taken {
            self.notice = Some(op.refusal());
            return;
        }
        self.update_tool();
    }
}
