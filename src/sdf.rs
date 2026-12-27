//! 几何函数（SDF）语法树：三维 `Sdf` 与二维 `Sdf2`，以及精确 / 保守包围盒计算。
//!
//! 每个节点都代表一个带符号距离函数（Signed Distance Function）：
//! 点在实体内部为负、表面为 0、外部为正。集合运算对应距离场的 min / max，
//! 因此并、交、差、异或以及平滑过渡都可以闭式组合，不需要做网格布尔。

use crate::math::{Aabb, Aabb2, Axis, Vec2, Vec3};
use std::sync::Arc;

pub type SdfRef = Arc<Sdf>;
pub type Sdf2Ref = Arc<Sdf2>;

#[derive(Clone, Debug)]
pub enum Sdf {
    // ── 三维图元 ──
    Sphere(f32),
    Box(Vec3),
    RoundBox(Vec3, f32),
    Cylinder { r: f32, hh: f32 },
    Cone { r1: f32, r2: f32, hh: f32 },
    Torus { big: f32, small: f32 },
    Capsule { r: f32, hh: f32 },
    Ellipsoid(Vec3),

    // ── 二维轮廓生成三维 ──
    Extrude { profile: Sdf2Ref, hh: f32 },
    Revolve { profile: Sdf2Ref },

    // ── 集合运算 ──
    Union(Vec<SdfRef>),
    Diff(SdfRef, SdfRef),
    Intersect(SdfRef, SdfRef),
    Xor(SdfRef, SdfRef),
    SmoothUnion(SdfRef, SdfRef, f32),
    SmoothDiff(SdfRef, SdfRef, f32),
    SmoothIntersect(SdfRef, SdfRef, f32),

    // ── 变换 ──
    Move(SdfRef, Vec3),
    Rotate(SdfRef, Axis, f32),
    Scale(SdfRef, Vec3),
    /// 关于过原点的坐标平面做对称合并：p 折叠为 |p|。
    Mirror(SdfRef, Axis),

    // ── 重复 / 阵列 ──
    Array { child: SdfRef, n: u32, step: Vec3 },
    Grid { child: SdfRef, n: [u32; 3], step: Vec3 },
    Ring { child: SdfRef, n: u32 },

    // ── 修形 ──
    Offset(SdfRef, f32),
    Shell(SdfRef, f32),
    Twist(SdfRef, f32),
    Noise { child: SdfRef, amp: f32, freq: f32 },
}

#[derive(Clone, Debug)]
pub enum Sdf2 {
    Circle(f32),
    Rect(Vec2),
    RoundRect(Vec2, f32),
    Polygon(Vec<Vec2>),

    Union(Vec<Sdf2Ref>),
    Diff(Sdf2Ref, Sdf2Ref),
    Intersect(Sdf2Ref, Sdf2Ref),
    Xor(Sdf2Ref, Sdf2Ref),
    SmoothUnion(Sdf2Ref, Sdf2Ref, f32),
    SmoothDiff(Sdf2Ref, Sdf2Ref, f32),
    SmoothIntersect(Sdf2Ref, Sdf2Ref, f32),

    Move(Sdf2Ref, Vec2),
    Rotate(Sdf2Ref, f32),
    Scale(Sdf2Ref, Vec2),
    Mirror(Sdf2Ref, Axis),
    Ring(Sdf2Ref, u32),
    Array { child: Sdf2Ref, n: u32, step: Vec2 },
    Offset(Sdf2Ref, f32),
}

fn rotate_bbox(b: Aabb, axis: Axis, deg: f32) -> Aabb {
    if !b.is_valid() {
        return b;
    }
    let m = crate::math::Mat3::rotation(axis, deg);
    Aabb::from_points(b.corners().into_iter().map(|p| m.mul_vec(p)))
}

impl Sdf {
    pub fn bbox(&self) -> Aabb {
        match self {
            Sdf::Sphere(r) => Aabb::new(Vec3::splat(-*r), Vec3::splat(*r)),
            Sdf::Box(h) => Aabb::new(-*h, *h),
            Sdf::RoundBox(h, _) => Aabb::new(-*h, *h),
            Sdf::Cylinder { r, hh } => Aabb::new(Vec3::new(-*r, -*r, -*hh), Vec3::new(*r, *r, *hh)),
            Sdf::Cone { r1, r2, hh } => {
                let r = r1.max(*r2);
                Aabb::new(Vec3::new(-r, -r, -*hh), Vec3::new(r, r, *hh))
            }
            Sdf::Torus { big, small } => {
                let r = big + small;
                Aabb::new(Vec3::new(-r, -r, -*small), Vec3::new(r, r, *small))
            }
            Sdf::Capsule { r, hh } => {
                Aabb::new(Vec3::new(-*r, -*r, -*hh - *r), Vec3::new(*r, *r, *hh + *r))
            }
            Sdf::Ellipsoid(r) => Aabb::new(-*r, *r),
            Sdf::Extrude { profile, hh } => {
                let b = profile.bbox();
                if !b.is_valid() {
                    return Aabb::invalid();
                }
                Aabb::new(
                    Vec3::new(b.min.x, b.min.y, -*hh),
                    Vec3::new(b.max.x, b.max.y, *hh),
                )
            }
            Sdf::Revolve { profile } => {
                let b = profile.bbox();
                if !b.is_valid() {
                    return Aabb::invalid();
                }
                let r = b.min.x.abs().max(b.max.x.abs());
                Aabb::new(Vec3::new(-r, -r, b.min.y), Vec3::new(r, r, b.max.y))
            }
            Sdf::Union(list) => {
                let mut b = Aabb::invalid();
                for c in list {
                    b = b.union(&c.bbox());
                }
                b
            }
            Sdf::Diff(a, _) => a.bbox(),
            Sdf::Intersect(a, b) => a.bbox().intersection(&b.bbox()),
            Sdf::Xor(a, b) => a.bbox().union(&b.bbox()),
            Sdf::SmoothUnion(a, b, k) => a.bbox().union(&b.bbox()).expand(*k),
            Sdf::SmoothDiff(a, _, k) => a.bbox().expand(*k),
            Sdf::SmoothIntersect(a, b, k) => a.bbox().intersection(&b.bbox()).expand(*k),
            Sdf::Move(child, d) => {
                let b = child.bbox();
                if !b.is_valid() {
                    return b;
                }
                Aabb::new(b.min + *d, b.max + *d)
            }
            Sdf::Rotate(child, axis, deg) => rotate_bbox(child.bbox(), *axis, *deg),
            Sdf::Scale(child, s) => {
                let b = child.bbox();
                if !b.is_valid() {
                    return b;
                }
                let c = b.center();
                let half = b.size() * 0.5;
                let nc = Vec3::new(c.x * s.x, c.y * s.y, c.z * s.z);
                let nh = Vec3::new(half.x * s.x.abs(), half.y * s.y.abs(), half.z * s.z.abs());
                Aabb::from_center_half(nc, nh)
            }
            Sdf::Mirror(child, axis) => {
                let b = child.bbox();
                if !b.is_valid() {
                    return b;
                }
                let mut out = b;
                let e = b.min.component(*axis).abs().max(b.max.component(*axis).abs());
                out.min.set_component(*axis, -e);
                out.max.set_component(*axis, e);
                out
            }
            Sdf::Array { child, n, step } => {
                let mut b = child.bbox();
                if !b.is_valid() || *n <= 1 {
                    return b;
                }
                let half_n = (*n as f32 - 1.0) * 0.5;
                let e = step.abs() * half_n;
                b.min = b.min - e;
                b.max = b.max + e;
                b
            }
            Sdf::Grid { child, n, step } => {
                let mut b = child.bbox();
                if !b.is_valid() {
                    return b;
                }
                let e = Vec3::new(
                    (n[0].saturating_sub(1) as f32) * 0.5 * step.x.abs(),
                    (n[1].saturating_sub(1) as f32) * 0.5 * step.y.abs(),
                    (n[2].saturating_sub(1) as f32) * 0.5 * step.z.abs(),
                );
                b.min = b.min - e;
                b.max = b.max + e;
                b
            }
            Sdf::Ring { child, n } => {
                let b = child.bbox();
                if !b.is_valid() || *n <= 1 {
                    return b;
                }
                let mut rmax = 0.0f32;
                for p in b.corners() {
                    rmax = rmax.max((p.x * p.x + p.y * p.y).sqrt());
                }
                Aabb::new(Vec3::new(-rmax, -rmax, b.min.z), Vec3::new(rmax, rmax, b.max.z))
            }
            Sdf::Offset(child, d) => child.bbox().expand(*d),
            Sdf::Shell(child, _) => child.bbox(),
            Sdf::Twist(child, _) => {
                let b = child.bbox();
                if !b.is_valid() {
                    return b;
                }
                let mut rmax = 0.0f32;
                for p in b.corners() {
                    rmax = rmax.max((p.x * p.x + p.y * p.y).sqrt());
                }
                Aabb::new(Vec3::new(-rmax, -rmax, b.min.z), Vec3::new(rmax, rmax, b.max.z))
            }
            Sdf::Noise { child, amp, .. } => child.bbox().expand(*amp),
        }
    }
}

impl Sdf2 {
    pub fn bbox(&self) -> Aabb2 {
        match self {
            Sdf2::Circle(r) => Aabb2::new(Vec2::splat(-*r), Vec2::splat(*r)),
            Sdf2::Rect(h) => Aabb2::new(-*h, *h),
            Sdf2::RoundRect(h, _) => Aabb2::new(-*h, *h),
            Sdf2::Polygon(pts) => {
                let mut b = Aabb2::invalid();
                for p in pts {
                    if !b.is_valid() {
                        b = Aabb2::new(*p, *p);
                    } else {
                        b.min = b.min.min(*p);
                        b.max = b.max.max(*p);
                    }
                }
                b
            }
            Sdf2::Union(list) => {
                let mut b = Aabb2::invalid();
                for c in list {
                    b = b.union(&c.bbox());
                }
                b
            }
            Sdf2::Diff(a, _) => a.bbox(),
            Sdf2::Intersect(a, b) => a.bbox().intersection(&b.bbox()),
            Sdf2::Xor(a, b) => a.bbox().union(&b.bbox()),
            Sdf2::SmoothUnion(a, b, k) => a.bbox().union(&b.bbox()).expand(*k),
            Sdf2::SmoothDiff(a, _, k) => a.bbox().expand(*k),
            Sdf2::SmoothIntersect(a, b, k) => a.bbox().intersection(&b.bbox()).expand(*k),
            Sdf2::Move(child, d) => {
                let b = child.bbox();
                if !b.is_valid() {
                    return b;
                }
                Aabb2::new(b.min + *d, b.max + *d)
            }
            Sdf2::Rotate(child, deg) => child.bbox().rotated(*deg),
            Sdf2::Scale(child, s) => {
                let b = child.bbox();
                if !b.is_valid() {
                    return b;
                }
                let c = Vec2::new((b.min.x + b.max.x) * 0.5, (b.min.y + b.max.y) * 0.5);
                let hx = (b.max.x - b.min.x) * 0.5 * s.x.abs();
                let hy = (b.max.y - b.min.y) * 0.5 * s.y.abs();
                let nc = Vec2::new(c.x * s.x, c.y * s.y);
                Aabb2::new(Vec2::new(nc.x - hx, nc.y - hy), Vec2::new(nc.x + hx, nc.y + hy))
            }
            Sdf2::Mirror(child, axis) => {
                let b = child.bbox();
                if !b.is_valid() {
                    return b;
                }
                let mut out = b;
                match axis {
                    Axis::X => {
                        let e = b.min.x.abs().max(b.max.x.abs());
                        out.min.x = -e;
                        out.max.x = e;
                    }
                    Axis::Y => {
                        let e = b.min.y.abs().max(b.max.y.abs());
                        out.min.y = -e;
                        out.max.y = e;
                    }
                    Axis::Z => {}
                }
                out
            }
            Sdf2::Ring(child, n) => {
                let b = child.bbox();
                if !b.is_valid() || *n <= 1 {
                    return b;
                }
                let mut rmax = 0.0f32;
                for p in b.corners() {
                    rmax = rmax.max((p.x * p.x + p.y * p.y).sqrt());
                }
                Aabb2::new(Vec2::splat(-rmax), Vec2::splat(rmax))
            }
            Sdf2::Array { child, n, step } => {
                let mut b = child.bbox();
                if !b.is_valid() || *n <= 1 {
                    return b;
                }
                let e = step.abs() * ((*n as f32 - 1.0) * 0.5);
                b.min = b.min - e;
                b.max = b.max + e;
                b
            }
            Sdf2::Offset(child, d) => child.bbox().expand(*d),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bbox_union_and_translate() {
        let a = Arc::new(Sdf::Sphere(1.0));
        let b = Arc::new(Sdf::Move(Arc::new(Sdf::Box(Vec3::splat(0.5))), Vec3::new(3.0, 0.0, 0.0)));
        let u = Sdf::Union(vec![a, b]);
        let bb = u.bbox();
        assert!((bb.min.x + 1.0).abs() < 1e-6);
        assert!((bb.max.x - 3.5).abs() < 1e-6);
    }

    #[test]
    fn bbox_ring_expands_radius() {
        let tooth = Arc::new(Sdf::Move(
            Arc::new(Sdf::Box(Vec3::new(0.5, 0.2, 0.2))),
            Vec3::new(2.0, 0.0, 0.0),
        ));
        let r = Sdf::Ring { child: tooth, n: 6 };
        let bb = r.bbox();
        // 保守包围盒：按最远角点半径 sqrt(2.5² + 0.2²) ≈ 2.508 包住整圈
        assert!(bb.max.x >= 2.5 - 1e-6 && bb.max.x < 2.6, "max.x = {}", bb.max.x);
        assert!((bb.min.x + bb.max.x).abs() < 1e-6);
    }
}