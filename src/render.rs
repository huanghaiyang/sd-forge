//! 纯 CPU 软件渲染器：把网格实时渲染为 RGBA 图像（用于界面 3D 视口、预览 PNG 与图标）。
//!
//! 特性：透视相机（轨道旋转 / 平移 / 缩放）、背面剔除、z-buffer、透视校正插值、
//! Blinn-Phong 三点布光、地面参考网格、线框叠加、坐标轴方向标、2× 超采样导出。
//!
//! 并行：整幅画面按水平行带切分，每带在独立的小画布（行范围 `[y0, y1)`）上完成
//! 背景 → 网格 → 面片/边线 → 方向标的全部绘制并直接降采样为 RGBA，各带互不干扰，
//! 由 rayon 分发给多核执行；结果与单带串行逐像素一致。

use crate::math::{Aabb, Vec3};
use crate::mesh::{FaceMode, Mesh};
use rayon::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadeMode {
    Solid,
    SolidWire,
    Wire,
}

impl ShadeMode {
    pub fn label(self) -> &'static str {
        match self {
            ShadeMode::Solid => "实体",
            ShadeMode::SolidWire => "实体 + 边线",
            ShadeMode::Wire => "线框",
        }
    }

    pub const ALL: [ShadeMode; 3] = [ShadeMode::Solid, ShadeMode::SolidWire, ShadeMode::Wire];
}

/// 材质配色方案（线性工作空间近似，直接输出）。
pub const MATERIALS: &[(&str, [f32; 3])] = &[
    ("陶土橙", [0.95, 0.48, 0.18]),
    ("钴蓝", [0.26, 0.54, 0.95]),
    ("青瓷", [0.13, 0.70, 0.64]),
    ("紫晶", [0.62, 0.40, 0.94]),
    ("银灰", [0.74, 0.77, 0.82]),
];

pub fn material_color(index: usize) -> [f32; 3] {
    MATERIALS[index.min(MATERIALS.len() - 1)].1
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub target: Vec3,
    /// 方位角（弧度），绕世界 Z 轴。
    pub yaw: f32,
    /// 俯仰角（弧度），-π/2..π/2。
    pub pitch: f32,
    pub distance: f32,
    pub fov_deg: f32,
}

impl Camera {
    pub fn default_for(bounds: Aabb, aspect: f32) -> Self {
        let mut c = Camera {
            target: Vec3::ZERO,
            yaw: (-56.0f32).to_radians(),
            pitch: (26.0f32).to_radians(),
            distance: 1.0,
            fov_deg: 34.0,
        };
        c.fit(bounds, aspect);
        c
    }

    /// 让整个包围盒恰好进入视野（同时考虑横纵视场角）。
    pub fn fit(&mut self, bounds: Aabb, aspect: f32) {
        if !bounds.is_valid() {
            return;
        }
        self.target = bounds.center();
        let radius = (bounds.size().length() * 0.5).max(1e-3);
        let half_y = self.fov_deg.to_radians() * 0.5;
        let half_x = (half_y.tan() * aspect.max(0.05)).atan();
        let half = half_y.min(half_x);
        self.distance = radius / half.sin().max(0.05) * 1.04;
    }

    pub fn eye(&self) -> Vec3 {
        let cp = self.pitch.cos();
        let dir = Vec3::new(cp * self.yaw.cos(), cp * self.yaw.sin(), self.pitch.sin());
        self.target + dir * self.distance
    }

    /// 返回 (right, up, forward) 正交基。
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let fwd = (self.target - self.eye()).normalized_or(Vec3::new(1.0, 0.0, 0.0));
        let right = fwd.cross(Vec3::new(0.0, 0.0, 1.0)).normalized_or(Vec3::new(1.0, 0.0, 0.0));
        let up = right.cross(fwd).normalized_or(Vec3::new(0.0, 1.0, 0.0));
        (right, up, fwd)
    }

    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.0085;
        self.pitch = (self.pitch + dy * 0.0085).clamp(-1.45, 1.45);
    }

    pub fn pan(&mut self, dx: f32, dy: f32, viewport_h: f32) {
        let (right, up, _) = self.basis();
        let world_per_px =
            2.0 * self.distance * (self.fov_deg.to_radians() * 0.5).tan() / viewport_h.max(1.0);
        self.target = self.target - right * (dx * world_per_px) + up * (dy * world_per_px);
    }

    pub fn zoom(&mut self, scroll_delta: f32) {
        let factor = (-scroll_delta * 0.0015).exp();
        self.distance = (self.distance * factor).clamp(1e-3, 1e6);
    }
}

#[derive(Clone, Debug)]
pub struct RenderOptions {
    pub width: u32,
    pub height: u32,
    pub camera: Camera,
    pub material: [f32; 3],
    pub mode: ShadeMode,
    /// 线框 / 边线的面片类型：三角面会多画出每个四角面的拆分对角线，四角面只画 4 条边框。
    /// 实体着色始终使用三角面，不受此项影响。
    pub faces: FaceMode,
    pub show_grid: bool,
    /// 超采样倍数（1 = 关闭；2 = 2×2 降采样，用于预览 PNG 导出）。
    pub supersample: u32,
}

impl RenderOptions {
    pub fn new(width: u32, height: u32, camera: Camera) -> Self {
        Self {
            width,
            height,
            camera,
            material: MATERIALS[0].1,
            mode: ShadeMode::SolidWire,
            faces: FaceMode::Triangles,
            show_grid: true,
            supersample: 1,
        }
    }
}

struct View {
    eye: Vec3,
    right: Vec3,
    up: Vec3,
    fwd: Vec3,
    tan_half: f32,
    aspect: f32,
    w: f32,
    h: f32,
}

impl View {
    /// 返回 (屏幕 x, 屏幕 y, 视图空间深度 z)。
    fn project(&self, p: Vec3) -> Option<(f32, f32, f32)> {
        let d = p - self.eye;
        let z = d.dot(self.fwd);
        if z <= 0.02 {
            return None;
        }
        let x = d.dot(self.right);
        let y = d.dot(self.up);
        let nx = x / (z * self.tan_half * self.aspect);
        let ny = y / (z * self.tan_half);
        Some(((nx * 0.5 + 0.5) * self.w, (0.5 - ny * 0.5) * self.h, z))
    }
}

/// 一条水平行带（超采样坐标 `[y0, y1)`）的独立画布。
struct Canvas {
    w: usize,
    /// 本带第一行在整幅超采样画面中的行号。
    y0: usize,
    /// 本带结束行（不含）。
    y1: usize,
    rgb: Vec<[f32; 3]>,
    invz: Vec<f32>,
}

impl Canvas {
    fn new(w: usize, y0: usize, y1: usize, full_h: usize) -> Self {
        let h = y1 - y0;
        let mut rgb = vec![[0.0f32; 3]; w * h];
        // 深蓝灰渐变背景 + 中心微亮（按整幅画面的坐标计算，保证分带后与整幅一致）
        let top = [0.085, 0.110, 0.160];
        let bottom = [0.180, 0.230, 0.320];
        let cx = (w as f32) * 0.5;
        let cy = (full_h as f32) * 0.42;
        let inv_r = 1.0 / ((w as f32).hypot(full_h as f32) * 0.75);
        for (row, slot) in rgb.chunks_mut(w).enumerate() {
            let y = y0 + row;
            let ty = y as f32 / (full_h.max(2) - 1) as f32;
            for (x, px) in slot.iter_mut().enumerate() {
                let mut c = [
                    top[0] + (bottom[0] - top[0]) * ty,
                    top[1] + (bottom[1] - top[1]) * ty,
                    top[2] + (bottom[2] - top[2]) * ty,
                ];
                let dx = (x as f32 - cx) * inv_r;
                let dy = (y as f32 - cy) * inv_r;
                let glow = (1.0 - (dx * dx + dy * dy)).clamp(0.0, 1.0);
                let g = glow * glow * 0.045;
                c[0] += g;
                c[1] += g * 1.1;
                c[2] += g * 1.3;
                *px = c;
            }
        }
        Self {
            w,
            y0,
            y1,
            rgb,
            invz: vec![0.0f32; w * h],
        }
    }

    #[inline]
    fn blend(&mut self, idx: usize, color: [f32; 3], alpha: f32) {
        let px = &mut self.rgb[idx];
        px[0] += (color[0] - px[0]) * alpha;
        px[1] += (color[1] - px[1]) * alpha;
        px[2] += (color[2] - px[2]) * alpha;
    }
}

struct Lights {
    key: Vec3,
    fill: Vec3,
    rim: Vec3,
}

impl Lights {
    fn new(view: &View) -> Self {
        // 相机坐标系下的三点布光：主光（左上偏前）、辅光（右侧偏前）、轮廓光（后上方）
        let key = (view.up * 0.78 - view.right * 0.52 - view.fwd * 0.58)
            .normalized_or(Vec3::new(0.0, 0.0, 1.0));
        let fill = (view.right * 0.68 - view.fwd * 0.32 + view.up * 0.14)
            .normalized_or(Vec3::new(1.0, 0.0, 0.0));
        let rim = (view.fwd * 0.85 + view.right * 0.30 + view.up * 0.48)
            .normalized_or(Vec3::new(0.0, 1.0, 0.0));
        Self { key, fill, rim }
    }
}

/// 小整数次幂的快速实现（平方求幂），比每像素调用 `powf` 快得多；指数为编译期常量。
#[inline]
fn powi_fast(mut base: f32, mut exp: u32) -> f32 {
    let mut acc = 1.0f32;
    while exp > 0 {
        if exp & 1 == 1 {
            acc *= base;
        }
        base *= base;
        exp >>= 1;
    }
    acc
}

#[inline]
fn shade_pixel(p: Vec3, n: Vec3, eye: Vec3, mat: [f32; 3], l: &Lights) -> [f32; 3] {
    let v = (eye - p).normalized_or(Vec3::new(0.0, 0.0, 1.0));
    let key_diff = n.dot(l.key).max(0.0);
    let fill_diff = n.dot(l.fill).max(0.0);
    let hemi = 0.5 + 0.5 * n.z;
    let amb = 0.18 + 0.12 * hemi;
    let hk = (l.key + v).normalized_or(l.key);
    let hf = (l.fill + v).normalized_or(l.fill);
    let spec_key = if key_diff > 0.0 {
        powi_fast(n.dot(hk).max(0.0), 46) * 0.40
    } else {
        0.0
    };
    let spec_fill = powi_fast(n.dot(hf).max(0.0), 20) * 0.07;
    let fres = powi_fast((1.0 - n.dot(v).max(0.0)).clamp(0.0, 1.0), 3);
    let rim = n.dot(l.rim).max(0.0) * fres * 0.65;
    let mut c = [0.0f32; 3];
    for i in 0..3 {
        let base = mat[i] * (amb + 0.78 * key_diff + 0.20 * fill_diff);
        let spec_tint = 0.88 + 0.12 * mat[i];
        c[i] = base + (spec_key + spec_fill) * spec_tint + rim * (0.55 + 0.25 * mat[i]);
    }
    // 柔和的高光压缩，避免过曝
    for v in &mut c {
        let x = v.max(0.0);
        *v = (x / (1.0 + 0.10 * x)).clamp(0.0, 1.0);
    }
    c
}

fn draw_line(
    canvas: &mut Canvas,
    a: (f32, f32, f32),
    b: (f32, f32, f32),
    color: [f32; 3],
    alpha: f32,
    depth_bias: f32,
    write_depth: bool,
) {
    let ia = 1.0 / a.2;
    let ib = 1.0 / b.2;
    let dy = b.1 - a.1;
    let len = (b.0 - a.0).hypot(dy);
    let steps = (len.ceil() as i64).clamp(1, 8192);
    // 只遍历落在本带行区间内的采样点；采样参数 t = i / steps 与整幅绘制时完全相同
    let (lo, hi) = {
        let band_top = canvas.y0 as f32;
        let band_bot = canvas.y1 as f32;
        if dy.abs() < 1e-12 {
            if a.1 < band_top || a.1 >= band_bot {
                return;
            }
            (0, steps)
        } else {
            let t0 = (band_top - a.1) / dy;
            let t1 = (band_bot - a.1) / dy;
            let (tlo, thi) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
            let lo = ((tlo * steps as f32).floor() as i64 - 1).clamp(0, steps);
            let hi = ((thi * steps as f32).ceil() as i64 + 1).clamp(0, steps);
            if lo > hi {
                return;
            }
            (lo, hi)
        }
    };
    let wf = canvas.w as f32;
    let band_top = canvas.y0 as f32;
    let band_bot = canvas.y1 as f32;
    for i in lo..=hi {
        let t = i as f32 / steps as f32;
        let x = a.0 + (b.0 - a.0) * t;
        let y = a.1 + dy * t;
        if x < 0.0 || y < band_top || x >= wf || y >= band_bot {
            continue;
        }
        let row = y as usize;
        let idx = (row - canvas.y0) * canvas.w + x as usize;
        let inv = (ia + (ib - ia) * t) * depth_bias;
        if inv > canvas.invz[idx] {
            canvas.blend(idx, color, alpha);
            if write_depth {
                canvas.invz[idx] = inv;
            }
        }
    }
}

/// 无深度测试的覆盖线（用于坐标轴方向标）。
fn draw_line_overlay(
    canvas: &mut Canvas,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    color: [f32; 3],
    alpha: f32,
) {
    let dy = y1 - y0;
    let steps = ((x1 - x0).hypot(dy).ceil() as i64).clamp(1, 2048);
    let (lo, hi) = {
        let band_top = canvas.y0 as f32;
        let band_bot = canvas.y1 as f32;
        if dy.abs() < 1e-12 {
            // 水平线：加粗的 2×2 点会覆盖到 y0 与 y0+1 两行
            if y0 >= band_bot || y0 + 1.0 < band_top {
                return;
            }
            (0, steps)
        } else {
            let t0 = (band_top - 1.0 - y0) / dy;
            let t1 = (band_bot - y0) / dy;
            let (tlo, thi) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
            let lo = ((tlo * steps as f32).floor() as i64 - 1).clamp(0, steps);
            let hi = ((thi * steps as f32).ceil() as i64 + 1).clamp(0, steps);
            if lo > hi {
                return;
            }
            (lo, hi)
        }
    };
    let wf = canvas.w as f32;
    for i in lo..=hi {
        let t = i as f32 / steps as f32;
        let x = x0 + (x1 - x0) * t;
        let y = y0 + dy * t;
        // 加粗：画 2×2 的点
        for (ox, oy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let xx = x + ox;
            let yy = y + oy;
            if xx >= 0.0 && yy >= 0.0 && xx < wf {
                let row = yy as usize;
                if row < canvas.y0 || row >= canvas.y1 {
                    continue;
                }
                let idx = (row - canvas.y0) * canvas.w + xx as usize;
                canvas.blend(idx, color, alpha);
            }
        }
    }
}

fn nice_step(raw: f32) -> f32 {
    if !(raw > 0.0) || !raw.is_finite() {
        return 1.0;
    }
    let exp = raw.log10().floor();
    let base = 10f32.powf(exp);
    let m = raw / base;
    let k = if m < 1.5 {
        1.0
    } else if m < 3.5 {
        2.0
    } else if m < 7.5 {
        5.0
    } else {
        10.0
    };
    k * base
}

fn draw_grid(canvas: &mut Canvas, view: &View, bounds: Aabb) {
    let ground_z = bounds.min.z;
    let center = bounds.center();
    let max_extent = bounds.max_extent().max(1.0);
    let step = nice_step(max_extent / 7.0);
    let half_lines = 8i32;
    let extent = step * half_lines as f32;
    let cx = (center.x / step).round() * step;
    let cy = (center.y / step).round() * step;
    let base_color = [0.46, 0.57, 0.74];
    for i in -half_lines..=half_lines {
        let major = i % 4 == 0;
        let alpha = if major { 0.34 } else { 0.16 };
        let color = if major {
            [0.56, 0.68, 0.86]
        } else {
            base_color
        };
        let t = i as f32 * step;
        // 平行 X 轴的线
        let a = Vec3::new(cx + t, cy - extent, ground_z);
        let b = Vec3::new(cx + t, cy + extent, ground_z);
        if let (Some(pa), Some(pb)) = (view.project(a), view.project(b)) {
            draw_line(canvas, pa, pb, color, alpha, 1.0, true);
        }
        // 平行 Y 轴的线
        let a = Vec3::new(cx - extent, cy + t, ground_z);
        let b = Vec3::new(cx + extent, cy + t, ground_z);
        if let (Some(pa), Some(pb)) = (view.project(a), view.project(b)) {
            draw_line(canvas, pa, pb, color, alpha, 1.0, true);
        }
    }
}

/// 一条行带需要处理的图元索引（按屏幕行范围预先分桶，避免每条带都扫描全部三角形 / 边线）。
#[derive(Default)]
struct BandWork {
    tris: Vec<u32>,
    edges: Vec<u32>,
}

fn build_band_work(
    mesh: &Mesh,
    proj: &[Option<(f32, f32, f32)>],
    bands: &[(usize, usize)],
    h: usize,
    wire_edges: &[[u32; 2]],
) -> Vec<BandWork> {
    let mut work: Vec<BandWork> = (0..bands.len()).map(|_| BandWork::default()).collect();
    if h == 0 {
        return work;
    }
    let mut band_of_row = vec![0usize; h];
    for (bi, &(y0, y1)) in bands.iter().enumerate() {
        for r in y0..y1 {
            band_of_row[r] = bi;
        }
    }
    let last_row = (h - 1) as i64;
    for (ti, t) in mesh.tris.iter().enumerate() {
        let (Some(q0), Some(q1), Some(q2)) = (
            proj[t[0] as usize],
            proj[t[1] as usize],
            proj[t[2] as usize],
        ) else {
            continue;
        };
        let lo = q0.1.min(q1.1).min(q2.1).floor() as i64;
        let hi = q0.1.max(q1.1).max(q2.1).ceil() as i64;
        if !(lo <= hi) || hi < 0 || lo > last_row {
            continue;
        }
        let lo = lo.clamp(0, last_row) as usize;
        let hi = hi.clamp(0, last_row) as usize;
        let (b0, b1) = (band_of_row[lo], band_of_row[hi]);
        for b in &mut work[b0..=b1] {
            b.tris.push(ti as u32);
        }
    }
    for (ei, e) in wire_edges.iter().enumerate() {
        let (Some(a), Some(bb)) = (proj[e[0] as usize], proj[e[1] as usize]) else {
            continue;
        };
        let lo = (a.1.min(bb.1) - 1.0).floor() as i64;
        let hi = (a.1.max(bb.1) + 1.0).ceil() as i64;
        if !(lo <= hi) || hi < 0 || lo > last_row {
            continue;
        }
        let lo = lo.clamp(0, last_row) as usize;
        let hi = hi.clamp(0, last_row) as usize;
        let (b0, b1) = (band_of_row[lo], band_of_row[hi]);
        for b in &mut work[b0..=b1] {
            b.edges.push(ei as u32);
        }
    }
    work
}

fn draw_mesh(
    canvas: &mut Canvas,
    view: &View,
    mesh: &Mesh,
    proj: &[Option<(f32, f32, f32)>],
    tri_ids: &[u32],
    mat: [f32; 3],
    shade: bool,
) {
    let lights = Lights::new(view);
    let max_x = (canvas.w - 1) as f32;
    let max_y = (canvas.y1 - 1) as f32;
    let eye = view.eye;
    for &ti in tri_ids {
        let t = &mesh.tris[ti as usize];
        let i0 = t[0] as usize;
        let i1 = t[1] as usize;
        let i2 = t[2] as usize;
        let (Some(q0), Some(q1), Some(q2)) = (proj[i0], proj[i1], proj[i2]) else {
            continue;
        };
        let p0 = mesh.positions[i0];
        let p1 = mesh.positions[i1];
        let p2 = mesh.positions[i2];
        let face_n = (p1 - p0).cross(p2 - p0);
        if face_n.dot(eye - p0) <= 0.0 {
            continue;
        }
        let minx = q0.0.min(q1.0).min(q2.0).floor().max(0.0) as i32;
        let maxx = q0.0.max(q1.0).max(q2.0).ceil().min(max_x) as i32;
        let miny = q0.1.min(q1.1).min(q2.1).floor().max(canvas.y0 as f32) as i32;
        let maxy = q0.1.max(q1.1).max(q2.1).ceil().min(max_y) as i32;
        if minx > maxx || miny > maxy {
            continue;
        }
        let area = (q1.0 - q0.0) * (q2.1 - q0.1) - (q2.0 - q0.0) * (q1.1 - q0.1);
        if area.abs() < 1e-9 {
            continue;
        }
        let inv_area = 1.0 / area;
        let z0 = 1.0 / q0.2;
        let z1 = 1.0 / q1.2;
        let z2 = 1.0 / q2.2;
        let n0 = mesh.normals[i0];
        let n1 = mesh.normals[i1];
        let n2 = mesh.normals[i2];
        let face_unit = face_n.normalized_or(Vec3::new(0.0, 0.0, 1.0));
        for y in miny..=maxy {
            let py = y as f32 + 0.5;
            let row = (y as usize - canvas.y0) * canvas.w;
            for x in minx..=maxx {
                let px = x as f32 + 0.5;
                let w0 = ((q1.0 - px) * (q2.1 - py) - (q2.0 - px) * (q1.1 - py)) * inv_area;
                let w1 = ((q2.0 - px) * (q0.1 - py) - (q0.0 - px) * (q2.1 - py)) * inv_area;
                let w2 = 1.0 - w0 - w1;
                if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                    continue;
                }
                let inv_z = w0 * z0 + w1 * z1 + w2 * z2;
                let idx = row + x as usize;
                if inv_z > canvas.invz[idx] {
                    canvas.invz[idx] = inv_z;
                    if shade {
                        let k0 = w0 * z0 / inv_z;
                        let k1 = w1 * z1 / inv_z;
                        let k2 = w2 * z2 / inv_z;
                        let wp = p0 * k0 + p1 * k1 + p2 * k2;
                        let n = (n0 * k0 + n1 * k1 + n2 * k2).normalized_or(face_unit);
                        canvas.rgb[idx] = shade_pixel(wp, n, eye, mat, &lights);
                    }
                }
            }
        }
    }
}

fn draw_edges(
    canvas: &mut Canvas,
    proj: &[Option<(f32, f32, f32)>],
    wire_edges: &[[u32; 2]],
    edge_ids: &[u32],
    color: [f32; 3],
    alpha: f32,
    depth_bias: f32,
) {
    for &ei in edge_ids {
        let e = &wire_edges[ei as usize];
        let (Some(a), Some(b)) = (proj[e[0] as usize], proj[e[1] as usize]) else {
            continue;
        };
        draw_line(canvas, a, b, color, alpha, depth_bias, false);
    }
}

fn draw_gizmo(canvas: &mut Canvas, view: &View) {
    let s = (view.h / 900.0).max(0.5);
    let len = 30.0 * s;
    let ox = 50.0 * s;
    let oy = view.h - 46.0 * s;
    // 半透明圆形底板
    let bg_r = 44.0 * s;
    let (cy0, cx0) = (oy as i64, ox as i64);
    let rr = (bg_r * bg_r) as i64;
    for y in (cy0 - bg_r as i64).max(canvas.y0 as i64)
        ..=(cy0 + bg_r as i64).min(canvas.y1 as i64 - 1)
    {
        for x in (cx0 - bg_r as i64).max(0)..=(cx0 + bg_r as i64).min(canvas.w as i64 - 1) {
            let dx = x - cx0;
            let dy = y - cy0;
            if dx * dx + dy * dy <= rr {
                let idx = (y as usize - canvas.y0) * canvas.w + x as usize;
                canvas.blend(idx, [0.04, 0.06, 0.09], 0.35);
            }
        }
    }
    let axes: [(Vec3, [f32; 3]); 3] = [
        (Vec3::new(1.0, 0.0, 0.0), [0.96, 0.36, 0.34]),
        (Vec3::new(0.0, 1.0, 0.0), [0.42, 0.86, 0.44]),
        (Vec3::new(0.0, 0.0, 1.0), [0.38, 0.62, 1.0]),
    ];
    for (dir, color) in axes {
        let sx = dir.dot(view.right);
        let sy = -dir.dot(view.up);
        draw_line_overlay(canvas, ox, oy, ox + sx * len, oy + sy * len, color, 0.95);
    }
}

/// 渲染一条水平行带 `[y0, y1)`（超采样行号，均为 ss 的整数倍），并降采样写出该带的 RGBA 行。
#[allow(clippy::too_many_arguments)]
fn render_band(
    mesh: &Mesh,
    opts: &RenderOptions,
    view: &View,
    proj: &[Option<(f32, f32, f32)>],
    work: &BandWork,
    wire_edges: &[[u32; 2]],
    bounds: Aabb,
    w: usize,
    full_h: usize,
    y0: usize,
    y1: usize,
    ss: usize,
) -> Vec<u8> {
    let mut canvas = Canvas::new(w, y0, y1, full_h);

    if opts.show_grid {
        let gb = if bounds.is_valid() {
            bounds
        } else {
            Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0))
        };
        draw_grid(&mut canvas, view, gb);
    }

    match opts.mode {
        ShadeMode::Solid => {
            draw_mesh(&mut canvas, view, mesh, proj, &work.tris, opts.material, true);
        }
        ShadeMode::SolidWire => {
            draw_mesh(&mut canvas, view, mesh, proj, &work.tris, opts.material, true);
            draw_edges(
                &mut canvas,
                proj,
                wire_edges,
                &work.edges,
                [0.05, 0.07, 0.11],
                0.42,
                1.0008,
            );
        }
        ShadeMode::Wire => {
            // 先只写深度，再叠加边线 → 自动隐藏被遮挡的线
            draw_mesh(&mut canvas, view, mesh, proj, &work.tris, opts.material, false);
            let m = opts.material;
            let line = [
                (m[0] * 0.55 + 0.42).min(1.0),
                (m[1] * 0.55 + 0.42).min(1.0),
                (m[2] * 0.55 + 0.42).min(1.0),
            ];
            draw_edges(&mut canvas, proj, wire_edges, &work.edges, line, 0.85, 1.0012);
        }
    }

    draw_gizmo(&mut canvas, view);

    // 降采样本带并写出 RGBA 行
    let width = opts.width.max(1) as usize;
    let rows = (y1 - y0) / ss;
    let mut out = vec![255u8; rows * width * 4];
    let inv = 1.0 / (ss * ss) as f32;
    for oy in 0..rows {
        for x in 0..width {
            let mut acc = [0.0f32; 3];
            for sy in 0..ss {
                let row = (oy * ss + sy) * w;
                for sx in 0..ss {
                    let c = canvas.rgb[row + x * ss + sx];
                    acc[0] += c[0];
                    acc[1] += c[1];
                    acc[2] += c[2];
                }
            }
            let o = (oy * width + x) * 4;
            out[o] = (acc[0] * inv * 255.0).clamp(0.0, 255.0) as u8;
            out[o + 1] = (acc[1] * inv * 255.0).clamp(0.0, 255.0) as u8;
            out[o + 2] = (acc[2] * inv * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// 主入口：把 `mesh` 渲染为 `width × height` 的 RGBA8 像素（行优先，无预乘）。
pub fn render(mesh: &Mesh, opts: &RenderOptions) -> Vec<u8> {
    render_impl(mesh, opts, false)
}

/// `single_band = true` 时整幅只用一个带（串行参考路径，用于验证分带并行与整幅结果逐像素一致）。
fn render_impl(mesh: &Mesh, opts: &RenderOptions, single_band: bool) -> Vec<u8> {
    let ss = opts.supersample.clamp(1, 4) as usize;
    let width = opts.width.max(1);
    let height = opts.height.max(1);
    let w = width as usize * ss;
    let h = height as usize * ss;

    let cam = opts.camera;
    let eye = cam.eye();
    let (right, up, fwd) = cam.basis();
    let view = View {
        eye,
        right,
        up,
        fwd,
        tan_half: (cam.fov_deg.to_radians() * 0.5).tan(),
        aspect: w as f32 / h as f32,
        w: w as f32,
        h: h as f32,
    };

    let bounds = Aabb::from_points(mesh.positions.iter().copied());
    let proj: Vec<Option<(f32, f32, f32)>> = mesh
        .positions
        .iter()
        .map(|&p| view.project(p))
        .collect();

    // 行带划分：每个线程约分 4 个带以均衡负载（模型通常集中在画面中部）；带高取 ss 的整数倍。
    let band_rows = if single_band {
        h
    } else {
        let threads = rayon::current_num_threads().max(1);
        let target = (h / (threads * 4).max(1)).max(ss * 8).min(h);
        target.next_multiple_of(ss).max(ss)
    };
    let bands: Vec<(usize, usize)> = (0..h)
        .step_by(band_rows)
        .map(|y0| (y0, (y0 + band_rows).min(h)))
        .collect();
    // 线框边随面片类型变化（三角面多出拆分对角线）；实体着色只需要三角形，不生成线框边
    let wire_edges: Vec<[u32; 2]> = if opts.mode == ShadeMode::Solid {
        Vec::new()
    } else {
        mesh.wire_edges(opts.faces)
    };
    // 每条带只携带与它相交的三角形 / 边线，避免逐带扫描整张网格
    let work = build_band_work(mesh, &proj, &bands, h, &wire_edges);
    let parts: Vec<Vec<u8>> = bands
        .par_iter()
        .zip(work.par_iter())
        .map(|(&(y0, y1), wk)| {
            render_band(mesh, opts, &view, &proj, wk, &wire_edges, bounds, w, h, y0, y1, ss)
        })
        .collect();
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for part in parts {
        out.extend_from_slice(&part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytecode::compile;
    use crate::mesh::polygonize;
    use crate::sdf::Sdf;
    use std::sync::Arc;

    fn sphere_mesh() -> Mesh {
        let p = compile(&Arc::new(Sdf::Sphere(1.0))).unwrap();
        polygonize(&p, 24).unwrap().mesh
    }

    #[test]
    fn camera_fit_places_origin_on_screen() {
        let m = sphere_mesh();
        let b = m.stats().bounds;
        let cam = Camera::default_for(b, 1.3);
        let fwd = (cam.target - cam.eye()).normalized();
        let (right, up, _) = cam.basis();
        // 目标点在相机正前方
        let d = cam.target - cam.eye();
        assert!(d.normalized().dot(fwd) > 0.999);
        assert!(right.dot(up).abs() < 1e-4);
    }

    #[test]
    fn render_outputs_rgba_with_visible_model() {
        let m = sphere_mesh();
        let b = m.stats().bounds;
        let cam = Camera::default_for(b, 320.0 / 240.0);
        let opts = RenderOptions::new(320, 240, cam);
        let rgba = render(&m, &opts);
        assert_eq!(rgba.len(), 320 * 240 * 4);
        assert!(rgba.chunks(4).all(|p| p[3] == 255));
        // 画面中央附近应当有与背景明显不同的像素（球体）
        let center = (120 * 320 + 160) * 4;
        let p = &rgba[center..center + 3];
        assert!(p[0] > 40 || p[1] > 40, "center pixel too dark: {p:?}");
    }

    #[test]
    fn banded_render_matches_single_band_pixel_for_pixel() {
        let m = sphere_mesh();
        let b = m.stats().bounds;
        let cam = Camera::default_for(b, 320.0 / 240.0);
        for mode in ShadeMode::ALL {
            for faces in FaceMode::ALL {
                for ss in [1u32, 2u32] {
                    let mut opts = RenderOptions::new(320, 240, cam);
                    opts.supersample = ss;
                    opts.mode = mode;
                    opts.faces = faces;
                    opts.show_grid = true;
                    let single = render_impl(&m, &opts, true);
                    let banded = render(&m, &opts);
                    assert_eq!(single.len(), banded.len());
                    assert!(
                        single == banded,
                        "分带并行渲染应与单带逐像素一致（mode={mode:?}, faces={faces:?}, ss={ss}）"
                    );
                }
            }
        }
    }

    #[test]
    fn face_mode_changes_wireframe_but_not_solid_shading() {
        let m = sphere_mesh();
        let b = m.stats().bounds;
        let cam = Camera::default_for(b, 320.0 / 240.0);
        let mut opts = RenderOptions::new(320, 240, cam);
        opts.show_grid = false;
        for mode in [ShadeMode::Wire, ShadeMode::SolidWire] {
            opts.mode = mode;
            opts.faces = FaceMode::Quads;
            let quad = render(&m, &opts);
            opts.faces = FaceMode::Triangles;
            let tri = render(&m, &opts);
            assert!(quad != tri, "三角面线框应比四角面多出拆分对角线（mode={mode:?}）");
        }
        opts.mode = ShadeMode::Solid;
        opts.faces = FaceMode::Quads;
        let quad = render(&m, &opts);
        opts.faces = FaceMode::Triangles;
        let tri = render(&m, &opts);
        assert!(quad == tri, "实体着色只与三角形有关，不应随面片类型变化");
    }

    #[test]
    fn parallel_render_is_deterministic() {
        let m = sphere_mesh();
        let b = m.stats().bounds;
        let cam = Camera::default_for(b, 4.0 / 3.0);
        let mut opts = RenderOptions::new(400, 300, cam);
        opts.supersample = 2;
        let a = render(&m, &opts);
        let b2 = render(&m, &opts);
        assert!(a == b2, "同一输入重复渲染结果应完全一致");
    }
}