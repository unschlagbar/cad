//! The document's top bodies on the GPU. Each distinct shape and each
//! boolean's shown mesh has one mesh in a geometry page: shaded triangles,
//! edge quads and vertex dots, each tagged with its face, edge or vertex.
//! Each drawn body has an instance, its model-view transform relative to the
//! eye, computed in f64 and only then made f32, so large coordinates do not
//! jitter. A boolean without a shown mesh yet is drawn as its solids. Bodies
//! of one mesh are drawn with one instanced draw per pipeline; the pick pass
//! draws only the bodies near the cursor, one at a time.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use iron_oxide::graphics::{HostBuffer, VkBase, as_bytes};
use pyronyx::vk::{self, BufferUsageFlags, Format, VertexInputRate};

use super::{
    OrbitCamera,
    pipeline::{self, PipelineDesc, attribute},
    scene_pass,
};
use crate::{
    doc::{BodyId, Derived, Document, Recipe, Selected, Selection, Source},
    kernel::{Element, Mesh},
    math::{Frustum, Mat4, Transform, Vec3},
};

/// Bytes of a geometry page; a larger shape gets a page of its own.
const PAGE_SIZE: u64 = 4 << 20;
/// Logical pixels.
const EDGE_WIDTH: f32 = 1.5;
const POINT_SIZE: f32 = 5.0;
const HIGHLIGHT_EDGE_WIDTH: f32 = 2.5;
const HIGHLIGHT_POINT_SIZE: f32 = 7.0;
/// Pulls a highlighted face over itself, as a fraction of its depth.
const FACE_PULL: f32 = 1e-5;
/// Highlight states, matching `shaders/body.slang`; the colours are there.
const SELECTED: u32 = 1;
const HOVERED: u32 = 2;
/// Where `Body` starts in the shaders (`shaders/body.slang`).
const BODY_LOCATION: u32 = 5;
/// The two triangles of a dot's square.
const CORNERS: [[f32; 2]; 6] = [
    [-1.0, -1.0],
    [1.0, -1.0],
    [1.0, 1.0],
    [-1.0, -1.0],
    [1.0, 1.0],
    [-1.0, 1.0],
];

/// Matches `VSInput` in `shaders/mesh.slang`.
#[repr(C)]
#[derive(Clone, Copy)]
struct MeshVertex {
    position: [f32; 3],
    normal: [f32; 3],
    face: u32,
}

/// Matches `VSInput` in `shaders/edge.slang`.
#[repr(C)]
#[derive(Clone, Copy)]
struct EdgeVertex {
    at: [f32; 3],
    other: [f32; 3],
    side: f32,
    /// 0 at the segment's first point, 1 at its second.
    end: f32,
    edge: u32,
}

/// Matches `VSInput` in `shaders/point.slang`.
#[repr(C)]
#[derive(Clone, Copy)]
struct PointVertex {
    position: [f32; 3],
    corner: [f32; 2],
    vertex: u32,
}

/// Matches `Body` in `shaders/body.slang`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Instance {
    /// The model-view matrix's columns: three axes, then the translation.
    axes: [[f32; 3]; 4],
    /// The inverse transpose of its upper 3x3, for normals.
    normal: [[f32; 3]; 3],
    /// `SELECTED` and `HOVERED` bits of the whole body.
    state: u32,
}

/// Matches `Push` in `shaders/body.slang`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ScenePush {
    pub projection: [[f32; 4]; 4],
    /// Physical pixels.
    pub viewport: [f32; 2],
    pub edge_width: f32,
    pub point_size: f32,
    /// `SELECTED` or `HOVERED` for a highlight's draw, else 0.
    pub highlight: u32,
    pub pull: f32,
    pub depth_unit: f32,
}

impl ScenePush {
    /// For the scene pass, with `viewport` in physical pixels.
    pub fn new(
        camera: &OrbitCamera,
        projection: Mat4,
        viewport: vk::Extent2D,
        scale_factor: f32,
    ) -> Self {
        Self {
            depth_unit: camera.depth_unit() as f32,
            projection: projection.to_f32(),
            viewport: [viewport.width as f32, viewport.height as f32],
            edge_width: EDGE_WIDTH * scale_factor,
            point_size: POINT_SIZE * scale_factor,
            highlight: 0,
            pull: 0.0,
        }
    }

    /// For the pick pass: edges and vertices reach `reach` physical pixels
    /// to each side.
    pub fn pick(camera: &OrbitCamera, projection: Mat4, target: vk::Extent2D, reach: f32) -> Self {
        Self {
            edge_width: 2.0 * reach,
            point_size: 2.0 * reach,
            ..Self::new(camera, projection, target, 1.0)
        }
    }

    /// For drawing a part's highlighted elements over it.
    fn highlight(self, state: u32, part: Part, scale_factor: f32) -> Self {
        Self {
            edge_width: HIGHLIGHT_EDGE_WIDTH * scale_factor,
            point_size: HIGHLIGHT_POINT_SIZE * scale_factor,
            highlight: state,
            pull: if part == Part::Faces { FACE_PULL } else { 0.0 },
            ..self
        }
    }

    fn bytes(&self) -> &[u8] {
        // `ScenePush` is f32 and u32 data without padding.
        unsafe { as_bytes(std::slice::from_ref(self)) }
    }
}

/// What changed since the bodies were last written.
#[derive(Clone, Copy)]
pub struct SceneChanges {
    /// Bodies came or went, or a shape changed.
    pub geometry: bool,
    /// A transform or the camera moved.
    pub placement: bool,
    /// What is selected or hovered.
    pub highlights: bool,
}

/// What the scene shows highlighted.
#[derive(Clone, Copy)]
pub struct Highlights<'a> {
    pub selection: &'a Selection,
    pub hover: Option<&'a Selected>,
}

/// The parts of a mesh, each drawn by its own pipeline in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Faces,
    Edges,
    Vertices,
}

impl Part {
    pub const ALL: [Part; 3] = [Part::Faces, Part::Edges, Part::Vertices];

    fn of(element: Element) -> Self {
        match element {
            Element::Face(_) => Part::Faces,
            Element::Edge(_) => Part::Edges,
            Element::Vertex(_) => Part::Vertices,
        }
    }
}

/// What a mesh on the GPU was made from: a shape's parameters at a
/// tolerance, an import, or a boolean's shown mesh by its generation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum MeshKey {
    /// The shape's key and its tolerance's bits.
    Shape((u8, [u64; 3]), u64),
    Fixed(u64),
    Derived(u64),
}

impl MeshKey {
    fn of(source: &Source, tolerance: f64) -> Self {
        match source {
            Source::Shape(shape) => MeshKey::Shape(shape.key(), tolerance.to_bits()),
            source => MeshKey::Fixed(source.mesh_id().expect("a fixed mesh")),
        }
    }
}

/// Where a mesh lies in its page: byte offsets into the buffer.
#[derive(Clone, Copy)]
struct GpuMesh {
    page: u64,
    buffer: vk::Buffer,
    /// Bytes from `vertices` on.
    size: u64,
    vertices: u64,
    indices: u64,
    edges: u64,
    points: u64,
    index_count: u32,
    edge_vertices: u32,
    point_vertices: u32,
}

struct MeshEntry {
    mesh: GpuMesh,
    /// Per face, its indices; per edge, its edge vertices.
    faces: Vec<Range<u32>>,
    edges: Vec<Range<u32>>,
}

/// Holds meshes in spans of its buffer, freed once none is left. The space
/// a mesh frees is reused first fit: a boolean's mesh changes at every step
/// of a drag.
struct Page {
    id: u64,
    buffer: HostBuffer,
    /// Free spans of bytes, sorted and never touching each other.
    free: Vec<Range<u64>>,
    meshes: u32,
}

/// The bodies of one mesh: instances `first..first + count`.
struct Group {
    key: MeshKey,
    mesh: GpuMesh,
    first: u32,
    count: u32,
}

/// What an instance draws.
#[derive(Clone, Copy)]
struct Drawn {
    key: MeshKey,
    /// A solid, drawn with its transform; else a boolean's mesh, which lies
    /// in the world.
    body: BodyId,
    /// The top body it shows, and the index its first face has there.
    top: BodyId,
    first_face: u32,
}

/// A mesh as it goes to the GPU. Reused from mesh to mesh up to a page's size.
#[derive(Default)]
struct Encoded {
    vertices: Vec<MeshVertex>,
    indices: Vec<u32>,
    edges: Vec<EdgeVertex>,
    points: Vec<PointVertex>,
    faces: Vec<Range<u32>>,
    edge_ranges: Vec<Range<u32>>,
    /// (point, face) to vertex: a point gets one vertex per face around it.
    vertex_of: HashMap<(u32, u32), u32>,
    /// Triangle indices sorted by face.
    by_face: Vec<u32>,
    /// A freeform face's normals so far, per vertex from its first: the
    /// sum of its triangles' around each, weighted by area.
    normal_sums: Vec<Vec3>,
}

/// One pipeline per part of a mesh, for one pass.
struct Pipelines {
    mesh: vk::Pipeline,
    edge: vk::Pipeline,
    point: vk::Pipeline,
}

pub struct Bodies {
    layout: vk::PipelineLayout,
    scene: Pipelines,
    pick: Pipelines,
    pages: Vec<Page>,
    next_page: u64,
    meshes: HashMap<MeshKey, MeshEntry>,
    encoded: Encoded,
    instances: HostBuffer,
    instance_data: Vec<Instance>,
    /// Per instance, grouped by mesh: what it draws, and its bounding sphere
    /// in view space.
    drawn: Vec<Drawn>,
    bounds: Vec<(Vec3, f64)>,
    /// Per top body, its instances: one, or a boolean's solids in face order.
    instances_of: HashMap<BodyId, Vec<u32>>,
    groups: Vec<Group>,
}

impl Bodies {
    pub fn new(base: &VkBase, scene_pass: vk::RenderPass, pick_pass: vk::RenderPass) -> Self {
        let push_range = vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::Vertex | vk::ShaderStageFlags::Fragment,
            offset: 0,
            size: size_of::<ScenePush>() as u32,
        };
        let layout = base
            .device
            .create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo {
                    push_constant_range_count: 1,
                    push_constant_ranges: &push_range,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        let scene = Pipelines::new(base, scene_pass, layout, false);
        let pick = Pipelines::new(base, pick_pass, layout, true);

        Self {
            layout,
            scene,
            pick,
            pages: Vec::new(),
            next_page: 0,
            meshes: HashMap::new(),
            encoded: Encoded::default(),
            instances: HostBuffer::empty(BufferUsageFlags::VertexBuffer),
            instance_data: Vec::new(),
            drawn: Vec::new(),
            bounds: Vec::new(),
            instances_of: HashMap::new(),
            groups: Vec::new(),
        }
    }

    /// Brings the GPU data up to `doc` and the meshes `derived` shows, as
    /// seen from `view`. Runs after the frame fence: the GPU is done with
    /// every buffer.
    pub fn update(
        &mut self,
        base: &VkBase,
        doc: &Document,
        derived: &Derived,
        view: &Mat4,
        changes: SceneChanges,
        highlights: Highlights,
    ) {
        if changes.geometry {
            self.update_geometry(base, doc, derived);
        }
        if changes.geometry || changes.placement || changes.highlights {
            self.write_instances(base, doc, view, highlights);
        }
    }

    /// Bytes of GPU memory the bodies take.
    pub fn memory(&self) -> u64 {
        let pages: u64 = self.pages.iter().map(|page| page.buffer.capacity()).sum();
        pages + self.instances.capacity()
    }

    /// What a pick of `element` on `instance` of the last update hit: the
    /// top body and its element. A solid drawn for its boolean answers only
    /// for its faces, because its edges and vertices are not the boolean's.
    pub fn instance_hit(&self, instance: u32, element: Element) -> Option<(BodyId, Element)> {
        let drawn = self.drawn.get(instance as usize)?;
        match element {
            _ if drawn.body == drawn.top => Some((drawn.top, element)),
            Element::Face(face) => Some((drawn.top, Element::Face(drawn.first_face + face))),
            _ => None,
        }
    }

    fn update_geometry(&mut self, base: &VkBase, doc: &Document, derived: &Derived) {
        self.drawn.clear();
        let tolerance = doc.tolerance();
        for top in doc.tops() {
            match (&top.recipe, derived.shown(top.id)) {
                (Recipe::Solid(solid), _) => self.drawn.push(Drawn {
                    key: MeshKey::of(&solid.source, tolerance),
                    body: top.id,
                    top: top.id,
                    first_face: 0,
                }),
                (Recipe::Boolean { .. }, Some(shown)) => self.drawn.push(Drawn {
                    key: MeshKey::Derived(shown.generation),
                    body: top.id,
                    top: top.id,
                    first_face: 0,
                }),
                (Recipe::Boolean { .. }, None) => {
                    let mut first_face = 0;
                    for id in doc.solids(top.id) {
                        let source = &doc.solid(id).expect("a solid").source;
                        self.drawn.push(Drawn {
                            key: MeshKey::of(source, tolerance),
                            body: id,
                            top: top.id,
                            first_face,
                        });
                        first_face += source.element_counts()[0];
                    }
                }
            }
        }

        let live: HashSet<MeshKey> = self.drawn.iter().map(|drawn| drawn.key).collect();
        let pages = &mut self.pages;
        self.meshes.retain(|key, entry| {
            let keep = live.contains(key);
            if !keep {
                let page = pages.iter_mut().find(|page| page.id == entry.mesh.page);
                let mesh = &entry.mesh;
                page.unwrap().release(mesh.vertices..mesh.vertices + mesh.size);
            }
            keep
        });
        pages.retain_mut(|page| {
            let keep = page.meshes > 0;
            if !keep {
                page.buffer.destroy(&base.device);
            }
            keep
        });
        for i in 0..self.drawn.len() {
            let Drawn { key, body, .. } = self.drawn[i];
            if self.meshes.contains_key(&key) {
                continue;
            }
            let entry = match key {
                MeshKey::Shape(..) | MeshKey::Fixed(_) => {
                    let source = &doc.solid(body).expect("a solid").source;
                    self.upload(base, &source.mesh(tolerance))
                }
                MeshKey::Derived(_) => {
                    let shown = derived.shown(body).expect("a shown mesh");
                    self.upload(base, &shown.mesh)
                }
            };
            self.meshes.insert(key, entry);
        }

        // Stable, so a boolean's solids keep their face order within a mesh.
        self.drawn.sort_by_key(|drawn| drawn.key);
        self.instances_of.clear();
        for (instance, drawn) in self.drawn.iter().enumerate() {
            self.instances_of
                .entry(drawn.top)
                .or_default()
                .push(instance as u32);
        }
        let drawn = &self.drawn;
        for instances in self.instances_of.values_mut() {
            instances.sort_by_key(|&i| drawn[i as usize].first_face);
        }
        self.groups.clear();
        let mut first = 0;
        for run in self.drawn.chunk_by(|a, b| a.key == b.key) {
            let key = run[0].key;
            self.groups.push(Group {
                key,
                mesh: self.meshes[&key].mesh,
                first,
                count: run.len() as u32,
            });
            first += run.len() as u32;
        }
    }

    fn upload(&mut self, base: &VkBase, mesh: &Mesh) -> MeshEntry {
        let encoded = &mut self.encoded;
        encoded.encode(mesh);
        // `repr(C)` f32 and u32 data without padding.
        let parts = unsafe {
            [
                as_bytes(&encoded.vertices),
                as_bytes(&encoded.indices),
                as_bytes(&encoded.edges),
                as_bytes(&encoded.points),
            ]
        };
        let size: u64 = parts.iter().map(|part| part.len() as u64).sum();

        let found = self
            .pages
            .iter_mut()
            .find_map(|page| Some((page.take(size)?, page)));
        let (mut at, page) = match found {
            Some(found) => found,
            None => {
                let usage = BufferUsageFlags::VertexBuffer | BufferUsageFlags::IndexBuffer;
                let mut buffer = HostBuffer::empty(usage);
                let capacity = size.max(PAGE_SIZE);
                buffer.reserve(base, capacity);
                self.pages.push(Page {
                    id: self.next_page,
                    buffer,
                    free: vec![Range {
                        start: size,
                        end: capacity,
                    }],
                    meshes: 1,
                });
                self.next_page += 1;
                (0, self.pages.last_mut().unwrap())
            }
        };
        let mut offsets = [0; 4];
        for (offset, part) in offsets.iter_mut().zip(parts) {
            *offset = at;
            page.buffer.write(at, part);
            at += part.len() as u64;
        }
        let [vertices, indices, edges, points] = offsets;
        let entry = MeshEntry {
            mesh: GpuMesh {
                page: page.id,
                buffer: page.buffer.buffer,
                size,
                vertices,
                indices,
                edges,
                points,
                index_count: encoded.indices.len() as u32,
                edge_vertices: encoded.edges.len() as u32,
                point_vertices: encoded.points.len() as u32,
            },
            faces: encoded.faces.clone(),
            edges: encoded.edge_ranges.clone(),
        };
        // Kept for the next mesh only at a page's size: a larger one gets
        // its own page anyway, and would keep tens of MB.
        if size > PAGE_SIZE {
            *encoded = Encoded::default();
        }
        entry
    }

    fn write_instances(
        &mut self,
        base: &VkBase,
        doc: &Document,
        view: &Mat4,
        highlights: Highlights,
    ) {
        self.instance_data.clear();
        self.bounds.clear();
        for drawn in &self.drawn {
            let (transform, sphere) = match drawn.key {
                MeshKey::Shape(..) | MeshKey::Fixed(_) => {
                    let solid = doc.solid(drawn.body).expect("bodies changed without geometry");
                    (solid.transform, solid.bounding_sphere())
                }
                MeshKey::Derived(_) => {
                    let sphere = doc.bounding_sphere(drawn.body);
                    (Transform::IDENTITY, sphere.expect("bodies changed without geometry"))
                }
            };
            let model_view = *view * transform.matrix();
            self.instance_data.push(Instance {
                axes: [0, 1, 2, 3].map(|c| model_view.axis(c).to_f32()),
                normal: transform
                    .normal_axes()
                    .map(|n| view.transform_vector(n).to_f32()),
                state: body_state(drawn.top, highlights),
            });
            self.bounds.push((view.transform_point(sphere.0), sphere.1));
        }
        // `Instance` is f32 data without padding.
        let bytes = unsafe { as_bytes(&self.instance_data) };
        if !bytes.is_empty() {
            self.instances.reserve(base, bytes.len() as u64);
            self.instances.write(0, bytes);
        }
    }

    /// Records the bodies' faces, then their edges and vertices over them.
    /// Highlighted bodies show it through their instances' state; selected
    /// and hovered elements are drawn again over their part.
    pub fn draw(
        &self,
        cmd: vk::CommandBuffer,
        push: &ScenePush,
        highlights: Highlights,
        scale_factor: f32,
    ) {
        if self.groups.is_empty() {
            return;
        }
        cmd.bind_vertex_buffers(1, &[self.instances.buffer], &[0]);
        for part in Part::ALL {
            cmd.bind_pipeline(vk::PipelineBindPoint::Graphics, self.scene.get(part));
            self.push(cmd, push);
            for group in &self.groups {
                self.draw_part(
                    cmd,
                    part,
                    &group.mesh,
                    group.first..group.first + group.count,
                );
            }
            let of_part = |item: &Selected| match *item {
                Selected::Element(body, element) if Part::of(element) == part => {
                    Some((body, element))
                }
                _ => None,
            };
            let mut selected = highlights
                .selection
                .items()
                .iter()
                .filter_map(of_part)
                .peekable();
            if selected.peek().is_some() {
                self.push(cmd, &push.highlight(SELECTED, part, scale_factor));
                for (body, element) in selected {
                    self.draw_element(cmd, body, element);
                }
            }
            if let Some((body, element)) = highlights.hover.and_then(of_part) {
                self.push(cmd, &push.highlight(HOVERED, part, scale_factor));
                self.draw_element(cmd, body, element);
            }
        }
    }

    /// Records the pick pass's draws: the `parts` of each instance whose
    /// bounds touch `frustum`, in view space. Faces are always drawn: they
    /// hide what lies behind them.
    pub fn draw_pick(
        &self,
        cmd: vk::CommandBuffer,
        push: &ScenePush,
        frustum: &Frustum,
        parts: &[Part],
    ) {
        if self.groups.is_empty() {
            return;
        }
        cmd.bind_vertex_buffers(1, &[self.instances.buffer], &[0]);
        let near = |instance: &u32| {
            let (center, radius) = self.bounds[*instance as usize];
            frustum.touches_sphere(center, radius)
        };
        for part in Part::ALL {
            if part != Part::Faces && !parts.contains(&part) {
                continue;
            }
            cmd.bind_pipeline(vk::PipelineBindPoint::Graphics, self.pick.get(part));
            self.push(cmd, push);
            for group in &self.groups {
                for instance in (group.first..group.first + group.count).filter(near) {
                    self.draw_part(cmd, part, &group.mesh, instance..instance + 1);
                }
            }
        }
    }

    fn draw_part(
        &self,
        cmd: vk::CommandBuffer,
        part: Part,
        mesh: &GpuMesh,
        instances: Range<u32>,
    ) {
        match part {
            Part::Faces => self.draw_faces(cmd, mesh, instances),
            Part::Edges => self.draw_edges(cmd, mesh, 0..mesh.edge_vertices, instances),
            Part::Vertices => self.draw_points(cmd, mesh, 0..mesh.point_vertices, instances),
        }
    }

    /// Draws one element of a top body, with the pipeline of its part bound.
    /// A face of a boolean drawn as its solids is drawn on its solid.
    fn draw_element(&self, cmd: vk::CommandBuffer, body: BodyId, element: Element) {
        let Some(instances) = self.instances_of.get(&body) else {
            return;
        };
        let (instance, element) = match element {
            Element::Face(face) => {
                let after = instances
                    .partition_point(|&i| self.drawn[i as usize].first_face <= face);
                let Some(&instance) = instances.get(after.wrapping_sub(1)) else {
                    return;
                };
                let local = face - self.drawn[instance as usize].first_face;
                (instance, Element::Face(local))
            }
            _ => match instances[..] {
                [instance] => (instance, element),
                _ => return,
            },
        };
        let group = self.group_of(instance);
        let entry = &self.meshes[&group.key];
        let one = instance..instance + 1;
        match element {
            Element::Face(face) => {
                let Some(range) = entry.faces.get(face as usize) else {
                    return;
                };
                bind_mesh(cmd, &group.mesh);
                cmd.draw_indexed(range.len() as u32, 1, range.start, 0, instance);
            }
            Element::Edge(edge) => {
                if let Some(range) = entry.edges.get(edge as usize) {
                    self.draw_edges(cmd, &group.mesh, range.clone(), one);
                }
            }
            Element::Vertex(vertex) => {
                let first = vertex * CORNERS.len() as u32;
                let range = first..(first + CORNERS.len() as u32).min(group.mesh.point_vertices);
                self.draw_points(cmd, &group.mesh, range, one);
            }
        }
    }

    fn push(&self, cmd: vk::CommandBuffer, push: &ScenePush) {
        let stages = vk::ShaderStageFlags::Vertex | vk::ShaderStageFlags::Fragment;
        cmd.push_constants(self.layout, stages, 0, push.bytes());
    }

    fn group_of(&self, instance: u32) -> &Group {
        let after = self.groups.partition_point(|group| group.first <= instance);
        &self.groups[after - 1]
    }

    fn draw_faces(&self, cmd: vk::CommandBuffer, mesh: &GpuMesh, instances: Range<u32>) {
        bind_mesh(cmd, mesh);
        cmd.draw_indexed(
            mesh.index_count,
            instances.len() as u32,
            0,
            0,
            instances.start,
        );
    }

    fn draw_edges(
        &self,
        cmd: vk::CommandBuffer,
        mesh: &GpuMesh,
        vertices: Range<u32>,
        instances: Range<u32>,
    ) {
        if !vertices.is_empty() {
            cmd.bind_vertex_buffers(0, &[mesh.buffer], &[mesh.edges]);
            let count = vertices.len() as u32;
            cmd.draw(
                count,
                instances.len() as u32,
                vertices.start,
                instances.start,
            );
        }
    }

    fn draw_points(
        &self,
        cmd: vk::CommandBuffer,
        mesh: &GpuMesh,
        vertices: Range<u32>,
        instances: Range<u32>,
    ) {
        if !vertices.is_empty() {
            cmd.bind_vertex_buffers(0, &[mesh.buffer], &[mesh.points]);
            let count = vertices.len() as u32;
            cmd.draw(
                count,
                instances.len() as u32,
                vertices.start,
                instances.start,
            );
        }
    }

    pub fn destroy(&mut self, device: &vk::Device) {
        for page in &mut self.pages {
            page.buffer.destroy(device);
        }
        self.instances.destroy(device);
        self.scene.destroy(device);
        self.pick.destroy(device);
        device.destroy_pipeline_layout(self.layout, None);
    }
}

/// A body's own highlight state: selected or hovered as a whole.
fn body_state(body: BodyId, highlights: Highlights) -> u32 {
    let item = Selected::Body(body);
    let selected = if highlights.selection.contains(&item) {
        SELECTED
    } else {
        0
    };
    let hovered = if highlights.hover == Some(&item) {
        HOVERED
    } else {
        0
    };
    selected | hovered
}

impl Page {
    /// The start of `size` free bytes, now taken, if a span has them.
    fn take(&mut self, size: u64) -> Option<u64> {
        let i = self.free.iter().position(|span| span.end - span.start >= size)?;
        let start = self.free[i].start;
        self.free[i].start += size;
        if self.free[i].is_empty() {
            self.free.remove(i);
        }
        self.meshes += 1;
        Some(start)
    }

    /// Gives a mesh's span back, joined with the free spans it touches.
    fn release(&mut self, span: Range<u64>) {
        self.meshes -= 1;
        if span.is_empty() {
            return;
        }
        let i = self.free.partition_point(|free| free.start < span.start);
        let joins_before = i > 0 && self.free[i - 1].end == span.start;
        let joins_after = self.free.get(i).is_some_and(|free| free.start == span.end);
        match (joins_before, joins_after) {
            (true, true) => {
                self.free[i - 1].end = self.free[i].end;
                self.free.remove(i);
            }
            (true, false) => self.free[i - 1].end = span.end,
            (false, true) => self.free[i].start = span.start,
            (false, false) => self.free.insert(i, span),
        }
    }
}

fn bind_mesh(cmd: vk::CommandBuffer, mesh: &GpuMesh) {
    cmd.bind_vertex_buffers(0, &[mesh.buffer], &[mesh.vertices]);
    cmd.bind_index_buffer(mesh.buffer, mesh.indices, vk::IndexType::Uint32);
}

impl Pipelines {
    /// The scene pass's pipelines, or with `pick` the pick pass's: single
    /// sampled and writing ids.
    fn new(
        base: &VkBase,
        render_pass: vk::RenderPass,
        layout: vk::PipelineLayout,
        pick: bool,
    ) -> Self {
        let create =
            |spv: &[u8], stride: usize, own: &[vk::VertexInputAttributeDescription], cull| {
                let bindings = [
                    vk::VertexInputBindingDescription {
                        binding: 0,
                        stride: stride as u32,
                        input_rate: VertexInputRate::Vertex,
                    },
                    vk::VertexInputBindingDescription {
                        binding: 1,
                        stride: size_of::<Instance>() as u32,
                        input_rate: VertexInputRate::Instance,
                    },
                ];
                let mut attributes = own.to_vec();
                attributes.extend((0..7).map(|i| {
                    attribute(
                        BODY_LOCATION + i,
                        1,
                        Format::R32G32B32Sfloat,
                        12 * i as usize,
                    )
                }));
                attributes.push(attribute(
                    BODY_LOCATION + 7,
                    1,
                    Format::R32Uint,
                    std::mem::offset_of!(Instance, state),
                ));
                let faces = cull == vk::CullModeFlags::Back;
                let desc = PipelineDesc {
                    spv,
                    vertex: if pick { c"vspick" } else { c"vsmain" },
                    fragment: if pick { c"fspick" } else { c"fsmain" },
                    samples: if pick {
                        vk::SampleCountFlags::Type1
                    } else {
                        scene_pass::SAMPLES
                    },
                    bindings: &bindings,
                    attributes: &attributes,
                    cull,
                    // Lines and dots lie on the faces and are pulled toward the eye:
                    // the faces hide what is behind them, and among the parts the
                    // one drawn last wins.
                    depth_write: faces,
                    blend: false,
                };
                pipeline::create(base, render_pass, layout, &desc)
            };
        let float3 = Format::R32G32B32Sfloat;
        Self {
            mesh: create(
                include_bytes!("../../spv/mesh.spv"),
                size_of::<MeshVertex>(),
                &[
                    attribute(0, 0, float3, 0),
                    attribute(1, 0, float3, 12),
                    attribute(2, 0, Format::R32Uint, 24),
                ],
                vk::CullModeFlags::Back,
            ),
            edge: create(
                include_bytes!("../../spv/edge.spv"),
                size_of::<EdgeVertex>(),
                &[
                    attribute(0, 0, float3, 0),
                    attribute(1, 0, float3, 12),
                    attribute(2, 0, Format::R32Sfloat, 24),
                    attribute(3, 0, Format::R32Sfloat, 28),
                    attribute(4, 0, Format::R32Uint, 32),
                ],
                vk::CullModeFlags::None,
            ),
            point: create(
                include_bytes!("../../spv/point.spv"),
                size_of::<PointVertex>(),
                &[
                    attribute(0, 0, float3, 0),
                    attribute(1, 0, Format::R32G32Sfloat, 12),
                    attribute(2, 0, Format::R32Uint, 20),
                ],
                vk::CullModeFlags::None,
            ),
        }
    }

    fn get(&self, part: Part) -> vk::Pipeline {
        match part {
            Part::Faces => self.mesh,
            Part::Edges => self.edge,
            Part::Vertices => self.point,
        }
    }

    fn destroy(&self, device: &vk::Device) {
        for pipeline in [self.mesh, self.edge, self.point] {
            device.destroy_pipeline(pipeline, None);
        }
    }
}

impl Encoded {
    fn encode(&mut self, mesh: &Mesh) {
        self.vertices.clear();
        self.indices.clear();
        self.edges.clear();
        self.points.clear();
        self.faces.clear();
        self.edge_ranges.clear();
        self.vertex_of.clear();
        self.by_face.clear();
        self.by_face.extend(0..mesh.triangles.len() as u32);
        self.by_face.sort_by_key(|&t| mesh.triangles[t as usize].face);

        // Triangles by face, so each face's indices are one range.
        let mut triangles = self.by_face.iter().map(|&t| &mesh.triangles[t as usize]).peekable();
        for face in 0..mesh.faces.len() as u32 {
            let start = self.indices.len() as u32;
            let first_vertex = self.vertices.len();
            let outward = mesh.faces[face as usize];
            self.normal_sums.clear();
            while let Some(triangle) = triangles.next_if(|t| t.face == face) {
                let [a, b, c] = triangle.points.map(|p| mesh.points[p as usize]);
                let area_normal = (b - a).cross(c - a);
                for point in triangle.points {
                    let next = self.vertices.len() as u32;
                    let vertex = *self.vertex_of.entry((point, face)).or_insert(next);
                    let position = mesh.points[point as usize];
                    let normal = outward.normal_at(position);
                    if vertex == next {
                        self.vertices.push(MeshVertex {
                            position: position.to_f32(),
                            normal: normal.unwrap_or(Vec3::ZERO).to_f32(),
                            face,
                        });
                    }
                    if normal.is_none() {
                        let i = vertex as usize - first_vertex;
                        if i == self.normal_sums.len() {
                            self.normal_sums.push(Vec3::ZERO);
                        }
                        self.normal_sums[i] = self.normal_sums[i] + area_normal;
                    }
                    self.indices.push(vertex);
                }
            }
            let sums = self.normal_sums.iter();
            for (vertex, sum) in self.vertices[first_vertex..].iter_mut().zip(sums) {
                vertex.normal = sum.normalize().to_f32();
            }
            self.faces.push(start..self.indices.len() as u32);
        }

        for (index, edge) in mesh.edges.iter().enumerate() {
            let start = self.edges.len() as u32;
            let ends = edge.points.iter().zip(edge.points.iter().skip(1));
            let closing = edge
                .closed
                .then(|| (edge.points.last().unwrap(), &edge.points[0]));
            for (&a, &b) in ends.chain(closing) {
                let [a, b] = [a, b].map(|p| mesh.points[p as usize].to_f32());
                // Both ends' left sides: seen from `b`, `a`'s left is its right.
                let corner = |at, other, side, end| EdgeVertex {
                    at,
                    other,
                    side,
                    end,
                    edge: index as u32,
                };
                let (a_left, a_right) = (corner(a, b, 1.0, 0.0), corner(a, b, -1.0, 0.0));
                let (b_left, b_right) = (corner(b, a, -1.0, 1.0), corner(b, a, 1.0, 1.0));
                self.edges
                    .extend([a_left, a_right, b_right, a_left, b_right, b_left]);
            }
            self.edge_ranges.push(start..self.edges.len() as u32);
        }

        for (index, vertex) in mesh.vertices.iter().enumerate() {
            let position = mesh.points[vertex.point as usize].to_f32();
            self.points.extend(CORNERS.map(|corner| PointVertex {
                position,
                corner,
                vertex: index as u32,
            }));
        }
    }
}
