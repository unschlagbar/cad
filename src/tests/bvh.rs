use std::collections::HashSet;

use super::Random;
use crate::kernel::bvh::{Aabb, Bvh};
use crate::math::Vec3;

fn random_boxes(random: &mut Random, n: usize, spread: f64, size: f64) -> Vec<Aabb> {
    (0..n)
        .map(|_| {
            let p = random.point(spread);
            let extent = Vec3::new(random.next(size).abs(), random.next(size).abs(), random.next(size).abs());
            Aabb::around([p, p + extent])
        })
        .collect()
}

#[test]
fn boxes_round_outward() {
    let p = Vec3::new(0.1, -1.0 / 3.0, 1e10 + 0.5);
    let b = Aabb::around([p]);
    for (k, x) in p.to_array().into_iter().enumerate() {
        assert!((b.min[k] as f64) <= x && x <= b.max[k] as f64);
    }
    let exact = Aabb::around([Vec3::new(0.5, 2.0, -4.0)]);
    assert_eq!(exact.min, exact.max);
}

#[test]
fn box_query_finds_every_overlap() {
    let mut random = Random(20);
    let boxes = random_boxes(&mut random, 3000, 100.0, 4.0);
    let tree = Bvh::new(&boxes);
    for query in random_boxes(&mut random, 200, 100.0, 10.0) {
        let mut found = Vec::new();
        tree.for_overlapping(&query, |i| found.push(i));
        let unique: HashSet<u32> = found.iter().copied().collect();
        assert_eq!(unique.len(), found.len(), "an item reported twice");
        for (i, b) in boxes.iter().enumerate() {
            if b.overlaps(&query) {
                assert!(unique.contains(&(i as u32)));
            }
        }
    }
}

#[test]
fn touching_boxes_overlap() {
    let a = Aabb::around([Vec3::ZERO, Vec3::ONE]);
    let b = Aabb::around([Vec3::ONE, Vec3::ONE * 2.0]);
    let mut found = 0;
    Bvh::new(&[a]).for_overlapping(&b, |_| found += 1);
    assert_eq!(found, 1);
}

#[test]
fn a_plane_keeps_the_boxes_it_reaches() {
    let unit = Aabb::around([Vec3::ZERO, Vec3::ONE]);
    let normal = Vec3::new(1.0, 1.0, 1.0);
    assert!(unit.meets_plane(Vec3::ONE * 0.5, normal));
    assert!(unit.meets_plane(Vec3::ONE, normal), "a corner on the plane");
    assert!(!unit.meets_plane(Vec3::ONE * 1.01, normal));
    assert!(!unit.meets_plane(Vec3::ONE * -0.01, normal));
    assert!(unit.meets_plane(Vec3::new(9.0, 0.5, 9.0), Vec3::Y), "a plane through the box, far off its centre");
    assert!(unit.meets_plane(Vec3::ZERO, Vec3::ZERO), "no plane keeps everything");
}

#[test]
fn a_narrowed_query_finds_every_box_it_keeps() {
    let mut random = Random(22);
    let boxes = random_boxes(&mut random, 3000, 50.0, 2.0);
    let tree = Bvh::new(&boxes);
    let query = Aabb::around([Vec3::ONE * -50.0, Vec3::ONE * 50.0]);
    let (point, normal) = (Vec3::new(1.0, -2.0, 3.0), Vec3::new(0.3, 1.0, -0.4));
    let meets = |b: &Aabb| b.meets_plane(point, normal);
    let mut found = HashSet::new();
    tree.for_overlapping_where(&query, meets, |i| _ = found.insert(i));
    let kept: Vec<usize> = (0..boxes.len()).filter(|&i| meets(&boxes[i])).collect();
    assert!(kept.len() > 20 && kept.len() < 1000, "{} boxes reach the plane", kept.len());
    for i in kept {
        assert!(found.contains(&(i as u32)));
    }
    // Leaves report all of their up to 4 items.
    assert!(found.len() < 4 * 1000);
}

#[test]
fn degenerate_inputs_build() {
    let empty = Bvh::new(&[]);
    empty.for_overlapping(&Aabb::around([Vec3::ZERO]), |_| panic!("an empty tree has no items"));

    // Every centre equal: split in half, never a leaf over its size.
    let same = vec![Aabb::around([Vec3::ZERO, Vec3::ONE]); 1000];
    let tree = Bvh::new(&same);
    let mut found = 0;
    tree.for_overlapping(&same[0], |_| found += 1);
    assert_eq!(found, 1000);
}
