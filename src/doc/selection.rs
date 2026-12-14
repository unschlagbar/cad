//! What is selected: bodies, faces, edges and vertices of bodies, and
//! regions of sketches. Kept
//! beside the document, not in its history: undo and redo change the
//! document only, and what they remove drops out of the selection.

use std::collections::HashSet;

use super::{BodyId, Derived, Document, FeatureId, OriginPlane, Recipe};
use crate::{
    kernel::{Element, region::RegionName},
    math::{Vec3, bounding_sphere},
};

/// What a click selects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickMode {
    /// The element under the cursor, a vertex before an edge before a face.
    #[default]
    Mixed,
    Vertices,
    Edges,
    Faces,
    Bodies,
}

impl PickMode {
    pub const ALL: [PickMode; 5] = [
        Self::Mixed,
        Self::Vertices,
        Self::Edges,
        Self::Faces,
        Self::Bodies,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Mixed => "Mixed",
            Self::Vertices => "Vertices",
            Self::Edges => "Edges",
            Self::Faces => "Faces",
            Self::Bodies => "Bodies",
        }
    }

    /// What a click on `element` of `body` selects; `None` when the mode
    /// ignores that kind of element.
    pub fn target(self, body: BodyId, element: Element) -> Option<Selected> {
        let picked = match (self, element) {
            (Self::Bodies, _) => return Some(Selected::Body(body)),
            (Self::Mixed, element)
            | (Self::Vertices, element @ Element::Vertex(_))
            | (Self::Edges, element @ Element::Edge(_))
            | (Self::Faces, element @ Element::Face(_)) => element,
            _ => return None,
        };
        Some(Selected::Element(body, picked))
    }

    /// Whether the mode picks sketch regions and origin planes, which count
    /// as faces.
    pub fn picks_sheets(self) -> bool {
        matches!(self, Self::Mixed | Self::Faces)
    }

    /// Whether the mode can hold `item`. Mixed holds anything, the element
    /// modes their kind.
    fn holds(self, item: &Selected) -> bool {
        match (self, item) {
            (Self::Mixed, _) | (Self::Bodies, Selected::Body(_)) => true,
            (mode, Selected::Region(..) | Selected::Plane(_)) => mode.picks_sheets(),
            (Self::Bodies, _) | (_, Selected::Body(_)) => false,
            (mode, &Selected::Element(body, element)) => mode.target(body, element).as_ref() == Some(item),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Selected {
    Body(BodyId),
    Element(BodyId, Element),
    /// A closed region of a sketch, by its name.
    Region(FeatureId, RegionName),
    Plane(OriginPlane),
}

impl Selected {
    /// The body it belongs to; none for a sketch's region or a plane.
    pub fn body(&self) -> Option<BodyId> {
        match *self {
            Self::Body(body) | Self::Element(body, _) => Some(body),
            Self::Region(..) | Self::Plane(_) => None,
        }
    }
}

/// The selected items in the order they were selected, each once.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    mode: PickMode,
    items: Vec<Selected>,
    /// The same items, for lookups.
    set: HashSet<Selected>,
}

impl Selection {
    pub fn mode(&self) -> PickMode {
        self.mode
    }

    pub fn items(&self) -> &[Selected] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn contains(&self, item: &Selected) -> bool {
        self.set.contains(item)
    }

    /// Switches the mode. Switching to bodies selects the bodies of what was
    /// selected; otherwise what the new mode cannot hold drops out. Returns
    /// whether the items changed.
    pub fn set_mode(&mut self, mode: PickMode) -> bool {
        self.mode = mode;
        let items: Vec<Selected> = match mode {
            PickMode::Bodies => self
                .items
                .iter()
                .filter_map(|item| Some(Selected::Body(item.body()?)))
                .collect(),
            mode => self
                .items
                .iter()
                .filter(|item| mode.holds(item))
                .cloned()
                .collect(),
        };
        self.replace(items)
    }

    /// Selects `items` instead. Returns whether that changed anything.
    pub fn replace(&mut self, items: impl IntoIterator<Item = Selected>) -> bool {
        let before = std::mem::take(&mut self.items);
        self.set.clear();
        self.extend(items);
        self.items != before
    }

    /// Adds `items`, each once. Returns whether any was new.
    pub fn extend(&mut self, items: impl IntoIterator<Item = Selected>) -> bool {
        let before = self.items.len();
        for item in items {
            if self.set.insert(item.clone()) {
                self.items.push(item);
            }
        }
        self.items.len() != before
    }

    /// Takes `items` out. Returns whether any was selected.
    pub fn remove(&mut self, items: &[Selected]) -> bool {
        let before = self.items.len();
        for item in items {
            self.set.remove(item);
        }
        let set = &self.set;
        self.items.retain(|item| set.contains(item));
        self.items.len() != before
    }

    /// Adds `item` if it is not selected, takes it out if it is.
    pub fn toggle(&mut self, item: Selected) {
        if !self.remove(std::slice::from_ref(&item)) {
            self.extend([item]);
        }
    }

    /// Returns whether anything was selected.
    pub fn clear(&mut self) -> bool {
        self.replace([])
    }

    /// The bodies of the selected items, each once, sorted.
    pub fn bodies(&self) -> Vec<BodyId> {
        let mut bodies: Vec<BodyId> = self.items.iter().filter_map(Selected::body).collect();
        bodies.sort_unstable();
        bodies.dedup();
        bodies
    }

    /// Drops what `doc` no longer shows: items of a body that went or
    /// became an operand, elements it lacks, and regions a sketch no longer
    /// has. Returns whether anything dropped.
    pub fn retain(&mut self, doc: &Document, derived: &Derived) -> bool {
        let before = self.items.len();
        let set = &mut self.set;
        self.items.retain(|item| {
            let keep = match *item {
                Selected::Region(sketch, ref name) => doc.regions(sketch).iter().any(|r| r.name == *name),
                Selected::Plane(_) => true,
                Selected::Body(id) | Selected::Element(id, _) => {
                    doc.top(id) == id
                        && derived.element_counts(doc, id).is_some_and(|[faces, edges, vertices]| match *item {
                            Selected::Element(_, Element::Face(i)) => i < faces,
                            Selected::Element(_, Element::Edge(i)) => i < edges,
                            Selected::Element(_, Element::Vertex(i)) => i < vertices,
                            _ => true,
                        })
                }
            };
            if !keep {
                set.remove(item);
            }
            keep
        });
        self.items.len() != before
    }

    /// A sphere around everything selected, in model space; `None` when
    /// nothing is.
    pub fn bounds(&self, doc: &Document, derived: &Derived) -> Option<(Vec3, f64)> {
        let mut spheres = Vec::new();
        for item in &self.items {
            match *item {
                Selected::Body(id) => spheres.extend(doc.bounding_sphere(id)),
                Selected::Plane(_) => spheres.push(doc.origin_plane_bounds()),
                Selected::Region(sketch, ref name) => {
                    let (Some(frame), Some(region)) = (doc.frame(sketch), doc.regions(sketch).iter().find(|r| r.name == *name))
                    else {
                        continue;
                    };
                    let matrix = frame.matrix();
                    let points = region.filled.points.iter().map(|&[x, y]| matrix.transform_point(Vec3::new(x, y, 0.0)));
                    spheres.extend(points.map(|p| (p, 0.0)));
                }
                Selected::Element(id, element) => {
                    let points = match doc.body(id).map(|body| &body.recipe) {
                        Some(Recipe::Solid(solid)) => {
                            let matrix = solid.transform.matrix();
                            let local = solid.source.mesh(doc.tolerance()).element_points(element);
                            local.into_iter().map(|p| matrix.transform_point(p)).collect()
                        }
                        Some(Recipe::Boolean { .. }) => match derived.shown(id) {
                            Some(shown) => shown.mesh.element_points(element),
                            None => Vec::new(),
                        },
                        None => Vec::new(),
                    };
                    spheres.extend(points.into_iter().map(|p| (p, 0.0)));
                }
            }
        }
        bounding_sphere(spheres.into_iter())
    }
}

/// Everything `mode` can select in `doc`: every shown body in the mixed and
/// body modes, else every element of the mode's kind.
pub fn select_all(doc: &Document, derived: &Derived, mode: PickMode) -> Vec<Selected> {
    let mut items = Vec::new();
    for body in doc.tops() {
        let [faces, edges, vertices] = derived.element_counts(doc, body.id).unwrap_or_default();
        let (count, element): (u32, fn(u32) -> Element) = match mode {
            PickMode::Mixed | PickMode::Bodies => {
                items.push(Selected::Body(body.id));
                continue;
            }
            PickMode::Faces => (faces, Element::Face),
            PickMode::Edges => (edges, Element::Edge),
            PickMode::Vertices => (vertices, Element::Vertex),
        };
        items.extend((0..count).map(|i| Selected::Element(body.id, element(i))));
    }
    items
}
