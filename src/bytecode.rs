//! 把 SDF 语法树编译为线性字节码，并提供高性能、零分配的逐点求值。
//!
//! 编译后的指令在固定大小的栈上执行：
//! - `vals` 存放距离值（集合运算 / 修形指令在此栈上操作）；
//! - `pts` 存放变换前的查询点（`Enter*` 修改当前点，`Exit` 恢复）。
//!
//! 这样 16M 次采样只需要对 `CompiledSdf` 的只读引用，可安全地被 rayon 并行调用。

use crate::math::{Aabb, Axis, Mat3, Vec2, Vec3};
use crate::sdf::{Sdf, Sdf2};
use std::sync::Arc;

pub const MAX_STACK: usize = 512;
pub const MAX_POINTS: usize = 128;

#[derive(Clone, Copy, Debug)]
pub enum Instr {
    // 三维图元
    Sphere(f32),
    Box(Vec3),
    RoundBox(Vec3, f32),
    Cylinder(f32, f32),
    Cone(f32, f32, f32),
    Torus(f32, f32),
    Capsule(f32, f32),
    Ellipsoid(Vec3),

    // 二维图元（读取当前点的 x / y）
    Circle2(f32),
    Rect2(Vec2),
    RoundRect2(Vec2, f32),
    Poly2(u32),

    /// 用当前点的 z 把二维距离拉伸成三维（`hh` 为半高）。
    Extrude(f32),

    // 域变换（进入时保存当前点，Exit 恢复）
    EnterAffine {
        m: Mat3,
        t: Vec3,
        ds: f32,
    },
    EnterMirror(u8),
    /// 周期重复：`n` 为各轴上的副本数（各轴以原点为中心对称排布），`step` 为间距。
    EnterRepeat {
        n: Vec3,
        step: Vec3,
    },
    EnterRing {
        n: f32,
    },
    EnterRevolve,
    EnterTwist {
        k: f32,
    },
    /// 恢复坐标点，并把子表达式的距离乘上 `ds`（缩放补偿）。
    Exit(f32),

    // 值运算（在距离栈上操作）
    Union,
    Diff,
    Intersect,
    Xor,
    SmoothUnion(f32),
    SmoothDiff(f32),
    SmoothIntersect(f32),
    Offset(f32),
    Shell(f32),
    Noise {
        amp: f32,
        freq: f32,
    },
}

#[derive(Clone, Debug)]
pub struct CompiledSdf {
    pub code: Vec<Instr>,
    pub polys: Vec<Vec<Vec2>>,
    pub bbox: Aabb,
}

#[inline]
pub fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 1e-9 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

#[inline]
pub fn smax(a: f32, b: f32, k: f32) -> f32 {
    -smin(-a, -b, k)
}

#[inline]
fn sd_polygon(px: f32, py: f32, verts: &[Vec2]) -> f32 {
    let n = verts.len();
    if n < 3 {
        return f32::INFINITY;
    }
    let mut d = {
        let dx = px - verts[0].x;
        let dy = py - verts[0].y;
        dx * dx + dy * dy
    };
    let mut s = 1.0f32;
    let mut j = n - 1;
    for i in 0..n {
        let vi = verts[i];
        let vj = verts[j];
        let ex = vj.x - vi.x;
        let ey = vj.y - vi.y;
        let wx = px - vi.x;
        let wy = py - vi.y;
        let t = ((wx * ex + wy * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
        let bx = wx - ex * t;
        let by = wy - ey * t;
        d = d.min(bx * bx + by * by);
        let c1 = py >= vi.y;
        let c2 = py < vj.y;
        let c3 = ex * wy > ey * wx;
        if (c1 && c2 && c3) || (!c1 && !c2 && !c3) {
            s = -s;
        }
        j = i;
    }
    s * d.sqrt()
}

#[inline]
fn hash3(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32)
        .wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 16_777_216.0
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// 三维值噪声，输出范围约 [-1, 1]。
#[inline]
fn noise3(p: Vec3) -> f32 {
    let fx0 = p.x.floor();
    let fy0 = p.y.floor();
    let fz0 = p.z.floor();
    let fx = p.x - fx0;
    let fy = p.y - fy0;
    let fz = p.z - fz0;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let ix = fx0 as i32;
    let iy = fy0 as i32;
    let iz = fz0 as i32;
    let c000 = hash3(ix, iy, iz);
    let c100 = hash3(ix + 1, iy, iz);
    let c010 = hash3(ix, iy + 1, iz);
    let c110 = hash3(ix + 1, iy + 1, iz);
    let c001 = hash3(ix, iy, iz + 1);
    let c101 = hash3(ix + 1, iy, iz + 1);
    let c011 = hash3(ix, iy + 1, iz + 1);
    let c111 = hash3(ix + 1, iy + 1, iz + 1);
    let x00 = lerp(c000, c100, ux);
    let x10 = lerp(c010, c110, ux);
    let x01 = lerp(c001, c101, ux);
    let x11 = lerp(c011, c111, ux);
    let y0 = lerp(x00, x10, uy);
    let y1 = lerp(x01, x11, uy);
    let v = lerp(y0, y1, uz);
    v * 2.0 - 1.0
}

impl CompiledSdf {
    pub fn instruction_count(&self) -> usize {
        self.code.len()
    }

    /// 逐点求值（核心热路径）。
    pub fn eval(&self, p: Vec3) -> f32 {
        let mut vals = [0.0f32; MAX_STACK];
        let mut pts = [Vec3::ZERO; MAX_POINTS];
        let mut sp = 0usize;
        let mut np = 0usize;
        let mut cur = p;

        for ins in &self.code {
            match *ins {
                Instr::Sphere(r) => {
                    vals[sp] = cur.x.hypot(cur.y).hypot(cur.z) - r;
                    sp += 1;
                }
                Instr::Box(b) => {
                    let qx = cur.x.abs() - b.x;
                    let qy = cur.y.abs() - b.y;
                    let qz = cur.z.abs() - b.z;
                    let ox = qx.max(0.0);
                    let oy = qy.max(0.0);
                    let oz = qz.max(0.0);
                    vals[sp] = ox.hypot(oy).hypot(oz) + qx.max(qy.max(qz)).min(0.0);
                    sp += 1;
                }
                Instr::RoundBox(b, r) => {
                    let qx = cur.x.abs() - (b.x - r);
                    let qy = cur.y.abs() - (b.y - r);
                    let qz = cur.z.abs() - (b.z - r);
                    let ox = qx.max(0.0);
                    let oy = qy.max(0.0);
                    let oz = qz.max(0.0);
                    vals[sp] = ox.hypot(oy).hypot(oz) + qx.max(qy.max(qz)).min(0.0) - r;
                    sp += 1;
                }
                Instr::Cylinder(r, hh) => {
                    let dx = cur.x.hypot(cur.y) - r;
                    let dy = cur.z.abs() - hh;
                    vals[sp] = dx.max(dy).min(0.0) + dx.max(0.0).hypot(dy.max(0.0));
                    sp += 1;
                }
                Instr::Cone(r1, r2, hh) => {
                    let qx = cur.x.hypot(cur.y);
                    let qy = cur.z;
                    let k1x = r2;
                    let k1y = hh;
                    let k2x = r2 - r1;
                    let k2y = 2.0 * hh;
                    let cax = qx - qx.min(if qy < 0.0 { r1 } else { r2 });
                    let cay = qy.abs() - hh;
                    let k2d = k2x * k2x + k2y * k2y;
                    let t = (((k1x - qx) * k2x + (k1y - qy) * k2y) / k2d).clamp(0.0, 1.0);
                    let cbx = qx - k1x + k2x * t;
                    let cby = qy - k1y + k2y * t;
                    let s = if cbx < 0.0 && cay < 0.0 { -1.0 } else { 1.0 };
                    let da = cax * cax + cay * cay;
                    let db = cbx * cbx + cby * cby;
                    vals[sp] = s * da.min(db).sqrt();
                    sp += 1;
                }
                Instr::Torus(big, small) => {
                    let a = cur.x.hypot(cur.y) - big;
                    vals[sp] = a.hypot(cur.z) - small;
                    sp += 1;
                }
                Instr::Capsule(r, hh) => {
                    let z = cur.z - cur.z.clamp(-hh, hh);
                    vals[sp] = cur.x.hypot(cur.y).hypot(z) - r;
                    sp += 1;
                }
                Instr::Ellipsoid(rad) => {
                    let k0 = (cur.x / rad.x).hypot(cur.y / rad.y).hypot(cur.z / rad.z);
                    let k1 = (cur.x / (rad.x * rad.x))
                        .hypot(cur.y / (rad.y * rad.y))
                        .hypot(cur.z / (rad.z * rad.z));
                    vals[sp] = if k1 < 1e-12 {
                        -rad.x.min(rad.y).min(rad.z)
                    } else {
                        k0 * (k0 - 1.0) / k1
                    };
                    sp += 1;
                }
                Instr::Circle2(r) => {
                    vals[sp] = cur.x.hypot(cur.y) - r;
                    sp += 1;
                }
                Instr::Rect2(h) => {
                    let dx = cur.x.abs() - h.x;
                    let dy = cur.y.abs() - h.y;
                    vals[sp] = dx.max(dy).min(0.0) + dx.max(0.0).hypot(dy.max(0.0));
                    sp += 1;
                }
                Instr::RoundRect2(h, r) => {
                    let dx = cur.x.abs() - (h.x - r);
                    let dy = cur.y.abs() - (h.y - r);
                    vals[sp] = dx.max(dy).min(0.0) + dx.max(0.0).hypot(dy.max(0.0)) - r;
                    sp += 1;
                }
                Instr::Poly2(idx) => {
                    vals[sp] = sd_polygon(cur.x, cur.y, &self.polys[idx as usize]);
                    sp += 1;
                }
                Instr::Extrude(hh) => {
                    let d2 = vals[sp - 1];
                    let wx = d2;
                    let wy = cur.z.abs() - hh;
                    vals[sp - 1] = wx.max(wy).min(0.0) + wx.max(0.0).hypot(wy.max(0.0));
                }
                Instr::EnterAffine { m, t, .. } => {
                    pts[np] = cur;
                    np += 1;
                    cur = m.mul_vec(cur - t);
                }
                Instr::EnterMirror(axis) => {
                    pts[np] = cur;
                    np += 1;
                    match axis {
                        0 => cur.x = cur.x.abs(),
                        1 => cur.y = cur.y.abs(),
                        _ => cur.z = cur.z.abs(),
                    }
                }
                Instr::EnterRepeat { n, step } => {
                    pts[np] = cur;
                    np += 1;
                    // 副本位于 (i - (n-1)/2) * step，i = 0..n-1；把查询点折到最近的副本上
                    if n.x > 1.0 && step.x != 0.0 {
                        let c = (n.x - 1.0) * 0.5;
                        let i = (cur.x / step.x + c).round().clamp(0.0, n.x - 1.0);
                        cur.x -= (i - c) * step.x;
                    }
                    if n.y > 1.0 && step.y != 0.0 {
                        let c = (n.y - 1.0) * 0.5;
                        let i = (cur.y / step.y + c).round().clamp(0.0, n.y - 1.0);
                        cur.y -= (i - c) * step.y;
                    }
                    if n.z > 1.0 && step.z != 0.0 {
                        let c = (n.z - 1.0) * 0.5;
                        let i = (cur.z / step.z + c).round().clamp(0.0, n.z - 1.0);
                        cur.z -= (i - c) * step.z;
                    }
                }
                Instr::EnterRing { n } => {
                    pts[np] = cur;
                    np += 1;
                    if n > 1.0 {
                        let sector = std::f32::consts::TAU / n;
                        let theta = cur.y.atan2(cur.x);
                        let a = (theta / sector).round() * sector;
                        let (sa, ca) = a.sin_cos();
                        let x = cur.x * ca + cur.y * sa;
                        let y = -cur.x * sa + cur.y * ca;
                        cur.x = x;
                        cur.y = y;
                    }
                }
                Instr::EnterRevolve => {
                    pts[np] = cur;
                    np += 1;
                    let rho = cur.x.hypot(cur.y);
                    cur = Vec3::new(rho, cur.z, 0.0);
                }
                Instr::EnterTwist { k } => {
                    pts[np] = cur;
                    np += 1;
                    if k != 0.0 {
                        let rad = (-k * cur.z).to_radians();
                        let (sa, ca) = rad.sin_cos();
                        let x = cur.x * ca - cur.y * sa;
                        let y = cur.x * sa + cur.y * ca;
                        cur.x = x;
                        cur.y = y;
                    }
                }
                Instr::Exit(ds) => {
                    np -= 1;
                    cur = pts[np];
                    vals[sp - 1] *= ds;
                }
                Instr::Union => {
                    let b = vals[sp - 1];
                    sp -= 1;
                    vals[sp - 1] = vals[sp - 1].min(b);
                }
                Instr::Diff => {
                    let b = vals[sp - 1];
                    sp -= 1;
                    vals[sp - 1] = vals[sp - 1].max(-b);
                }
                Instr::Intersect => {
                    let b = vals[sp - 1];
                    sp -= 1;
                    vals[sp - 1] = vals[sp - 1].max(b);
                }
                Instr::Xor => {
                    let b = vals[sp - 1];
                    sp -= 1;
                    let a = vals[sp - 1];
                    vals[sp - 1] = a.min(b).max(-a.max(b));
                }
                Instr::SmoothUnion(k) => {
                    let b = vals[sp - 1];
                    sp -= 1;
                    vals[sp - 1] = smin(vals[sp - 1], b, k);
                }
                Instr::SmoothDiff(k) => {
                    let b = vals[sp - 1];
                    sp -= 1;
                    vals[sp - 1] = smax(vals[sp - 1], -b, k);
                }
                Instr::SmoothIntersect(k) => {
                    let b = vals[sp - 1];
                    sp -= 1;
                    vals[sp - 1] = smax(vals[sp - 1], b, k);
                }
                Instr::Offset(d) => {
                    vals[sp - 1] -= d;
                }
                Instr::Shell(t) => {
                    let f = vals[sp - 1];
                    vals[sp - 1] = f.max(-(f + t));
                }
                Instr::Noise { amp, freq } => {
                    vals[sp - 1] += amp * noise3(cur * freq);
                }
            }
        }
        vals[0]
    }

    /// 中心差分法线（通过四元四面体技巧，只需 4 次额外求值）。
    pub fn normal(&self, p: Vec3, eps: f32) -> Vec3 {
        const K: [Vec3; 4] = [
            Vec3::new(1.0, -1.0, -1.0),
            Vec3::new(-1.0, -1.0, 1.0),
            Vec3::new(-1.0, 1.0, -1.0),
            Vec3::new(1.0, 1.0, 1.0),
        ];
        let mut n = Vec3::ZERO;
        for k in K {
            n += k * self.eval(p + k * eps);
        }
        n.normalized_or(Vec3::new(0.0, 0.0, 1.0))
    }
}

// ── 编译 ────────────────────────────────────────────────────────────────

pub fn compile(root: &Arc<Sdf>) -> Result<CompiledSdf, String> {
    let mut b = Builder {
        code: Vec::new(),
        polys: Vec::new(),
        sp: 0,
        pp: 0,
    };
    b.compile_sdf(root)?;
    if b.sp != 1 {
        return Err("内部错误：距离场栈深度异常".into());
    }
    if b.pp != 0 {
        return Err("内部错误：变换栈未配平".into());
    }
    Ok(CompiledSdf {
        code: b.code,
        polys: b.polys,
        bbox: root.bbox(),
    })
}

struct Builder {
    code: Vec<Instr>,
    polys: Vec<Vec<Vec2>>,
    sp: usize,
    pp: usize,
}

impl Builder {
    fn push_val(&mut self) -> Result<(), String> {
        self.sp += 1;
        if self.sp > MAX_STACK {
            return Err("模型表达式过于复杂（组合层级超过 512 层）".into());
        }
        Ok(())
    }

    fn reduce(&mut self) -> Result<(), String> {
        if self.sp < 2 {
            return Err("内部错误：距离场栈下溢".into());
        }
        self.sp -= 1;
        Ok(())
    }

    fn enter(&mut self, ins: Instr) -> Result<(), String> {
        self.code.push(ins);
        self.pp += 1;
        if self.pp > MAX_POINTS {
            return Err("模型变换嵌套层数过多（超过 128 层）".into());
        }
        Ok(())
    }

    fn exit(&mut self, ds: f32) {
        self.code.push(Instr::Exit(ds));
        self.pp -= 1;
    }

    fn compile_sdf(&mut self, s: &Sdf) -> Result<(), String> {
        match s {
            Sdf::Sphere(r) => {
                self.code.push(Instr::Sphere(*r));
                self.push_val()?;
            }
            Sdf::Box(h) => {
                self.code.push(Instr::Box(*h));
                self.push_val()?;
            }
            Sdf::RoundBox(h, r) => {
                self.code.push(Instr::RoundBox(*h, *r));
                self.push_val()?;
            }
            Sdf::Cylinder { r, hh } => {
                self.code.push(Instr::Cylinder(*r, *hh));
                self.push_val()?;
            }
            Sdf::Cone { r1, r2, hh } => {
                self.code.push(Instr::Cone(*r1, *r2, *hh));
                self.push_val()?;
            }
            Sdf::Torus { big, small } => {
                self.code.push(Instr::Torus(*big, *small));
                self.push_val()?;
            }
            Sdf::Capsule { r, hh } => {
                self.code.push(Instr::Capsule(*r, *hh));
                self.push_val()?;
            }
            Sdf::Ellipsoid(r) => {
                self.code.push(Instr::Ellipsoid(*r));
                self.push_val()?;
            }
            Sdf::Extrude { profile, hh } => {
                self.compile_sdf2(profile)?;
                self.code.push(Instr::Extrude(*hh));
            }
            Sdf::Revolve { profile } => {
                self.enter(Instr::EnterRevolve)?;
                self.compile_sdf2(profile)?;
                self.exit(1.0);
            }
            Sdf::Union(list) => {
                if list.is_empty() {
                    return Err("内部错误：空并集".into());
                }
                for (i, c) in list.iter().enumerate() {
                    self.compile_sdf(c)?;
                    if i > 0 {
                        self.code.push(Instr::Union);
                        self.reduce()?;
                    }
                }
            }
            Sdf::Diff(a, b) => {
                self.compile_sdf(a)?;
                self.compile_sdf(b)?;
                self.code.push(Instr::Diff);
                self.reduce()?;
            }
            Sdf::Intersect(a, b) => {
                self.compile_sdf(a)?;
                self.compile_sdf(b)?;
                self.code.push(Instr::Intersect);
                self.reduce()?;
            }
            Sdf::Xor(a, b) => {
                self.compile_sdf(a)?;
                self.compile_sdf(b)?;
                self.code.push(Instr::Xor);
                self.reduce()?;
            }
            Sdf::SmoothUnion(a, b, k) => {
                self.compile_sdf(a)?;
                self.compile_sdf(b)?;
                self.code.push(Instr::SmoothUnion(*k));
                self.reduce()?;
            }
            Sdf::SmoothDiff(a, b, k) => {
                self.compile_sdf(a)?;
                self.compile_sdf(b)?;
                self.code.push(Instr::SmoothDiff(*k));
                self.reduce()?;
            }
            Sdf::SmoothIntersect(a, b, k) => {
                self.compile_sdf(a)?;
                self.compile_sdf(b)?;
                self.code.push(Instr::SmoothIntersect(*k));
                self.reduce()?;
            }
            Sdf::Move(child, d) => {
                self.enter(Instr::EnterAffine {
                    m: Mat3::IDENTITY,
                    t: *d,
                    ds: 1.0,
                })?;
                self.compile_sdf(child)?;
                self.exit(1.0);
            }
            Sdf::Rotate(child, axis, deg) => {
                // 输出 = 正向旋转 deg；查询点需反向旋转 -deg
                self.enter(Instr::EnterAffine {
                    m: Mat3::rotation(*axis, -*deg),
                    t: Vec3::ZERO,
                    ds: 1.0,
                })?;
                self.compile_sdf(child)?;
                self.exit(1.0);
            }
            Sdf::Scale(child, s) => {
                if s.x.abs() < 1e-9 || s.y.abs() < 1e-9 || s.z.abs() < 1e-9 {
                    return Err("缩放系数不能为 0".into());
                }
                let ds = s.x.abs().min(s.y.abs()).min(s.z.abs());
                self.enter(Instr::EnterAffine {
                    m: Mat3::diagonal(1.0 / s.x, 1.0 / s.y, 1.0 / s.z),
                    t: Vec3::ZERO,
                    ds,
                })?;
                self.compile_sdf(child)?;
                self.exit(ds);
            }
            Sdf::Mirror(child, axis) => {
                self.enter(Instr::EnterMirror(axis.index() as u8))?;
                self.compile_sdf(child)?;
                self.exit(1.0);
            }
            Sdf::Array { child, n, step } => {
                let count = Vec3::new(
                    if step.x != 0.0 { *n as f32 } else { 1.0 },
                    if step.y != 0.0 { *n as f32 } else { 1.0 },
                    if step.z != 0.0 { *n as f32 } else { 1.0 },
                );
                if count.x > 1.0 || count.y > 1.0 || count.z > 1.0 {
                    self.enter(Instr::EnterRepeat {
                        n: count,
                        step: *step,
                    })?;
                    self.compile_sdf(child)?;
                    self.exit(1.0);
                } else {
                    self.compile_sdf(child)?;
                }
            }
            Sdf::Grid { child, n, step } => {
                let count = Vec3::new(
                    if n[0] > 1 && step.x != 0.0 { n[0] as f32 } else { 1.0 },
                    if n[1] > 1 && step.y != 0.0 { n[1] as f32 } else { 1.0 },
                    if n[2] > 1 && step.z != 0.0 { n[2] as f32 } else { 1.0 },
                );
                if count.x > 1.0 || count.y > 1.0 || count.z > 1.0 {
                    self.enter(Instr::EnterRepeat {
                        n: count,
                        step: *step,
                    })?;
                    self.compile_sdf(child)?;
                    self.exit(1.0);
                } else {
                    self.compile_sdf(child)?;
                }
            }
            Sdf::Ring { child, n } => {
                if *n > 1 {
                    self.enter(Instr::EnterRing { n: *n as f32 })?;
                    self.compile_sdf(child)?;
                    self.exit(1.0);
                } else {
                    self.compile_sdf(child)?;
                }
            }
            Sdf::Offset(child, d) => {
                self.compile_sdf(child)?;
                self.code.push(Instr::Offset(*d));
            }
            Sdf::Shell(child, t) => {
                self.compile_sdf(child)?;
                self.code.push(Instr::Shell(*t));
            }
            Sdf::Twist(child, k) => {
                if *k != 0.0 {
                    self.enter(Instr::EnterTwist { k: *k })?;
                    self.compile_sdf(child)?;
                    self.exit(1.0);
                } else {
                    self.compile_sdf(child)?;
                }
            }
            Sdf::Noise { child, amp, freq } => {
                self.compile_sdf(child)?;
                self.code.push(Instr::Noise {
                    amp: *amp,
                    freq: *freq,
                });
            }
        }
        Ok(())
    }

    fn compile_sdf2(&mut self, s: &Sdf2) -> Result<(), String> {
        match s {
            Sdf2::Circle(r) => {
                self.code.push(Instr::Circle2(*r));
                self.push_val()?;
            }
            Sdf2::Rect(h) => {
                self.code.push(Instr::Rect2(*h));
                self.push_val()?;
            }
            Sdf2::RoundRect(h, r) => {
                self.code.push(Instr::RoundRect2(*h, *r));
                self.push_val()?;
            }
            Sdf2::Polygon(pts) => {
                let idx = self.polys.len() as u32;
                self.polys.push(pts.clone());
                self.code.push(Instr::Poly2(idx));
                self.push_val()?;
            }
            Sdf2::Union(list) => {
                if list.is_empty() {
                    return Err("内部错误：空并集".into());
                }
                for (i, c) in list.iter().enumerate() {
                    self.compile_sdf2(c)?;
                    if i > 0 {
                        self.code.push(Instr::Union);
                        self.reduce()?;
                    }
                }
            }
            Sdf2::Diff(a, b) => {
                self.compile_sdf2(a)?;
                self.compile_sdf2(b)?;
                self.code.push(Instr::Diff);
                self.reduce()?;
            }
            Sdf2::Intersect(a, b) => {
                self.compile_sdf2(a)?;
                self.compile_sdf2(b)?;
                self.code.push(Instr::Intersect);
                self.reduce()?;
            }
            Sdf2::Xor(a, b) => {
                self.compile_sdf2(a)?;
                self.compile_sdf2(b)?;
                self.code.push(Instr::Xor);
                self.reduce()?;
            }
            Sdf2::SmoothUnion(a, b, k) => {
                self.compile_sdf2(a)?;
                self.compile_sdf2(b)?;
                self.code.push(Instr::SmoothUnion(*k));
                self.reduce()?;
            }
            Sdf2::SmoothDiff(a, b, k) => {
                self.compile_sdf2(a)?;
                self.compile_sdf2(b)?;
                self.code.push(Instr::SmoothDiff(*k));
                self.reduce()?;
            }
            Sdf2::SmoothIntersect(a, b, k) => {
                self.compile_sdf2(a)?;
                self.compile_sdf2(b)?;
                self.code.push(Instr::SmoothIntersect(*k));
                self.reduce()?;
            }
            Sdf2::Move(child, d) => {
                self.enter(Instr::EnterAffine {
                    m: Mat3::IDENTITY,
                    t: Vec3::new(d.x, d.y, 0.0),
                    ds: 1.0,
                })?;
                self.compile_sdf2(child)?;
                self.exit(1.0);
            }
            Sdf2::Rotate(child, deg) => {
                self.enter(Instr::EnterAffine {
                    m: Mat3::rotation(Axis::Z, -*deg),
                    t: Vec3::ZERO,
                    ds: 1.0,
                })?;
                self.compile_sdf2(child)?;
                self.exit(1.0);
            }
            Sdf2::Scale(child, s) => {
                if s.x.abs() < 1e-9 || s.y.abs() < 1e-9 {
                    return Err("缩放系数不能为 0".into());
                }
                let ds = s.x.abs().min(s.y.abs());
                self.enter(Instr::EnterAffine {
                    m: Mat3::diagonal(1.0 / s.x, 1.0 / s.y, 1.0),
                    t: Vec3::ZERO,
                    ds,
                })?;
                self.compile_sdf2(child)?;
                self.exit(ds);
            }
            Sdf2::Mirror(child, axis) => {
                self.enter(Instr::EnterMirror(axis.index() as u8))?;
                self.compile_sdf2(child)?;
                self.exit(1.0);
            }
            Sdf2::Ring(child, n) => {
                if *n > 1 {
                    self.enter(Instr::EnterRing { n: *n as f32 })?;
                    self.compile_sdf2(child)?;
                    self.exit(1.0);
                } else {
                    self.compile_sdf2(child)?;
                }
            }
            Sdf2::Array { child, n, step } => {
                let count = Vec3::new(
                    if step.x != 0.0 { *n as f32 } else { 1.0 },
                    if step.y != 0.0 { *n as f32 } else { 1.0 },
                    1.0,
                );
                if count.x > 1.0 || count.y > 1.0 {
                    self.enter(Instr::EnterRepeat {
                        n: count,
                        step: Vec3::new(step.x, step.y, 0.0),
                    })?;
                    self.compile_sdf2(child)?;
                    self.exit(1.0);
                } else {
                    self.compile_sdf2(child)?;
                }
            }
            Sdf2::Offset(child, d) => {
                self.compile_sdf2(child)?;
                self.code.push(Instr::Offset(*d));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdf::Sdf;

    fn eval(root: Sdf, p: Vec3) -> f32 {
        let c = compile(&Arc::new(root)).unwrap();
        c.eval(p)
    }

    #[test]
    fn sphere_distance() {
        let d = eval(Sdf::Sphere(2.0), Vec3::new(3.0, 0.0, 0.0));
        assert!((d - 1.0).abs() < 1e-5);
        let d = eval(Sdf::Sphere(2.0), Vec3::ZERO);
        assert!((d + 2.0).abs() < 1e-5);
    }

    #[test]
    fn box_distance() {
        let b = Sdf::Box(Vec3::new(1.0, 2.0, 3.0));
        assert!((eval(b.clone(), Vec3::new(2.0, 0.0, 0.0)) - 1.0).abs() < 1e-5);
        assert!((eval(b.clone(), Vec3::new(2.0, 3.0, 0.0)) - 2f32.sqrt()).abs() < 1e-5);
        assert!(eval(b, Vec3::new(0.5, 1.5, 2.5)) < 0.0);
    }

    #[test]
    fn booleans_and_transforms() {
        let root = Sdf::Diff(
            Arc::new(Sdf::Move(
                Arc::new(Sdf::Box(Vec3::splat(1.0))),
                Vec3::new(2.0, 0.0, 0.0),
            )),
            Arc::new(Sdf::Sphere(1.5)),
        );
        // 盒子中心（2,0,0）到球心距离 2 > 1.5，应留在实体内部
        assert!(eval(root.clone(), Vec3::new(2.0, 0.0, 0.0)) < 0.0);
        // 球心处被挖空
        assert!(eval(root, Vec3::ZERO) > 0.0);
    }

    #[test]
    fn rotation_direction() {
        // 把盒子移到 +X 再绕 Z 转 90° → 应该出现在 +Y
        let root = Sdf::Rotate(
            Arc::new(Sdf::Move(
                Arc::new(Sdf::Box(Vec3::new(0.5, 0.2, 0.2))),
                Vec3::new(2.0, 0.0, 0.0),
            )),
            Axis::Z,
            90.0,
        );
        assert!(eval(root.clone(), Vec3::new(0.0, 2.0, 0.0)) < 0.0);
        assert!(eval(root, Vec3::new(2.0, 0.0, 0.0)) > 0.0);
    }

    #[test]
    fn cone_sanity() {
        // 底半径 1（z=-1）、顶半径 0（z=+1）
        let c = Sdf::Cone {
            r1: 1.0,
            r2: 0.0,
            hh: 1.0,
        };
        assert!(eval(c.clone(), Vec3::new(0.0, 0.0, -0.9)) < 0.0);
        // z=0 处半径约 0.5；x=0.4 在内部，x=0.6 在外部
        assert!(eval(c.clone(), Vec3::new(0.4, 0.0, 0.0)) < 0.0);
        assert!(eval(c.clone(), Vec3::new(0.6, 0.0, 0.0)) > 0.0);
        assert!(eval(c.clone(), Vec3::new(0.0, 0.0, 1.2)) > 0.0);
        // 侧面近似精确距离：z=0 表面 x=0.5，x=0.6 处距离约 0.0894
        let d = eval(c, Vec3::new(0.6, 0.0, 0.0));
        assert!(d > 0.05 && d < 0.13, "cone distance {d}");
    }

    #[test]
    fn extrude_and_polygon() {
        let tri = Sdf2::Polygon(vec![
            Vec2::new(-1.0, -1.0),
            Vec2::new(1.0, -1.0),
            Vec2::new(0.0, 1.0),
        ]);
        let root = Sdf::Extrude {
            profile: Arc::new(tri),
            hh: 0.5,
        };
        assert!(eval(root.clone(), Vec3::new(0.0, 0.0, 0.0)) < 0.0);
        assert!(eval(root.clone(), Vec3::new(0.0, 1.3, 0.0)) > 0.0);
        assert!(eval(root, Vec3::new(0.0, 0.0, 0.8)) > 0.0);
    }

    #[test]
    fn extrude_profile_transform_restores_point() {
        // 先平移轮廓再拉伸：Extrude 的 z 判定必须使用外层的查询点
        let profile = Sdf2::Move(Arc::new(Sdf2::Circle(0.5)), Vec2::new(1.0, 0.0));
        let root = Sdf::Extrude {
            profile: Arc::new(profile),
            hh: 0.5,
        };
        assert!(eval(root.clone(), Vec3::new(1.0, 0.0, 0.25)) < 0.0);
        assert!(eval(root.clone(), Vec3::new(0.0, 0.0, 0.25)) > 0.0);
        assert!(eval(root, Vec3::new(1.0, 0.0, 0.75)) > 0.0);
    }

    #[test]
    fn revolve_makes_sphere_from_circle() {
        let root = Sdf::Revolve {
            profile: Arc::new(Sdf2::Circle(1.0)),
        };
        let d = eval(root.clone(), Vec3::new(2.0, 0.0, 0.0));
        assert!((d - 1.0).abs() < 1e-4, "d={d}");
        assert!(eval(root, Vec3::new(0.0, 0.0, 0.0)) < 0.0);
    }

    #[test]
    fn scale_compensates_distance() {
        let root = Sdf::Move(
            Arc::new(Sdf::Scale(Arc::new(Sdf::Sphere(1.0)), Vec3::splat(2.0))),
            Vec3::new(0.0, 0.0, 0.0),
        );
        // 半径 2 的球，x=3 处距离 1
        let d = eval(root, Vec3::new(3.0, 0.0, 0.0));
        assert!((d - 1.0).abs() < 1e-4, "d={d}");
    }

    #[test]
    fn ring_and_array() {
        let seed = Sdf::Move(
            Arc::new(Sdf::Sphere(0.2)),
            Vec3::new(2.0, 0.0, 0.0),
        );
        let ring = Sdf::Ring {
            child: Arc::new(seed),
            n: 4,
        };
        assert!(eval(ring.clone(), Vec3::new(0.0, 2.0, 0.0)) < 0.0);
        assert!(eval(ring.clone(), Vec3::new(-2.0, 0.0, 0.0)) < 0.0);
        assert!(eval(ring, Vec3::new(2.0, 2.0, 0.0)) > 0.0);

        let arr = Sdf::Array {
            child: Arc::new(Sdf::Sphere(0.1)),
            n: 2,
            step: Vec3::new(2.0, 0.0, 0.0),
        };
        assert!(eval(arr.clone(), Vec3::new(1.0, 0.0, 0.0)) < 0.0);
        assert!(eval(arr.clone(), Vec3::new(-1.0, 0.0, 0.0)) < 0.0);
        assert!(eval(arr, Vec3::ZERO) > 0.0);
    }

    #[test]
    fn shell_hollows() {
        let root = Sdf::Shell(Arc::new(Sdf::Sphere(1.0)), 0.1);
        assert!(eval(root.clone(), Vec3::new(0.98, 0.0, 0.0)) < 0.0); // 壳内
        assert!(eval(root.clone(), Vec3::ZERO) > 0.0); // 空腔
        assert!(eval(root, Vec3::new(1.2, 0.0, 0.0)) > 0.0);
    }

    #[test]
    fn mirror_folds() {
        let root = Sdf::Mirror(
            Arc::new(Sdf::Move(
                Arc::new(Sdf::Sphere(0.3)),
                Vec3::new(1.0, 0.0, 0.0),
            )),
            Axis::X,
        );
        assert!(eval(root.clone(), Vec3::new(-1.0, 0.0, 0.0)) < 0.0);
        assert!(eval(root, Vec3::new(0.0, 0.0, 0.0)) > 0.0);
    }

    #[test]
    fn smooth_union_fills_gap() {
        let a = Arc::new(Sdf::Move(Arc::new(Sdf::Sphere(0.5)), Vec3::new(-0.6, 0.0, 0.0)));
        let b = Arc::new(Sdf::Move(Arc::new(Sdf::Sphere(0.5)), Vec3::new(0.6, 0.0, 0.0)));
        let hard = Sdf::Union(vec![a.clone(), b.clone()]);
        let soft = Sdf::SmoothUnion(a, b, 0.5);
        // 中点处硬并集距离为正（分离），平滑并集应连成一体
        assert!(eval(hard, Vec3::ZERO) > 0.0);
        assert!(eval(soft, Vec3::ZERO) < 0.0);
    }

    #[test]
    fn twist_rotates_with_z() {
        let bar = Arc::new(Sdf::Box(Vec3::new(0.8, 0.15, 1.0)));
        let twisted = Sdf::Twist(bar, 45.0); // 每单位 z 旋转 45°
        // z = 0.9 处截面已绕 Z 轴正向旋转 40.5°，原本沿 X 的横条中心线转到了 (0.5·cos40.5°, 0.5·sin40.5°)
        let c = compile(&Arc::new(twisted)).unwrap();
        let bb = c.bbox;
        assert!(bb.is_valid());
        let a = (0.5f32 * 40.5f32.to_radians().cos(), 0.5f32 * 40.5f32.to_radians().sin());
        assert!(c.eval(Vec3::new(a.0, a.1, 0.9)) < 0.0);
        // 未扭转前的位置（x 轴上）此时应在实体之外
        assert!(c.eval(Vec3::new(0.5, 0.0, 0.9)) > 0.0);
    }

    #[test]
    fn noise_changes_distance() {
        let base = Arc::new(Sdf::Sphere(1.0));
        let noisy = Sdf::Noise {
            child: base.clone(),
            amp: 0.2,
            freq: 1.7,
        };
        let c0 = compile(&base).unwrap();
        let c1 = compile(&Arc::new(noisy)).unwrap();
        let mut diff = 0.0f32;
        for i in 0..20 {
            let p = Vec3::new(i as f32 * 0.13, 0.3, 0.7);
            diff += (c0.eval(p) - c1.eval(p)).abs();
        }
        assert!(diff > 0.1);
    }

    #[test]
    fn xor_symmetric_difference() {
        let a = Arc::new(Sdf::Box(Vec3::splat(1.0)));
        let b = Arc::new(Sdf::Sphere(1.0));
        let root = Sdf::Xor(a, b);
        assert!(eval(root.clone(), Vec3::new(0.9, 0.9, 0.9)) < 0.0); // 只在盒内
        assert!(eval(root.clone(), Vec3::new(0.0, 0.0, 0.0)) > 0.0); // 两者都在内
        assert!(eval(root, Vec3::new(1.1, 0.0, 0.0)) > 0.0); // 两者都在外
    }
}