//! 轻量线性代数：Vec2 / Vec3 / Mat3 与二维、三维包围盒。
//! 全部为 Copy 小类型，避免在逐点求值的热路径上产生任何分配。

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub};

/// 坐标轴（旋转、镜像等操作共用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        }
    }
}

// ── Vec2 ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Vec2 = Vec2 { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub const fn splat(v: f32) -> Self {
        Self { x: v, y: v }
    }

    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn abs(self) -> Self {
        Self::new(self.x.abs(), self.y.abs())
    }

    pub fn max_zero(self) -> Self {
        Self::new(self.x.max(0.0), self.y.max(0.0))
    }

    pub fn min(self, o: Self) -> Self {
        Self::new(self.x.min(o.x), self.y.min(o.y))
    }

    pub fn max(self, o: Self) -> Self {
        Self::new(self.x.max(o.x), self.y.max(o.y))
    }
}

impl Add for Vec2 {
    type Output = Vec2;
    fn add(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x - o.x, self.y - o.y)
    }
}

impl Mul<f32> for Vec2 {
    type Output = Vec2;
    fn mul(self, s: f32) -> Vec2 {
        Vec2::new(self.x * s, self.y * s)
    }
}

impl Div<f32> for Vec2 {
    type Output = Vec2;
    fn div(self, s: f32) -> Vec2 {
        Vec2::new(self.x / s, self.y / s)
    }
}

impl Neg for Vec2 {
    type Output = Vec2;
    fn neg(self) -> Vec2 {
        Vec2::new(-self.x, -self.y)
    }
}

// ── Vec3 ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    pub const ONE: Vec3 = Vec3 { x: 1.0, y: 1.0, z: 1.0 };

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub const fn splat(v: f32) -> Self {
        Self { x: v, y: v, z: v }
    }

    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn length_sq(self) -> f32 {
        self.dot(self)
    }

    pub fn abs(self) -> Self {
        Self::new(self.x.abs(), self.y.abs(), self.z.abs())
    }

    pub fn min(self, o: Self) -> Self {
        Self::new(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }

    pub fn max(self, o: Self) -> Self {
        Self::new(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }

    pub fn max_zero(self) -> Self {
        Self::new(self.x.max(0.0), self.y.max(0.0), self.z.max(0.0))
    }

    pub fn normalized(self) -> Self {
        let len = self.length();
        if len > 1e-12 { self / len } else { Self::ZERO }
    }

    pub fn normalized_or(self, fallback: Self) -> Self {
        let len = self.length();
        if len > 1e-12 { self / len } else { fallback }
    }

    pub fn component(self, axis: Axis) -> f32 {
        match axis {
            Axis::X => self.x,
            Axis::Y => self.y,
            Axis::Z => self.z,
        }
    }

    pub fn set_component(&mut self, axis: Axis, v: f32) {
        match axis {
            Axis::X => self.x = v,
            Axis::Y => self.y = v,
            Axis::Z => self.z = v,
        }
    }

    pub fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl AddAssign for Vec3 {
    fn add_assign(&mut self, o: Vec3) {
        self.x += o.x;
        self.y += o.y;
        self.z += o.z;
    }
}

impl Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Vec3;
    fn mul(self, s: f32) -> Vec3 {
        Vec3::new(self.x * s, self.y * s, self.z * s)
    }
}

impl Mul<Vec3> for f32 {
    type Output = Vec3;
    fn mul(self, v: Vec3) -> Vec3 {
        v * self
    }
}

impl Div<f32> for Vec3 {
    type Output = Vec3;
    fn div(self, s: f32) -> Vec3 {
        Vec3::new(self.x / s, self.y / s, self.z / s)
    }
}

impl Neg for Vec3 {
    type Output = Vec3;
    fn neg(self) -> Vec3 {
        Vec3::new(-self.x, -self.y, -self.z)
    }
}

// ── Mat3（行主序）────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat3 {
    pub rows: [Vec3; 3],
}

impl Mat3 {
    pub const IDENTITY: Mat3 = Mat3 {
        rows: [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ],
    };

    pub fn diagonal(x: f32, y: f32, z: f32) -> Self {
        Self {
            rows: [
                Vec3::new(x, 0.0, 0.0),
                Vec3::new(0.0, y, 0.0),
                Vec3::new(0.0, 0.0, z),
            ],
        }
    }

    /// 绕坐标轴旋转 `deg` 度（右手定则，角度制）。
    pub fn rotation(axis: Axis, deg: f32) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        match axis {
            Axis::X => Self {
                rows: [
                    Vec3::new(1.0, 0.0, 0.0),
                    Vec3::new(0.0, c, -s),
                    Vec3::new(0.0, s, c),
                ],
            },
            Axis::Y => Self {
                rows: [
                    Vec3::new(c, 0.0, s),
                    Vec3::new(0.0, 1.0, 0.0),
                    Vec3::new(-s, 0.0, c),
                ],
            },
            Axis::Z => Self {
                rows: [
                    Vec3::new(c, -s, 0.0),
                    Vec3::new(s, c, 0.0),
                    Vec3::new(0.0, 0.0, 1.0),
                ],
            },
        }
    }

    pub fn transpose(self) -> Self {
        let r = self.rows;
        Self {
            rows: [
                Vec3::new(r[0].x, r[1].x, r[2].x),
                Vec3::new(r[0].y, r[1].y, r[2].y),
                Vec3::new(r[0].z, r[1].z, r[2].z),
            ],
        }
    }

    pub fn mul_vec(self, v: Vec3) -> Vec3 {
        Vec3::new(
            self.rows[0].dot(v),
            self.rows[1].dot(v),
            self.rows[2].dot(v),
        )
    }
}

// ── Aabb（三维包围盒）───────────────────────────────────────────────────

/// 三维轴对齐包围盒。空盒用 `min > max` 表示。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub const fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    pub fn invalid() -> Self {
        Self {
            min: Vec3::splat(f32::INFINITY),
            max: Vec3::splat(f32::NEG_INFINITY),
        }
    }

    pub fn from_center_half(center: Vec3, half: Vec3) -> Self {
        Self::new(center - half, center + half)
    }

    pub fn is_valid(&self) -> bool {
        self.min.x <= self.max.x
            && self.min.y <= self.max.y
            && self.min.z <= self.max.z
            && self.min.x.is_finite()
            && self.min.y.is_finite()
            && self.min.z.is_finite()
            && self.max.x.is_finite()
            && self.max.y.is_finite()
            && self.max.z.is_finite()
    }

    pub fn union(&self, o: &Aabb) -> Aabb {
        if !self.is_valid() {
            return *o;
        }
        if !o.is_valid() {
            return *self;
        }
        Aabb::new(self.min.min(o.min), self.max.max(o.max))
    }

    pub fn intersection(&self, o: &Aabb) -> Aabb {
        if !self.is_valid() || !o.is_valid() {
            return Aabb::invalid();
        }
        Aabb::new(self.min.max(o.min), self.max.min(o.max))
    }

    /// 各方向向外扩张 `d`（`d` 为负则收缩）。
    pub fn expand(&self, d: f32) -> Aabb {
        if !self.is_valid() {
            return *self;
        }
        Aabb::new(self.min - Vec3::splat(d), self.max + Vec3::splat(d))
    }

    pub fn size(&self) -> Vec3 {
        self.max - self.min
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    pub fn max_extent(&self) -> f32 {
        let s = self.size();
        s.x.max(s.y).max(s.z)
    }

    pub fn corners(&self) -> [Vec3; 8] {
        [
            Vec3::new(self.min.x, self.min.y, self.min.z),
            Vec3::new(self.max.x, self.min.y, self.min.z),
            Vec3::new(self.min.x, self.max.y, self.min.z),
            Vec3::new(self.max.x, self.max.y, self.min.z),
            Vec3::new(self.min.x, self.min.y, self.max.z),
            Vec3::new(self.max.x, self.min.y, self.max.z),
            Vec3::new(self.min.x, self.max.y, self.max.z),
            Vec3::new(self.max.x, self.max.y, self.max.z),
        ]
    }

    /// 取经过若干点变换后的包围盒（用于旋转后的保守包围盒）。
    pub fn from_points(points: impl IntoIterator<Item = Vec3>) -> Aabb {
        let mut b = Aabb::invalid();
        for p in points {
            if !b.is_valid() {
                b = Aabb::new(p, p);
            } else {
                b.min = b.min.min(p);
                b.max = b.max.max(p);
            }
        }
        b
    }

    pub fn include_point(&mut self, p: Vec3) {
        if !self.is_valid() {
            *self = Aabb::new(p, p);
        } else {
            self.min = self.min.min(p);
            self.max = self.max.max(p);
        }
    }
}

// ── Aabb2（二维包围盒）──────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb2 {
    pub min: Vec2,
    pub max: Vec2,
}

impl Aabb2 {
    pub const fn new(min: Vec2, max: Vec2) -> Self {
        Self { min, max }
    }

    pub fn invalid() -> Self {
        Self {
            min: Vec2::splat(f32::INFINITY),
            max: Vec2::splat(f32::NEG_INFINITY),
        }
    }

    pub fn is_valid(&self) -> bool {
        self.min.x <= self.max.x
            && self.min.y <= self.max.y
            && self.min.x.is_finite()
            && self.min.y.is_finite()
            && self.max.x.is_finite()
            && self.max.y.is_finite()
    }

    pub fn union(&self, o: &Aabb2) -> Aabb2 {
        if !self.is_valid() {
            return *o;
        }
        if !o.is_valid() {
            return *self;
        }
        Aabb2::new(self.min.min(o.min), self.max.max(o.max))
    }

    pub fn intersection(&self, o: &Aabb2) -> Aabb2 {
        if !self.is_valid() || !o.is_valid() {
            return Aabb2::invalid();
        }
        Aabb2::new(self.min.max(o.min), self.max.min(o.max))
    }

    pub fn expand(&self, d: f32) -> Aabb2 {
        if !self.is_valid() {
            return *self;
        }
        Aabb2::new(self.min - Vec2::splat(d), self.max + Vec2::splat(d))
    }

    pub fn corners(&self) -> [Vec2; 4] {
        [
            Vec2::new(self.min.x, self.min.y),
            Vec2::new(self.max.x, self.min.y),
            Vec2::new(self.max.x, self.max.y),
            Vec2::new(self.min.x, self.max.y),
        ]
    }

    pub fn rotated(&self, deg: f32) -> Aabb2 {
        if !self.is_valid() {
            return *self;
        }
        let (s, c) = deg.to_radians().sin_cos();
        let mut b = Aabb2::invalid();
        for p in self.corners() {
            let q = Vec2::new(p.x * c - p.y * s, p.x * s + p.y * c);
            if !b.is_valid() {
                b = Aabb2::new(q, q);
            } else {
                b.min = b.min.min(q);
                b.max = b.max.max(q);
            }
        }
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_z_90_maps_x_to_y() {
        let r = Mat3::rotation(Axis::Z, 90.0);
        let v = r.mul_vec(Vec3::new(1.0, 0.0, 0.0));
        assert!((v.x).abs() < 1e-6 && (v.y - 1.0).abs() < 1e-6);
    }

    #[test]
    fn rotation_x_90_maps_y_to_z() {
        let r = Mat3::rotation(Axis::X, 90.0);
        let v = r.mul_vec(Vec3::new(0.0, 1.0, 0.0));
        assert!(v.z > 0.999);
    }

    #[test]
    fn aabb_invalid_union_identity() {
        let b = Aabb::new(Vec3::ZERO, Vec3::ONE);
        assert_eq!(Aabb::invalid().union(&b), b);
        assert_eq!(b.union(&Aabb::invalid()), b);
        assert!(!b.intersection(&Aabb::new(Vec3::splat(2.0), Vec3::splat(3.0))).is_valid());
    }
}