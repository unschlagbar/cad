//! A bounding volume hierarchy over boxes: which items may touch a box, and
//! which pairs of items of two trees may touch. Boxes are f32, rounded
//! outward, so an item's box always holds its f64 geometry.

use crate::math::Vec3;

/// Most items in a leaf.
const LEAF: usize = 4;
/// Bins per axis of the surface area heuristic.
const BINS: usize = 16;

/// Closed: boxes that only touch overlap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Aabb {
    pub const EMPTY: Self = Self {
        min: [f32::INFINITY; 3],
        max: [f32::NEG_INFINITY; 3],
    };

    /// The smallest f32 box that holds every point.
    pub fn around(points: impl IntoIterator<Item = Vec3>) -> Self {
        let mut bounds = Self::EMPTY;
        for p in points {
            for (k, x) in p.to_array().into_iter().enumerate() {
                bounds.min[k] = bounds.min[k].min(down(x));
                bounds.max[k] = bounds.max[k].max(up(x));
            }
        }
        bounds
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        (0..3).all(|k| self.min[k] <= other.max[k] && other.min[k] <= self.max[k])
    }

    /// Whether `other` lies wholly inside this box.
    pub fn holds(&self, other: &Self) -> bool {
        (0..3).all(|k| self.min[k] <= other.min[k] && other.max[k] <= self.max[k])
    }

    pub fn union(&self, other: &Self) -> Self {
        Self {
            min: [0, 1, 2].map(|k| self.min[k].min(other.min[k])),
            max: [0, 1, 2].map(|k| self.max[k].max(other.max[k])),
        }
    }

    /// Half the surface area; zero for an empty box.
    fn half_area(&self) -> f32 {
        let [x, y, z] = [0, 1, 2].map(|k| (self.max[k] - self.min[k]).max(0.0));
        x * y + y * z + z * x
    }

    /// Twice the centre, which orders boxes as well as the centre does, as
    /// a box of one point.
    fn center2(&self) -> Self {
        let c = [0, 1, 2].map(|k| self.min[k] + self.max[k]);
        Self { min: c, max: c }
    }
}

/// The largest f32 not above `x`.
fn down(x: f64) -> f32 {
    let r = x as f32;
    if r as f64 > x { r.next_down() } else { r }
}

/// The smallest f32 not below `x`.
fn up(x: f64) -> f32 {
    let r = x as f32;
    if (r as f64) < x { r.next_up() } else { r }
}

/// 32 bytes. An inner node's first child follows it.
#[derive(Clone, Copy, Debug)]
struct Node {
    bounds: Aabb,
    /// A leaf's first slot in `items`; an inner node's second child.
    index: u32,
    /// Items in a leaf; zero for an inner node.
    count: u32,
}

#[derive(Clone, Copy)]
struct Item {
    bounds: Aabb,
    index: u32,
}

pub struct Bvh {
    nodes: Vec<Node>,
    /// Item indices, each leaf's in one run.
    items: Vec<u32>,
}

impl Bvh {
    /// A tree over `boxes`, item `i` being `boxes[i]`. Binned surface area
    /// heuristic; deterministic for the same boxes.
    pub fn new(boxes: &[Aabb]) -> Self {
        // Sorted in place, so every pass over a node's items runs through memory in order.
        let mut items: Vec<Item> = boxes
            .iter()
            .enumerate()
            .map(|(i, &bounds)| Item {
                bounds,
                index: i as u32,
            })
            .collect();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let mut nodes = build(&mut items, 0, threads.next_power_of_two().ilog2() + 1);
        nodes.shrink_to_fit();
        // Collected from a borrow: an in-place collect would keep the items' larger allocation.
        let items = items.iter().map(|item| item.index).collect();
        Self { nodes, items }
    }

    /// Bytes the tree holds.
    pub fn memory(&self) -> usize {
        self.nodes.capacity() * size_of::<Node>() + self.items.capacity() * size_of::<u32>()
    }

    /// Every item in a leaf whose box overlaps `query`: the items that may
    /// overlap it, and possibly some that do not.
    pub fn for_overlapping(&self, query: &Aabb, mut f: impl FnMut(u32)) {
        if self.items.is_empty() {
            return;
        }
        let mut stack = vec![0];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n];
            if !node.bounds.overlaps(query) {
                continue;
            }
            match self.leaf(node) {
                Some(items) => items.iter().for_each(|&i| f(i)),
                None => stack.extend([n + 1, node.index as usize]),
            }
        }
    }

    /// Every pair (item of this tree, item of `other`) from two leaves whose
    /// boxes overlap: the pairs that may overlap, and possibly some that do not.
    pub fn for_overlapping_pairs(&self, other: &Bvh, mut f: impl FnMut(u32, u32)) {
        if self.items.is_empty() || other.items.is_empty() {
            return;
        }
        let mut stack = vec![(0, 0)];
        while let Some((a, b)) = stack.pop() {
            let (na, nb) = (&self.nodes[a], &other.nodes[b]);
            if !na.bounds.overlaps(&nb.bounds) {
                continue;
            }
            match (self.leaf(na), other.leaf(nb)) {
                (Some(ia), Some(ib)) => {
                    for &i in ia {
                        for &j in ib {
                            f(i, j);
                        }
                    }
                }
                // Descend into the larger of two inner nodes, else the inner one.
                (None, Some(_)) => stack.extend([(a + 1, b), (na.index as usize, b)]),
                (Some(_), None) => stack.extend([(a, b + 1), (a, nb.index as usize)]),
                (None, None) if na.bounds.half_area() >= nb.bounds.half_area() => {
                    stack.extend([(a + 1, b), (na.index as usize, b)])
                }
                (None, None) => stack.extend([(a, b + 1), (a, nb.index as usize)]),
            }
        }
    }

    fn leaf(&self, node: &Node) -> Option<&[u32]> {
        let start = node.index as usize;
        (node.count > 0).then(|| &self.items[start..start + node.count as usize])
    }
}

/// Runs with fewer items than this are built on one thread.
const PARALLEL_ITEMS: usize = 1 << 14;

/// The nodes over `run`, which starts at slot `start` of the items; an
/// inner node's second child counts from the first node returned. The two
/// halves of a split are built on their own threads `parallel` levels deep.
fn build(run: &mut [Item], start: usize, parallel: u32) -> Vec<Node> {
    if parallel == 0 || run.len() < PARALLEL_ITEMS {
        return build_serial(run, start);
    }
    let (bounds, centers) = extent(run);
    let mid = split(run, &centers);
    let (first, second) = run.split_at_mut(mid);
    let (first, second) = std::thread::scope(|scope| {
        let second = scope.spawn(|| build(second, start + mid, parallel - 1));
        (build(first, start, parallel - 1), second.join().unwrap())
    });
    let mut nodes = Vec::with_capacity(1 + first.len() + second.len());
    nodes.push(Node {
        bounds,
        index: (1 + first.len()) as u32,
        count: 0,
    });
    for (offset, part) in [(1, first), (nodes[0].index, second)] {
        nodes.extend(part.into_iter().map(|node| match node.count {
            0 => Node { index: node.index + offset, ..node },
            _ => node,
        }));
    }
    nodes
}

fn build_serial(run: &mut [Item], start: usize) -> Vec<Node> {
    let mut nodes = Vec::with_capacity(2 * run.len() / LEAF + 1);
    // (start, end, parent whose second child this is), within `run`
    let mut tasks = vec![(0, run.len(), None::<usize>)];
    while let Some((first, end, parent)) = tasks.pop() {
        let index = nodes.len();
        if let Some(parent) = parent {
            let parent: &mut Node = &mut nodes[parent];
            parent.index = index as u32;
        }
        let part = &mut run[first..end];
        let (bounds, centers) = extent(part);
        match (part.len() > LEAF).then(|| split(part, &centers)) {
            Some(mid) => {
                nodes.push(Node {
                    bounds,
                    index: 0,
                    count: 0,
                });
                // The first child is built next, so it lands right after this node.
                tasks.push((first + mid, end, Some(index)));
                tasks.push((first, first + mid, None));
            }
            None => nodes.push(Node {
                bounds,
                index: (start + first) as u32,
                count: part.len() as u32,
            }),
        }
    }
    nodes
}

/// The box around the items, and the box around their centres.
fn extent(run: &[Item]) -> (Aabb, Aabb) {
    run.iter().fold((Aabb::EMPTY, Aabb::EMPTY), |(b, c), item| {
        (b.union(&item.bounds), c.union(&item.bounds.center2()))
    })
}

/// Where to split: items whose centre falls in a bin before `first_right`
/// along `axis` go first.
struct Split {
    cost: f32,
    axis: usize,
    first_right: usize,
}

/// Splits `run` in place where the surface area heuristic is lowest, over
/// `BINS` bins of box centres per axis (`centers` bounds them), and returns
/// the size of the first part. Items whose centres all fall together split
/// in half.
fn split(run: &mut [Item], centers: &Aabb) -> usize {
    let scale = [0, 1, 2].map(|k| {
        let extent = centers.max[k] - centers.min[k];
        if extent > 0.0 { BINS as f32 / extent } else { 0.0 }
    });
    let bin = |item: &Item, axis: usize| {
        let c = item.bounds.min[axis] + item.bounds.max[axis];
        (((c - centers.min[axis]) * scale[axis]) as usize).min(BINS - 1)
    };
    let mut bins = [[(Aabb::EMPTY, 0u32); BINS]; 3];
    for item in run.iter() {
        for axis in 0..3 {
            let slot = &mut bins[axis][bin(item, axis)];
            slot.0 = slot.0.union(&item.bounds);
            slot.1 += 1;
        }
    }
    let mut best: Option<Split> = None;
    for axis in (0..3).filter(|&k| scale[k] > 0.0) {
        let bins = &bins[axis];
        // Area and count of everything before each split, then the cost with what follows.
        let mut before = [(0.0, 0); BINS];
        let mut acc = (Aabb::EMPTY, 0);
        for k in 1..BINS {
            acc = (acc.0.union(&bins[k - 1].0), acc.1 + bins[k - 1].1);
            before[k] = (acc.0.half_area(), acc.1);
        }
        let mut after = (Aabb::EMPTY, 0);
        for k in (1..BINS).rev() {
            after = (after.0.union(&bins[k].0), after.1 + bins[k].1);
            let (area, count) = before[k];
            if count == 0 || after.1 == 0 {
                continue;
            }
            let cost = area * count as f32 + after.0.half_area() * after.1 as f32;
            if best.as_ref().is_none_or(|b| cost < b.cost) {
                best = Some(Split {
                    cost,
                    axis,
                    first_right: k,
                });
            }
        }
    }
    let Some(best) = best else {
        return run.len() / 2;
    };
    let mut mid = 0;
    for k in 0..run.len() {
        if bin(&run[k], best.axis) < best.first_right {
            run.swap(k, mid);
            mid += 1;
        }
    }
    mid
}
