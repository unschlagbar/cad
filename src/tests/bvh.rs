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
fn pair_query_finds_every_overlap_and_few_others() {
    let mut random = Random(21);
    let a = random_boxes(&mut random, 2000, 20.0, 2.0);
    let b = random_boxes(&mut random, 1500, 20.0, 2.0);
    let (ta, tb) = (Bvh::new(&a), Bvh::new(&b));
    let mut found = Vec::new();
    ta.for_overlapping_pairs(&tb, |i, j| found.push((i, j)));
    let unique: HashSet<(u32, u32)> = found.iter().copied().collect();
    assert_eq!(unique.len(), found.len(), "a pair reported twice");
    let mut overlapping = 0;
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            if x.overlaps(y) {
                overlapping += 1;
                assert!(unique.contains(&(i as u32, j as u32)));
            }
        }
    }
    assert!(overlapping > 100);
    // A pair of leaves reports all of their up to 4 x 4 items.
    assert!(found.len() < 50 * overlapping, "{} candidates for {overlapping} overlaps", found.len());
}

#[test]
fn touching_boxes_overlap() {
    let a = [Aabb::around([Vec3::ZERO, Vec3::ONE])];
    let b = [Aabb::around([Vec3::ONE, Vec3::ONE * 2.0])];
    let mut pairs = 0;
    Bvh::new(&a).for_overlapping_pairs(&Bvh::new(&b), |_, _| pairs += 1);
    assert_eq!(pairs, 1);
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
