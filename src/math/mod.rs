//! f64 vectors and matrices. Geometry is f64 everywhere; only what goes to the
//! GPU is converted to f32.

// The kernel's booleans are their first callers outside the tests.
#[cfg_attr(not(test), expect(dead_code))]
pub mod expansion;
#[cfg_attr(not(test), expect(dead_code))]
pub mod interval;
pub mod linear;
pub mod predicates;

use std::ops::{Add, Index, IndexMut, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    pub const ONE: Self = Self::new(1.0, 1.0, 1.0);
    pub const X: Self = Self::new(1.0, 0.0, 0.0);
    pub const Y: Self = Self::new(0.0, 1.0, 0.0);
    pub const Z: Self = Self::new(0.0, 0.0, 1.0);

    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub fn cross(self, other: Self) -> Self {
        Self::new(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }

    pub fn normalize(self) -> Self {
        self * (1.0 / self.length())
    }

    /// The product of each component with the one of `other`.
    pub fn scale_by(self, other: Self) -> Self {
        Self::new(self.x * other.x, self.y * other.y, self.z * other.z)
    }

    /// The unit vector along axis `i` (0 for X, 1 for Y, 2 for Z).
    pub fn axis(i: usize) -> Self {
        [Self::X, Self::Y, Self::Z][i]
    }

    pub fn to_array(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }

    /// The components in order X, Y, Z.
    pub fn iter(self) -> impl Iterator<Item = f64> {
        [self.x, self.y, self.z].into_iter()
    }

    /// `f` applied to each component.
    pub fn map(self, f: impl Fn(f64) -> f64) -> Self {
        Self::new(f(self.x), f(self.y), f(self.z))
    }

    pub fn to_f32(self) -> [f32; 3] {
        [self.x as f32, self.y as f32, self.z as f32]
    }
}

impl From<[f64; 3]> for Vec3 {
    fn from([x, y, z]: [f64; 3]) -> Self {
        Self::new(x, y, z)
    }
}

/// Component `i`: 0 for X, 1 for Y, 2 for Z.
impl Index<usize> for Vec3 {
    type Output = f64;
    fn index(&self, i: usize) -> &f64 {
        match i {
            0 => &self.x,
            1 => &self.y,
            2 => &self.z,
            _ => panic!("Vec3 index {i} out of range"),
        }
    }
}

impl IndexMut<usize> for Vec3 {
    fn index_mut(&mut self, i: usize) -> &mut f64 {
        match i {
            0 => &mut self.x,
            1 => &mut self.y,
            2 => &mut self.z,
            _ => panic!("Vec3 index {i} out of range"),
        }
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f64> for Vec3 {
    type Output = Self;
    fn mul(self, s: f64) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }
}

impl Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

/// A unit quaternion: a rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    pub w: f64,
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Quat {
    pub const IDENTITY: Self = Self {
        w: 1.0,
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    /// Rotation by `angle` radians around the unit vector `axis`, counter-
    /// clockwise looking down the axis.
    pub fn from_axis_angle(axis: Vec3, angle: f64) -> Self {
        let (sin, cos) = (angle / 2.0).sin_cos();
        Self {
            w: cos,
            x: axis.x * sin,
            y: axis.y * sin,
            z: axis.z * sin,
        }
    }

    /// The shortest rotation that turns unit vector `from` onto unit vector
    /// `to`; opposite vectors turn half around an axis across `from`, held
    /// exactly (`w` is 0, where `from_axis_angle` would round cos(π/2)).
    pub fn between(from: Vec3, to: Vec3) -> Self {
        let axis = from.cross(to);
        let cos = from.dot(to);
        if axis.length() < 1e-12 && cos < 0.0 {
            let across = if from.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
            let axis = from.cross(across).normalize();
            return Self { w: 0.0, x: axis.x, y: axis.y, z: axis.z };
        }
        // Half the angle: the quaternion (1 + cos, axis) normalized.
        let q = Self {
            w: 1.0 + cos,
            x: axis.x,
            y: axis.y,
            z: axis.z,
        };
        q.normalize()
    }

    pub fn rotate(self, v: Vec3) -> Vec3 {
        let u = Vec3::new(self.x, self.y, self.z);
        let t = u.cross(v) * 2.0;
        v + t * self.w + u.cross(t)
    }

    /// The rotated unit axes: the columns of the rotation matrix. An axis
    /// within rounding error of a world axis is exactly that axis, and the
    /// other two then lie exactly across it, so a right-angle turn (which a
    /// quaternion holds only rounded, through √2/2) places points without
    /// error, and a turn that keeps a plane along a world axis keeps it
    /// exactly in place, as the exact booleans need where faces meet.
    pub fn axes(self) -> [Vec3; 3] {
        let mut axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| along_axis(self.rotate(axis)).to_array());
        for i in 0..3 {
            if let Some(j) = (0..3).find(|&j| axes[i][j].abs() == 1.0) {
                for (k, other) in axes.iter_mut().enumerate() {
                    if k != i {
                        other[j] = 0.0;
                    }
                }
            }
        }
        axes.map(|[x, y, z]| Vec3::new(x, y, z))
    }

    /// Turns by `angles.x` around X, then `angles.y` around Y, then
    /// `angles.z` around Z, in radians, each around the fixed world axis.
    pub fn from_euler(angles: Vec3) -> Self {
        let turn = |axis, angle| Self::from_axis_angle(axis, angle);
        turn(Vec3::Z, angles.z) * turn(Vec3::Y, angles.y) * turn(Vec3::X, angles.x)
    }

    /// The angles of [`Quat::from_euler`] that give this rotation, Y within
    /// ±90°. Where Y is ±90° only X + Z or X − Z is defined, and X is taken as 0.
    pub fn to_euler(self) -> Vec3 {
        let [x, y, z] = self.axes();
        let sin_y = (-x.z).clamp(-1.0, 1.0);
        if sin_y.abs() > 1.0 - 1e-12 {
            return Vec3::new(0.0, sin_y.asin(), (-y.x).atan2(y.y));
        }
        Vec3::new(y.z.atan2(z.z), sin_y.asin(), x.y.atan2(x.x))
    }

    /// The opposite rotation.
    pub fn inverse(self) -> Self {
        Self {
            w: self.w,
            x: -self.x,
            y: -self.y,
            z: -self.z,
        }
    }

    /// Back to unit length, which products lose bit by bit.
    pub fn normalize(self) -> Self {
        let n = (self.w * self.w + self.x * self.x + self.y * self.y + self.z * self.z).sqrt();
        Self {
            w: self.w / n,
            x: self.x / n,
            y: self.y / n,
            z: self.z / n,
        }
    }
}

impl Mul for Quat {
    type Output = Self;
    /// `self` after `o`.
    fn mul(self, o: Self) -> Self {
        Self {
            w: self.w * o.w - self.x * o.x - self.y * o.y - self.z * o.z,
            x: self.w * o.x + self.x * o.w + self.y * o.z - self.z * o.y,
            y: self.w * o.y - self.x * o.z + self.y * o.w + self.z * o.x,
            z: self.w * o.z + self.x * o.y - self.y * o.x + self.z * o.w,
        }
    }
}

/// Places a body: scale, then rotation, then translation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Transform {
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    pub fn at(translation: Vec3) -> Self {
        Self {
            translation,
            ..Self::IDENTITY
        }
    }

    pub fn matrix(&self) -> Mat4 {
        let [x, y, z] = self.rotation.axes();
        let s = self.scale;
        let t = self.translation;
        Mat4::from_columns(x * s.x, y * s.y, z * s.z, t)
    }

    /// Its turn and shift, without the scale.
    pub fn rigid(&self) -> Self {
        Self { scale: Vec3::ONE, ..*self }
    }

    /// Its scale alone.
    pub fn scaling(&self) -> Self {
        Self { scale: self.scale, ..Self::IDENTITY }
    }

    /// `inner` placed by `self`, which does not scale: `self` after `inner`.
    /// The shift goes through the matrix, so a point `inner` places on a
    /// plane along `self`'s axes lands where `self` puts that plane's points.
    pub fn place(&self, inner: &Transform) -> Self {
        Self {
            translation: self.matrix().transform_point(inner.translation),
            rotation: (self.rotation * inner.rotation).normalize(),
            scale: inner.scale,
        }
    }

    /// `self` seen from `frame`, which does not scale: `frame.place` of the
    /// result is `self`.
    pub fn relative_to(&self, frame: &Transform) -> Self {
        let back = frame.rotation.inverse();
        Self {
            translation: back.rotate(self.translation - frame.translation),
            rotation: (back * self.rotation).normalize(),
            scale: self.scale,
        }
    }

    /// The inverse transpose of the matrix's upper 3x3, as columns: it maps
    /// normals. The scale must not be zero on any axis.
    pub fn normal_axes(&self) -> [Vec3; 3] {
        let [x, y, z] = self.rotation.axes();
        let s = self.scale;
        [x * (1.0 / s.x), y * (1.0 / s.y), z * (1.0 / s.z)]
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// A sphere around `spheres` (centre, radius): the centre of their box and the
/// radius that holds them all. `None` for none.
pub fn bounding_sphere(spheres: impl Iterator<Item = (Vec3, f64)> + Clone) -> Option<(Vec3, f64)> {
    let mut min = Vec3::new(f64::MAX, f64::MAX, f64::MAX);
    let mut max = -min;
    for (c, r) in spheres.clone() {
        min = Vec3::new(min.x.min(c.x - r), min.y.min(c.y - r), min.z.min(c.z - r));
        max = Vec3::new(max.x.max(c.x + r), max.y.max(c.y + r), max.z.max(c.z + r));
    }
    let center = (min + max) * 0.5;
    let radius = spheres
        .map(|(c, r)| (c - center).length() + r)
        .reduce(f64::max)?;
    Some((center, radius))
}

/// Where the ray from `origin` along `direction` meets the plane through
/// `point` with `normal`, in either direction; `None` when it runs parallel.
pub fn ray_plane(origin: Vec3, direction: Vec3, point: Vec3, normal: Vec3) -> Option<Vec3> {
    let along = direction.dot(normal);
    if along.abs() < 1e-12 * direction.length() * normal.length() {
        return None;
    }
    Some(origin + direction * ((point - origin).dot(normal) / along))
}

/// The point of triangle `[a, b, c]` nearest to `p` (Ericson, Real-Time
/// Collision Detection, 5.1.5).
pub fn closest_on_triangle(p: Vec3, [a, b, c]: [Vec3; 3]) -> Vec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
}

/// The space a clip matrix sees, as planes `(n, d)` that hold the points
/// with `n · p + d >= 0`: left, right, top, bottom and near.
pub struct Frustum {
    planes: [[f64; 4]; 5],
}

impl Frustum {
    /// The planes of `clip`, a projection to Vulkan clip space with reversed,
    /// infinite depth, in the space it projects from.
    pub fn from_clip(clip: &Mat4) -> Self {
        let row = |r: usize| [0, 1, 2, 3].map(|c| clip.cols[c][r]);
        let (x, y, z, w) = (row(0), row(1), row(2), row(3));
        let plus = |a: [f64; 4], b: [f64; 4], s: f64| std::array::from_fn(|i| a[i] + s * b[i]);
        Self {
            planes: [
                plus(w, x, 1.0),
                plus(w, x, -1.0),
                plus(w, y, 1.0),
                plus(w, y, -1.0),
                plus(w, z, -1.0),
            ],
        }
    }

    /// Whether some of the sphere may be inside.
    pub fn touches_sphere(&self, center: Vec3, radius: f64) -> bool {
        self.planes.iter().all(|&[a, b, c, d]| {
            let n = Vec3::new(a, b, c);
            n.dot(center) + d >= -radius * n.length()
        })
    }
}

/// Column-major, `cols[c][r]`, multiplying column vectors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4 {
    pub cols: [[f64; 4]; 4],
}

impl Mat4 {
    /// An affine matrix from its three axes and its translation.
    pub fn from_columns(x: Vec3, y: Vec3, z: Vec3, t: Vec3) -> Self {
        Self {
            cols: [
                [x.x, x.y, x.z, 0.0],
                [y.x, y.y, y.z, 0.0],
                [z.x, z.y, z.z, 0.0],
                [t.x, t.y, t.z, 1.0],
            ],
        }
    }

    /// The first three rows of column `c`: an axis for `c < 3`, the
    /// translation for `c == 3`.
    pub fn axis(&self, c: usize) -> Vec3 {
        Vec3::new(self.cols[c][0], self.cols[c][1], self.cols[c][2])
    }

    /// `v` through the upper 3x3, without the translation.
    pub fn transform_vector(&self, v: Vec3) -> Vec3 {
        self.axis(0) * v.x + self.axis(1) * v.y + self.axis(2) * v.z
    }

    /// Right-handed view matrix: the camera looks down its -Z.
    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let f = (target - eye).normalize();
        let s = f.cross(up).normalize();
        let u = s.cross(f);
        Self {
            cols: [
                [s.x, u.x, -f.x, 0.0],
                [s.y, u.y, -f.y, 0.0],
                [s.z, u.z, -f.z, 0.0],
                [-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0],
            ],
        }
    }

    /// Perspective for Vulkan clip space (y down, depth 0..1) with reversed,
    /// infinite depth: the near plane maps to 1 and infinity to 0. That spends
    /// float precision evenly over distance instead of crowding it at the near
    /// plane, so no far plane has to be chosen for the model.
    pub fn perspective_reverse_z(fov_y: f64, aspect: f64, near: f64) -> Self {
        let f = 1.0 / (fov_y / 2.0).tan();
        Self {
            cols: [
                [f / aspect, 0.0, 0.0, 0.0],
                [0.0, -f, 0.0, 0.0],
                [0.0, 0.0, 0.0, -1.0],
                [0.0, 0.0, near, 0.0],
            ],
        }
    }

    /// Orthographic for Vulkan clip space (y down) with reversed depth, for a
    /// view whose target lies `distance` ahead: `half_height` is half the
    /// height shown, and depth runs linearly from 1 at `depth` before the
    /// target to 0 at `depth` behind it.
    pub fn orthographic_reverse_z(
        half_height: f64,
        aspect: f64,
        distance: f64,
        depth: f64,
    ) -> Self {
        Self {
            cols: [
                [1.0 / (half_height * aspect), 0.0, 0.0, 0.0],
                [0.0, -1.0 / half_height, 0.0, 0.0],
                [0.0, 0.0, 1.0 / (2.0 * depth), 0.0],
                [0.0, 0.0, (distance + depth) / (2.0 * depth), 1.0],
            ],
        }
    }

    /// `self * (p, 1)`, in homogeneous coordinates.
    pub fn transform(&self, p: Vec3) -> [f64; 4] {
        let v = [p.x, p.y, p.z, 1.0];
        std::array::from_fn(|r| (0..4).map(|k| self.cols[k][r] * v[k]).sum())
    }

    /// `p` through an affine matrix, whose last row is (0, 0, 0, 1).
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let [x, y, z, _] = self.transform(p);
        Vec3::new(x, y, z)
    }

    /// The inverse, by cofactors; `None` when the matrix is singular.
    pub fn inverse(&self) -> Option<Self> {
        // Flattened column-major; the cofactor formulas hold for either order.
        let m: [f64; 16] = std::array::from_fn(|i| self.cols[i / 4][i % 4]);
        let mut inv = [0.0; 16];
        inv[0] = m[5] * m[10] * m[15] - m[5] * m[11] * m[14] - m[9] * m[6] * m[15]
            + m[9] * m[7] * m[14]
            + m[13] * m[6] * m[11]
            - m[13] * m[7] * m[10];
        inv[4] = -m[4] * m[10] * m[15] + m[4] * m[11] * m[14] + m[8] * m[6] * m[15]
            - m[8] * m[7] * m[14]
            - m[12] * m[6] * m[11]
            + m[12] * m[7] * m[10];
        inv[8] = m[4] * m[9] * m[15] - m[4] * m[11] * m[13] - m[8] * m[5] * m[15]
            + m[8] * m[7] * m[13]
            + m[12] * m[5] * m[11]
            - m[12] * m[7] * m[9];
        inv[12] = -m[4] * m[9] * m[14] + m[4] * m[10] * m[13] + m[8] * m[5] * m[14]
            - m[8] * m[6] * m[13]
            - m[12] * m[5] * m[10]
            + m[12] * m[6] * m[9];
        inv[1] = -m[1] * m[10] * m[15] + m[1] * m[11] * m[14] + m[9] * m[2] * m[15]
            - m[9] * m[3] * m[14]
            - m[13] * m[2] * m[11]
            + m[13] * m[3] * m[10];
        inv[5] = m[0] * m[10] * m[15] - m[0] * m[11] * m[14] - m[8] * m[2] * m[15]
            + m[8] * m[3] * m[14]
            + m[12] * m[2] * m[11]
            - m[12] * m[3] * m[10];
        inv[9] = -m[0] * m[9] * m[15] + m[0] * m[11] * m[13] + m[8] * m[1] * m[15]
            - m[8] * m[3] * m[13]
            - m[12] * m[1] * m[11]
            + m[12] * m[3] * m[9];
        inv[13] = m[0] * m[9] * m[14] - m[0] * m[10] * m[13] - m[8] * m[1] * m[14]
            + m[8] * m[2] * m[13]
            + m[12] * m[1] * m[10]
            - m[12] * m[2] * m[9];
        inv[2] = m[1] * m[6] * m[15] - m[1] * m[7] * m[14] - m[5] * m[2] * m[15]
            + m[5] * m[3] * m[14]
            + m[13] * m[2] * m[7]
            - m[13] * m[3] * m[6];
        inv[6] = -m[0] * m[6] * m[15] + m[0] * m[7] * m[14] + m[4] * m[2] * m[15]
            - m[4] * m[3] * m[14]
            - m[12] * m[2] * m[7]
            + m[12] * m[3] * m[6];
        inv[10] = m[0] * m[5] * m[15] - m[0] * m[7] * m[13] - m[4] * m[1] * m[15]
            + m[4] * m[3] * m[13]
            + m[12] * m[1] * m[7]
            - m[12] * m[3] * m[5];
        inv[14] = -m[0] * m[5] * m[14] + m[0] * m[6] * m[13] + m[4] * m[1] * m[14]
            - m[4] * m[2] * m[13]
            - m[12] * m[1] * m[6]
            + m[12] * m[2] * m[5];
        inv[3] = -m[1] * m[6] * m[11] + m[1] * m[7] * m[10] + m[5] * m[2] * m[11]
            - m[5] * m[3] * m[10]
            - m[9] * m[2] * m[7]
            + m[9] * m[3] * m[6];
        inv[7] = m[0] * m[6] * m[11] - m[0] * m[7] * m[10] - m[4] * m[2] * m[11]
            + m[4] * m[3] * m[10]
            + m[8] * m[2] * m[7]
            - m[8] * m[3] * m[6];
        inv[11] = -m[0] * m[5] * m[11] + m[0] * m[7] * m[9] + m[4] * m[1] * m[11]
            - m[4] * m[3] * m[9]
            - m[8] * m[1] * m[7]
            + m[8] * m[3] * m[5];
        inv[15] = m[0] * m[5] * m[10] - m[0] * m[6] * m[9] - m[4] * m[1] * m[10]
            + m[4] * m[2] * m[9]
            + m[8] * m[1] * m[6]
            - m[8] * m[2] * m[5];

        let det = m[0] * inv[0] + m[1] * inv[4] + m[2] * inv[8] + m[3] * inv[12];
        if det == 0.0 {
            return None;
        }
        let cols = std::array::from_fn(|c| std::array::from_fn(|r| inv[c * 4 + r] / det));
        Some(Self { cols })
    }

    pub fn to_f32(self) -> [[f32; 4]; 4] {
        self.cols.map(|col| col.map(|v| v as f32))
    }
}

impl Mul for Mat4 {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        let mut cols = [[0.0; 4]; 4];
        for (c, col) in cols.iter_mut().enumerate() {
            for (r, value) in col.iter_mut().enumerate() {
                *value = (0..4).map(|k| self.cols[k][r] * o.cols[c][k]).sum();
            }
        }
        Self { cols }
    }
}

/// A unit vector within a few rounding errors of a world axis, as that axis;
/// any other as it is.
fn along_axis(v: Vec3) -> Vec3 {
    const ROUNDING: f64 = 8.0 * f64::EPSILON;
    let a = [v.x, v.y, v.z];
    if a.iter().filter(|x| x.abs() <= ROUNDING).count() != 2 {
        return v;
    }
    let [x, y, z] = a.map(|x| if x.abs() <= ROUNDING { 0.0 } else { x.signum() });
    Vec3::new(x, y, z)
}
