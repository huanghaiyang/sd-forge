//! 等值面提取：把编译好的 SDF 在自适应网格上采样，用 Surface Nets 生成封闭的四边形网格，
//! 同时保留原生四角面与三角化结果（每个四角面沿对角线拆成两个三角面），并从距离场梯度得到平滑法线。

use crate::bytecode::CompiledSdf;
use crate::math::{Aabb, Vec3};
use rayon::prelude::*;
use std::time::Instant;

/// 面片类型：三角面（每个四角面沿对角线拆成两个三角面）或四角面（Surface Nets 原生四边形）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FaceMode {
    #[default]
    Triangles,
    Quads,
}

impl FaceMode {
    pub fn label(self) -> &'static str {
        match self {
            FaceMode::Triangles => "三角面",
            FaceMode::Quads => "四角面",
        }
    }

    pub const ALL: [FaceMode; 2] = [FaceMode::Triangles, FaceMode::Quads];
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// 三角面：把每个四角面沿对角线 (0 → 2) 拆成两个三角面（`tris[2i]`、`tris[2i+1]` 对应 `quads[i]`），
    /// 供实体着色、STL 与 GLB 导出使用。
    pub tris: Vec<[u32; 3]>,
    /// Surface Nets 原生四角面（四点按环绕顺序排列），供四角面线框与 OBJ 四边形导出使用。
    pub quads: Vec<[u32; 4]>,
    /// 四角面的 4 条边框（不含三角化对角线），用于线框显示。
    pub edges: Vec<[u32; 2]>,
}

#[derive(Clone, Debug)]
pub struct MeshStats {
    pub vertices: usize,
    pub triangles: usize,
    pub quads: usize,
    pub edges: usize,
    pub area: f32,
    pub volume: f32,
    pub bounds: Aabb,
}

impl Mesh {
    pub fn stats(&self) -> MeshStats {
        let bounds = Aabb::from_points(self.positions.iter().copied());
        let mut area = 0.0f64;
        let mut volume = 0.0f64;
        for t in &self.tris {
            let p0 = self.positions[t[0] as usize];
            let p1 = self.positions[t[1] as usize];
            let p2 = self.positions[t[2] as usize];
            let n = (p1 - p0).cross(p2 - p0);
            area += 0.5 * n.length() as f64;
            volume += (p0.dot(p1.cross(p2))) as f64;
        }
        MeshStats {
            vertices: self.positions.len(),
            triangles: self.tris.len(),
            quads: self.quads.len(),
            edges: self.edges.len(),
            area: area as f32,
            volume: (volume / 6.0) as f32,
            bounds,
        }
    }

    /// 给定面片类型下的面数（三角面数或四角面数）。
    pub fn face_count(&self, faces: FaceMode) -> usize {
        match faces {
            FaceMode::Triangles => self.tris.len(),
            FaceMode::Quads => self.quads.len(),
        }
    }

    /// 给定面片类型下的线框边：四角面仅 4 条边框；三角面额外包含每个四角面的拆分对角线。
    pub fn wire_edges(&self, faces: FaceMode) -> Vec<[u32; 2]> {
        match faces {
            FaceMode::Quads => self.edges.clone(),
            FaceMode::Triangles => {
                let mut e = Vec::with_capacity(self.edges.len() + self.quads.len());
                e.extend_from_slice(&self.edges);
                e.extend(self.quads.iter().map(|q| [q[0], q[2]]));
                e
            }
        }
    }
}

#[derive(Debug)]
pub struct ExtractResult {
    pub mesh: Mesh,
    pub sample_ms: f32,
    pub extract_ms: f32,
}

const PAD: usize = 3;
const MAX_GRID_POINTS: u64 = 360_000_000;

#[derive(Clone, Copy)]
struct Corner {
    x: usize,
    y: usize,
    z: usize,
}

impl Corner {
    fn pos(self) -> Vec3 {
        Vec3::new(self.x as f32, self.y as f32, self.z as f32)
    }
}

const CORNERS: [Corner; 8] = [
    Corner { x: 0, y: 0, z: 0 },
    Corner { x: 1, y: 0, z: 0 },
    Corner { x: 0, y: 1, z: 0 },
    Corner { x: 1, y: 1, z: 0 },
    Corner { x: 0, y: 0, z: 1 },
    Corner { x: 1, y: 0, z: 1 },
    Corner { x: 0, y: 1, z: 1 },
    Corner { x: 1, y: 1, z: 1 },
];

const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (0, 2),
    (0, 4),
    (1, 3),
    (1, 5),
    (2, 3),
    (2, 6),
    (3, 7),
    (4, 5),
    (4, 6),
    (5, 7),
    (6, 7),
];

/// 在 `resolution`（最长边体素格数）下对 SDF 采样并生成网格。
pub fn polygonize(program: &CompiledSdf, resolution: u32) -> Result<ExtractResult, String> {
    if resolution < 8 {
        return Err("分辨率至少为 8".into());
    }
    if resolution > 1024 {
        return Err("分辨率不能超过 1024".into());
    }
    let bbox = program.bbox;
    if !bbox.is_valid() {
        return Err("模型为空：包围盒无效（可能是交集区域为空，或尺寸为 0）".into());
    }
    let size = bbox.size();
    let max_extent = size.x.max(size.y).max(size.z);
    if !(max_extent > 0.0) || !max_extent.is_finite() {
        return Err("模型尺寸为 0 或无效，无法网格化".into());
    }
    let h = max_extent / resolution as f32;
    let cells_x = ((size.x / h).ceil() as usize).max(1) + 2 * PAD;
    let cells_y = ((size.y / h).ceil() as usize).max(1) + 2 * PAD;
    let cells_z = ((size.z / h).ceil() as usize).max(1) + 2 * PAD;
    let nx = cells_x + 1;
    let ny = cells_y + 1;
    let nz = cells_z + 1;
    let total = nx as u64 * ny as u64 * nz as u64;
    if total > MAX_GRID_POINTS {
        return Err(format!(
            "分辨率过高：需要约 {:.2} 亿个采样点（上限 {:.1} 亿），请降低分辨率或简化模型",
            total as f64 / 1e8,
            MAX_GRID_POINTS as f64 / 1e8
        ));
    }
    let origin = bbox.min - Vec3::splat(PAD as f32 * h);

    // ── 1 · 并行采样 ────────────────────────────────────────────────────
    let t0 = Instant::now();
    let mut values = vec![0.0f32; total as usize];
    let plane = nx * ny;
    values.par_chunks_mut(plane).enumerate().for_each(|(iz, slab)| {
        let z = origin.z + iz as f32 * h;
        for iy in 0..ny {
            let y = origin.y + iy as f32 * h;
            let row = &mut slab[iy * nx..(iy + 1) * nx];
            for (ix, slot) in row.iter_mut().enumerate() {
                let x = origin.x + ix as f32 * h;
                *slot = program.eval(Vec3::new(x, y, z));
            }
        }
    });
    let sample_ms = t0.elapsed().as_secs_f32() * 1000.0;

    // ── 2 · Surface Nets：每个跨越表面的体素放一个顶点 ────────────────────
    // 按 Z 层并行：每层先各自收集本层顶点（局部编号），再按层拼接并换算为全局编号。
    // 层的遍历顺序固定为 cz → cy → cx，因此顶点顺序与串行版本完全一致。
    let t1 = Instant::now();
    let cell_plane = cells_x * cells_y;
    let vertex_plane = nx * ny;
    let max = u32::MAX;

    let mut slabs: Vec<(Vec<Vec3>, Vec<u32>)> = (0..cells_z)
        .into_par_iter()
        .map(|cz| {
            let mut local_pos: Vec<Vec3> = Vec::new();
            let mut local_ids = vec![max; cell_plane];
            let mut corner_vals = [0.0f32; 8];
            for cy in 0..cells_y {
                for cx in 0..cells_x {
                    // 一次取齐 2×2×2 角点的距离值
                    let i0 = (cz * ny + cy) * nx + cx;
                    corner_vals[0] = values[i0];
                    corner_vals[1] = values[i0 + 1];
                    corner_vals[2] = values[i0 + nx];
                    corner_vals[3] = values[i0 + nx + 1];
                    corner_vals[4] = values[i0 + vertex_plane];
                    corner_vals[5] = values[i0 + vertex_plane + 1];
                    corner_vals[6] = values[i0 + vertex_plane + nx];
                    corner_vals[7] = values[i0 + vertex_plane + nx + 1];
                    let mut inside = 0u8;
                    for v in &corner_vals {
                        inside += (*v < 0.0) as u8;
                    }
                    if inside == 0 || inside == 8 {
                        continue;
                    }
                    let mut sum = Vec3::ZERO;
                    let mut count = 0.0f32;
                    for &(a, b) in &EDGES {
                        let fa = corner_vals[a];
                        let fb = corner_vals[b];
                        if (fa < 0.0) == (fb < 0.0) {
                            continue;
                        }
                        let pa = CORNERS[a].pos();
                        let pb = CORNERS[b].pos();
                        let denom = fa - fb;
                        let t = if denom.abs() > 1e-20 {
                            (fa / denom).clamp(0.0, 1.0)
                        } else {
                            0.5
                        };
                        sum += pa + (pb - pa) * t;
                        count += 1.0;
                    }
                    if count == 0.0 {
                        continue;
                    }
                    let lp = sum / count;
                    let wp = origin
                        + Vec3::new(cx as f32 + lp.x, cy as f32 + lp.y, cz as f32 + lp.z) * h;
                    local_ids[cy * cells_x + cx] = local_pos.len() as u32;
                    local_pos.push(wp);
                }
            }
            (local_pos, local_ids)
        })
        .collect();

    // 层偏移量（前缀和）与全局顶点数组
    let mut offsets: Vec<usize> = Vec::with_capacity(cells_z + 1);
    let mut total_vertices = 0usize;
    for (local_pos, _) in &slabs {
        offsets.push(total_vertices);
        total_vertices += local_pos.len();
    }
    offsets.push(total_vertices);
    let mut positions: Vec<Vec3> = Vec::with_capacity(total_vertices);
    for (local_pos, _) in &mut slabs {
        positions.append(local_pos);
    }
    let mut cell_vertices = vec![max; cells_x * cells_y * cells_z];
    cell_vertices
        .par_chunks_mut(cell_plane)
        .zip(slabs.par_iter())
        .enumerate()
        .for_each(|(cz, (dst, (_, local_ids)))| {
            let off = offsets[cz] as u32;
            for (d, &lid) in dst.iter_mut().zip(local_ids.iter()) {
                if lid != max {
                    *d = off + lid;
                }
            }
        });

    // ── 3 · 每条符号变化的网格边生成一个四边形（按层并行，保持原有遍历顺序） ──
    let mut quads: Vec<[u32; 4]> = Vec::new();
    let mut edges: Vec<[u32; 2]> = Vec::new();

    // 沿 X 的网格边：共享它的 4 个体素在 YZ 平面围成一圈
    let x_parts: Vec<(Vec<[u32; 4]>, Vec<[u32; 2]>)> = (1..cells_z)
        .into_par_iter()
        .map(|iz| {
            let mut lq: Vec<[u32; 4]> = Vec::new();
            let mut le: Vec<[u32; 2]> = Vec::new();
            let zf_cur = iz * vertex_plane;
            let zc_cur = iz * cell_plane;
            let zc_prev = (iz - 1) * cell_plane;
            for iy in 1..cells_y {
                let row_cur = zf_cur + iy * nx;
                let c_cur = zc_cur + iy * cells_x;
                let c_prev = zc_prev + iy * cells_x;
                for ix in 0..cells_x {
                    let f0 = values[row_cur + ix];
                    let f1 = values[row_cur + ix + 1];
                    if (f0 < 0.0) == (f1 < 0.0) {
                        continue;
                    }
                    let ids = [
                        cell_vertices[c_prev + ix - cells_x],
                        cell_vertices[c_prev + ix],
                        cell_vertices[c_cur + ix],
                        cell_vertices[c_cur + ix - cells_x],
                    ];
                    if ids.contains(&max) {
                        continue;
                    }
                    if f0 < 0.0 {
                        push_quad(&mut lq, &mut le, ids);
                    } else {
                        push_quad(&mut lq, &mut le, [ids[0], ids[3], ids[2], ids[1]]);
                    }
                }
            }
            (lq, le)
        })
        .collect();

    // 沿 Y 的网格边
    let y_parts: Vec<(Vec<[u32; 4]>, Vec<[u32; 2]>)> = (1..cells_z)
        .into_par_iter()
        .map(|iz| {
            let mut lq: Vec<[u32; 4]> = Vec::new();
            let mut le: Vec<[u32; 2]> = Vec::new();
            let zf_cur = iz * vertex_plane;
            let zc_cur = iz * cell_plane;
            let zc_prev = (iz - 1) * cell_plane;
            for ix in 1..cells_x {
                for iy in 0..cells_y {
                    let f0 = values[zf_cur + iy * nx + ix];
                    let f1 = values[zf_cur + (iy + 1) * nx + ix];
                    if (f0 < 0.0) == (f1 < 0.0) {
                        continue;
                    }
                    let ids = [
                        cell_vertices[zc_prev + iy * cells_x + ix - 1],
                        cell_vertices[zc_cur + iy * cells_x + ix - 1],
                        cell_vertices[zc_cur + iy * cells_x + ix],
                        cell_vertices[zc_prev + iy * cells_x + ix],
                    ];
                    if ids.contains(&max) {
                        continue;
                    }
                    if f0 < 0.0 {
                        push_quad(&mut lq, &mut le, ids);
                    } else {
                        push_quad(&mut lq, &mut le, [ids[0], ids[3], ids[2], ids[1]]);
                    }
                }
            }
            (lq, le)
        })
        .collect();

    // 沿 Z 的网格边
    let z_parts: Vec<(Vec<[u32; 4]>, Vec<[u32; 2]>)> = (1..cells_y)
        .into_par_iter()
        .map(|iy| {
            let mut lq: Vec<[u32; 4]> = Vec::new();
            let mut le: Vec<[u32; 2]> = Vec::new();
            for ix in 1..cells_x {
                for iz in 0..cells_z {
                    let f0 = values[(iz * ny + iy) * nx + ix];
                    let f1 = values[((iz + 1) * ny + iy) * nx + ix];
                    if (f0 < 0.0) == (f1 < 0.0) {
                        continue;
                    }
                    let cz = iz * cell_plane;
                    let ids = [
                        cell_vertices[cz + (iy - 1) * cells_x + ix - 1],
                        cell_vertices[cz + (iy - 1) * cells_x + ix],
                        cell_vertices[cz + iy * cells_x + ix],
                        cell_vertices[cz + iy * cells_x + ix - 1],
                    ];
                    if ids.contains(&max) {
                        continue;
                    }
                    if f0 < 0.0 {
                        push_quad(&mut lq, &mut le, ids);
                    } else {
                        push_quad(&mut lq, &mut le, [ids[0], ids[3], ids[2], ids[1]]);
                    }
                }
            }
            (lq, le)
        })
        .collect();

    for (lq, le) in x_parts.into_iter().chain(y_parts).chain(z_parts) {
        quads.extend_from_slice(&lq);
        edges.extend_from_slice(&le);
    }

    if quads.is_empty() {
        return Err(
            "模型为空：在当前分辨率下没有生成任何表面（可能交集为空、被完全挖空，或模型相对分辨率过小）"
                .into(),
        );
    }

    // 每个四角面沿对角线 (0 → 2) 拆成两个三角面
    let mut tris = split_quads(&quads);

    // ── 4 · 法线（SDF 梯度）与朝向校正 ───────────────────────────────────
    let eps = h * 0.5;
    let mut normals: Vec<Vec3> = positions
        .par_iter()
        .map(|&p| program.normal(p, eps))
        .collect();

    let volume = signed_volume(&positions, &tris);
    if volume < 0.0 {
        // 翻转绕序：四角面反向环绕（首点不动，交换 1、3 号点），再由四角面重新拆分三角面
        for q in &mut quads {
            *q = [q[0], q[3], q[2], q[1]];
        }
        tris = split_quads(&quads);
        for n in &mut normals {
            *n = -*n;
        }
    }

    let extract_ms = t1.elapsed().as_secs_f32() * 1000.0;
    Ok(ExtractResult {
        mesh: Mesh {
            positions,
            normals,
            tris,
            quads,
            edges,
        },
        sample_ms,
        extract_ms,
    })
}

/// 把每个四角面 `[a, b, c, d]` 沿对角线 a → c 拆成三角面 `[a, b, c]` 与 `[a, c, d]`。
fn split_quads(quads: &[[u32; 4]]) -> Vec<[u32; 3]> {
    let mut tris = Vec::with_capacity(quads.len() * 2);
    for q in quads {
        tris.push([q[0], q[1], q[2]]);
        tris.push([q[0], q[2], q[3]]);
    }
    tris
}

fn push_quad(quads: &mut Vec<[u32; 4]>, edges: &mut Vec<[u32; 2]>, ids: [u32; 4]) {
    edges.push([ids[0], ids[1]]);
    edges.push([ids[1], ids[2]]);
    edges.push([ids[2], ids[3]]);
    edges.push([ids[3], ids[0]]);
    // 四点互异才算有效四角面（退化的只保留边框）
    let distinct = ids[0] != ids[1]
        && ids[1] != ids[2]
        && ids[2] != ids[3]
        && ids[3] != ids[0]
        && ids[0] != ids[2]
        && ids[1] != ids[3];
    if distinct {
        quads.push(ids);
    }
}

fn signed_volume(positions: &[Vec3], tris: &[[u32; 3]]) -> f64 {
    let mut v = 0.0f64;
    for t in tris {
        let a = positions[t[0] as usize];
        let b = positions[t[1] as usize];
        let c = positions[t[2] as usize];
        let ax = a.x as f64;
        let ay = a.y as f64;
        let az = a.z as f64;
        let bx = b.x as f64;
        let by = b.y as f64;
        let bz = b.z as f64;
        let cx = c.x as f64;
        let cy = c.y as f64;
        let cz = c.z as f64;
        v += ax * (by * cz - bz * cy) + ay * (bz * cx - bx * cz) + az * (bx * cy - by * cx);
    }
    v / 6.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytecode::compile;
    use crate::sdf::Sdf;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn sphere_program(r: f32) -> CompiledSdf {
        compile(&Arc::new(Sdf::Sphere(r))).unwrap()
    }

    #[test]
    fn sphere_mesh_is_closed_and_accurate() {
        let res = polygonize(&sphere_program(1.0), 64).unwrap();
        let stats = res.mesh.stats();
        let expected_v = 4.0 / 3.0 * std::f32::consts::PI;
        let rel_v = (stats.volume - expected_v).abs() / expected_v;
        assert!(rel_v < 0.03, "volume {} vs {}", stats.volume, expected_v);
        let expected_a = 4.0 * std::f32::consts::PI;
        let rel_a = (stats.area - expected_a).abs() / expected_a;
        assert!(rel_a < 0.03, "area {} vs {}", stats.area, expected_a);
        // 每条三角形边恰好被两个三角形共享 → 水密流形
        let mut edge_count: HashMap<(u32, u32), usize> = HashMap::new();
        for t in &res.mesh.tris {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let key = if a < b { (a, b) } else { (b, a) };
                *edge_count.entry(key).or_default() += 1;
            }
        }
        assert!(
            edge_count.values().all(|&c| c == 2),
            "网格不是水密流形"
        );
        // 法线朝外：球面上的法线应与位置同向
        for (p, n) in res.mesh.positions.iter().zip(res.mesh.normals.iter()) {
            assert!(p.dot(*n) > 0.0);
        }
    }

    #[test]
    fn cube_mesh_is_closed() {
        let program = compile(&Arc::new(Sdf::Box(Vec3::splat(1.0)))).unwrap();
        let res = polygonize(&program, 48).unwrap();
        let stats = res.mesh.stats();
        // 体积接近 8
        assert!((stats.volume - 8.0).abs() < 0.6, "volume {}", stats.volume);
        let mut edge_count: HashMap<(u32, u32), usize> = HashMap::new();
        for t in &res.mesh.tris {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let key = if a < b { (a, b) } else { (b, a) };
                *edge_count.entry(key).or_default() += 1;
            }
        }
        assert!(edge_count.values().all(|&c| c == 2));
    }

    #[test]
    fn extraction_is_deterministic() {
        // 并行分层的顶点 / 面片顺序必须稳定，多次提取结果逐位一致
        let program = compile(&Arc::new(Sdf::Torus { big: 1.2, small: 0.35 })).unwrap();
        let a = polygonize(&program, 40).unwrap().mesh;
        let b = polygonize(&program, 40).unwrap().mesh;
        assert_eq!(a.positions.len(), b.positions.len());
        assert_eq!(a.tris.len(), b.tris.len());
        assert!(a.positions.iter().zip(b.positions.iter()).all(|(p, q)| p == q));
        assert_eq!(a.tris, b.tris);
        assert_eq!(a.quads, b.quads);
        assert_eq!(a.edges, b.edges);
        assert!(a.normals.iter().zip(b.normals.iter()).all(|(p, q)| p == q));
    }

    #[test]
    fn quads_and_triangles_stay_consistent() {
        let program = compile(&Arc::new(Sdf::Torus { big: 1.2, small: 0.35 })).unwrap();
        let m = polygonize(&program, 40).unwrap().mesh;
        assert!(!m.quads.is_empty());
        assert_eq!(m.quads.len() * 2, m.tris.len());
        assert_eq!(m.edges.len(), m.quads.len() * 4);
        // 每个四角面的两个三角面正是它的扇形拆分，且四点互异
        for (i, q) in m.quads.iter().enumerate() {
            let mut sorted = *q;
            sorted.sort_unstable();
            assert!(sorted.windows(2).all(|w| w[0] != w[1]), "四角面顶点应互异");
            assert_eq!(m.tris[2 * i], [q[0], q[1], q[2]]);
            assert_eq!(m.tris[2 * i + 1], [q[0], q[2], q[3]]);
        }
        // 四角面的边框边通常恰好被两个四角面共享；个别「棋盘型」歧义体素面会让 4 个四角面共用一条边
        // （Surface Nets 在鞍点附近的固有现象），因此要求每条边被偶数个四角面共享，且 99% 以上为 2。
        let mut edge_count: HashMap<(u32, u32), usize> = HashMap::new();
        for q in &m.quads {
            for k in 0..4 {
                let (a, b) = (q[k], q[(k + 1) % 4]);
                let key = if a < b { (a, b) } else { (b, a) };
                *edge_count.entry(key).or_default() += 1;
            }
        }
        let mut hist: HashMap<usize, usize> = HashMap::new();
        for &c in edge_count.values() {
            *hist.entry(c).or_default() += 1;
        }
        assert!(
            hist.keys().all(|&c| c % 2 == 0),
            "四角面网格存在奇数共享边（非封闭）：{hist:?}"
        );
        let shared_by_two = hist.get(&2).copied().unwrap_or(0);
        assert!(
            shared_by_two * 100 >= edge_count.len() * 99,
            "四角面封闭性不足：边共享次数分布 {hist:?}"
        );
        // 统计里同时给出三角面数与四角面数
        let st = m.stats();
        assert_eq!(st.quads, m.quads.len());
        assert_eq!(st.triangles, m.tris.len());
        // 线框边：四角面只有边框；三角面额外多出每条四边形的拆分对角线
        assert_eq!(m.wire_edges(FaceMode::Quads), m.edges);
        let tri_edges = m.wire_edges(FaceMode::Triangles);
        assert_eq!(tri_edges.len(), m.edges.len() + m.quads.len());
        let diag: Vec<[u32; 2]> = m.quads.iter().map(|q| [q[0], q[2]]).collect();
        assert_eq!(&tri_edges[m.edges.len()..], diag.as_slice());
        assert_eq!(m.face_count(FaceMode::Quads), m.quads.len());
        assert_eq!(m.face_count(FaceMode::Triangles), m.tris.len());
    }

    #[test]
    fn empty_intersection_is_error() {
        let root = Sdf::Intersect(
            Arc::new(Sdf::Sphere(1.0)),
            Arc::new(Sdf::Move(Arc::new(Sdf::Sphere(1.0)), Vec3::new(10.0, 0.0, 0.0))),
        );
        let program = compile(&Arc::new(root)).unwrap();
        let err = polygonize(&program, 32).unwrap_err();
        assert!(err.contains("模型为空"));
    }

    #[test]
    fn resolution_guard() {
        let p = sphere_program(1.0);
        assert!(polygonize(&p, 4).is_err());
        assert!(polygonize(&p, 5000).is_err());
    }
}