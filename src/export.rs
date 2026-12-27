//! 网格导出：二进制 / 文本 STL、OBJ（三角面或四角面）与 glTF 2.0 二进制（GLB）。

use crate::math::Vec3;
use crate::mesh::{FaceMode, Mesh};
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    StlBinary,
    StlAscii,
    Obj,
    Glb,
}

impl ExportFormat {
    pub fn label(self) -> &'static str {
        match self {
            ExportFormat::StlBinary => "STL（二进制）",
            ExportFormat::StlAscii => "STL（文本）",
            ExportFormat::Obj => "OBJ",
            ExportFormat::Glb => "glTF 2.0（GLB）",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::StlBinary | ExportFormat::StlAscii => "stl",
            ExportFormat::Obj => "obj",
            ExportFormat::Glb => "glb",
        }
    }

    pub fn from_path(path: &std::path::Path) -> ExportFormat {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("obj") => ExportFormat::Obj,
            Some("glb") => ExportFormat::Glb,
            Some("stl") => ExportFormat::StlBinary,
            _ => ExportFormat::StlBinary,
        }
    }
}

fn face_normal(p0: Vec3, p1: Vec3, p2: Vec3) -> Vec3 {
    (p1 - p0).cross(p2 - p0).normalized_or(Vec3::new(0.0, 0.0, 1.0))
}

pub fn stl_binary(mesh: &Mesh) -> Vec<u8> {
    let mut out = Vec::with_capacity(84 + mesh.tris.len() * 50);
    let mut header = [0u8; 80];
    let title = b"SDForge binary STL (Z-up, model units)";
    header[..title.len()].copy_from_slice(title);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(mesh.tris.len() as u32).to_le_bytes());
    for t in &mesh.tris {
        let p0 = mesh.positions[t[0] as usize];
        let p1 = mesh.positions[t[1] as usize];
        let p2 = mesh.positions[t[2] as usize];
        let n = face_normal(p0, p1, p2);
        for v in [n, p0, p1, p2] {
            out.extend_from_slice(&v.x.to_le_bytes());
            out.extend_from_slice(&v.y.to_le_bytes());
            out.extend_from_slice(&v.z.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out
}

pub fn stl_ascii(mesh: &Mesh) -> String {
    let mut s = String::with_capacity(mesh.tris.len() * 180);
    s.push_str("solid sdforge\n");
    for t in &mesh.tris {
        let p0 = mesh.positions[t[0] as usize];
        let p1 = mesh.positions[t[1] as usize];
        let p2 = mesh.positions[t[2] as usize];
        let n = face_normal(p0, p1, p2);
        let _ = writeln!(s, "  facet normal {:.6} {:.6} {:.6}", n.x, n.y, n.z);
        s.push_str("    outer loop\n");
        for p in [p0, p1, p2] {
            let _ = writeln!(s, "      vertex {:.6} {:.6} {:.6}", p.x, p.y, p.z);
        }
        s.push_str("    endloop\n");
        s.push_str("  endfacet\n");
    }
    s.push_str("endsolid sdforge\n");
    s
}

pub fn obj(mesh: &Mesh) -> String {
    obj_with_faces(mesh, FaceMode::Triangles)
}

/// 按指定面片类型导出 OBJ：三角面输出 `f a b c`，四角面输出 `f a b c d`（Surface Nets 原生四边形）。
pub fn obj_with_faces(mesh: &Mesh, faces: FaceMode) -> String {
    let mut s = String::with_capacity(mesh.positions.len() * 60 + mesh.tris.len() * 32);
    s.push_str("# SDForge OBJ export (Z-up, model units)\n");
    let _ = writeln!(
        s,
        "# faces: {}",
        match faces {
            FaceMode::Triangles => "triangles",
            FaceMode::Quads => "quads",
        }
    );
    s.push_str("o sdforge\n");
    for p in &mesh.positions {
        let _ = writeln!(s, "v {:.6} {:.6} {:.6}", p.x, p.y, p.z);
    }
    for n in &mesh.normals {
        let _ = writeln!(s, "vn {:.6} {:.6} {:.6}", n.x, n.y, n.z);
    }
    s.push_str("s 1\n");
    match faces {
        FaceMode::Triangles => {
            for t in &mesh.tris {
                let a = t[0] + 1;
                let b = t[1] + 1;
                let c = t[2] + 1;
                let _ = writeln!(s, "f {a}//{a} {b}//{b} {c}//{c}");
            }
        }
        FaceMode::Quads => {
            for q in &mesh.quads {
                let a = q[0] + 1;
                let b = q[1] + 1;
                let c = q[2] + 1;
                let d = q[3] + 1;
                let _ = writeln!(s, "f {a}//{a} {b}//{b} {c}//{c} {d}//{d}");
            }
        }
    }
    s
}

/// mesh 的 Z-up 坐标 → glTF 约定的 Y-up：绕 X 轴旋转 −90°，(x, y, z) → (x, z, −y)。
/// 这是纯旋转（行列式 +1），不改变三角形绕序与法线朝向。
#[inline]
fn to_gltf(v: Vec3) -> Vec3 {
    Vec3::new(v.x, v.z, -v.y)
}

fn push_f32(buf: &mut Vec<u8>, v: f32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

/// glTF 2.0 二进制（.glb），使用默认银灰材质。
pub fn glb(mesh: &Mesh) -> Vec<u8> {
    glb_with_color(mesh, [0.80, 0.80, 0.82])
}

/// glTF 2.0 二进制（.glb）：单个网格与图元，含 POSITION / NORMAL（float32）与
/// UNSIGNED_INT 索引，内嵌 PBR 材质；坐标转换为 Y-up。整个文件自包含，可直接拖入
/// Blender / 3D 查看器 / 网页 three.js 等。
pub fn glb_with_color(mesh: &Mesh, color: [f32; 3]) -> Vec<u8> {
    let nv = mesh.positions.len();
    let nt = mesh.tris.len();

    // ── 二进制缓冲：顶点位置 → 法线 → 索引（均为 4 字节对齐） ──
    let mut bin: Vec<u8> = Vec::with_capacity(nv * 24 + nt * 12 + 8);
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for p in &mesh.positions {
        let g = to_gltf(*p);
        min = [min[0].min(g.x), min[1].min(g.y), min[2].min(g.z)];
        max = [max[0].max(g.x), max[1].max(g.y), max[2].max(g.z)];
        push_f32(&mut bin, g.x);
        push_f32(&mut bin, g.y);
        push_f32(&mut bin, g.z);
    }
    if nv == 0 {
        min = [0.0; 3];
        max = [0.0; 3];
    }
    let pos_len = bin.len();
    for n in &mesh.normals {
        let g = to_gltf(*n);
        push_f32(&mut bin, g.x);
        push_f32(&mut bin, g.y);
        push_f32(&mut bin, g.z);
    }
    let norm_len = bin.len() - pos_len;
    let idx_offset = bin.len();
    for t in &mesh.tris {
        for i in t {
            bin.extend_from_slice(&i.to_le_bytes());
        }
    }
    let idx_len = bin.len() - idx_offset;
    while bin.len() % 4 != 0 {
        bin.push(0);
    }

    // ── JSON 描述 ──
    let mut json = String::with_capacity(1024);
    let _ = write!(
        json,
        concat!(
            "{{\"asset\":{{\"version\":\"2.0\",\"generator\":\"SDForge 0.1.0\"}},",
            "\"scene\":0,\"scenes\":[{{\"nodes\":[0]}}],",
            "\"nodes\":[{{\"mesh\":0,\"name\":\"SDForge\"}}],",
            "\"meshes\":[{{\"name\":\"sdforge\",\"primitives\":[{{",
            "\"attributes\":{{\"POSITION\":0,\"NORMAL\":1}},\"indices\":2,\"material\":0,\"mode\":4",
            "}}]}}],",
            "\"materials\":[{{\"name\":\"SDForge 材质\",\"pbrMetallicRoughness\":{{",
            "\"baseColorFactor\":[{:.4},{:.4},{:.4},1.0],\"metallicFactor\":0.0,\"roughnessFactor\":0.55",
            "}},\"doubleSided\":false}}],",
            "\"buffers\":[{{\"byteLength\":{}}}],",
            "\"bufferViews\":[",
            "{{\"buffer\":0,\"byteOffset\":0,\"byteLength\":{},\"target\":34962}},",
            "{{\"buffer\":0,\"byteOffset\":{},\"byteLength\":{},\"target\":34962}},",
            "{{\"buffer\":0,\"byteOffset\":{},\"byteLength\":{},\"target\":34963}}",
            "],",
            "\"accessors\":[",
            "{{\"bufferView\":0,\"componentType\":5126,\"count\":{},\"type\":\"VEC3\",\"min\":[{:.6},{:.6},{:.6}],\"max\":[{:.6},{:.6},{:.6}]}},",
            "{{\"bufferView\":1,\"componentType\":5126,\"count\":{},\"type\":\"VEC3\"}},",
            "{{\"bufferView\":2,\"componentType\":5125,\"count\":{},\"type\":\"SCALAR\"}}",
            "]}}"
        ),
        color[0],
        color[1],
        color[2],
        bin.len(),
        pos_len,
        pos_len,
        norm_len,
        idx_offset,
        idx_len,
        nv,
        min[0],
        min[1],
        min[2],
        max[0],
        max[1],
        max[2],
        nv,
        nt * 3,
    );

    // ── GLB 封装：头部 + JSON 块（空格补齐 4 字节）+ BIN 块 ──
    const MAGIC: u32 = 0x4654_6C67; // "glTF"
    const CHUNK_JSON: u32 = 0x4E4F_534A; // "JSON"
    const CHUNK_BIN: u32 = 0x004E_4942; // "BIN\0"
    let mut json_bytes = json.into_bytes();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&MAGIC.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
    out.extend_from_slice(&bin);
    out
}

pub fn export(mesh: &Mesh, format: ExportFormat) -> Vec<u8> {
    match format {
        ExportFormat::StlBinary => stl_binary(mesh),
        ExportFormat::StlAscii => stl_ascii(mesh).into_bytes(),
        ExportFormat::Obj => obj(mesh).into_bytes(),
        ExportFormat::Glb => glb(mesh),
    }
}

/// 按指定面片类型导出：仅 OBJ 区分三角面 / 四角面；STL 与 glTF 2.0（GLB）规范只支持三角面，
/// 这两种格式始终输出三角化结果（不受 `faces` 影响）。
pub fn export_with_faces(mesh: &Mesh, format: ExportFormat, faces: FaceMode) -> Vec<u8> {
    match format {
        ExportFormat::Obj => obj_with_faces(mesh, faces).into_bytes(),
        other => export(mesh, other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytecode::compile;
    use crate::mesh::polygonize;
    use crate::sdf::Sdf;
    use std::sync::Arc;

    fn tetra() -> Mesh {
        let p = compile(&Arc::new(Sdf::Sphere(1.0))).unwrap();
        polygonize(&p, 24).unwrap().mesh
    }

    #[test]
    fn binary_stl_layout() {
        let m = tetra();
        let bytes = stl_binary(&m);
        assert_eq!(bytes.len(), 84 + m.tris.len() * 50);
        let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]);
        assert_eq!(count as usize, m.tris.len());
    }

    #[test]
    fn ascii_stl_and_obj_have_all_faces() {
        let m = tetra();
        let stl = stl_ascii(&m);
        assert_eq!(stl.matches("facet normal").count(), m.tris.len());
        assert!(stl.ends_with("endsolid sdforge\n"));
        let o = obj(&m);
        assert_eq!(o.lines().filter(|l| l.starts_with("v ")).count(), m.positions.len());
        assert_eq!(o.lines().filter(|l| l.starts_with("vn ")).count(), m.normals.len());
        assert_eq!(o.lines().filter(|l| l.starts_with("f ")).count(), m.tris.len());
        // 默认 obj 与显式三角面模式完全一致
        assert_eq!(obj_with_faces(&m, FaceMode::Triangles), o);
    }

    #[test]
    fn quad_obj_export_uses_quad_faces() {
        let m = tetra();
        assert!(!m.quads.is_empty());
        let o = obj_with_faces(&m, FaceMode::Quads);
        assert!(o.contains("# faces: quads"));
        let faces: Vec<&str> = o.lines().filter(|l| l.starts_with("f ")).collect();
        assert_eq!(faces.len(), m.quads.len());
        assert!(faces.iter().all(|l| l.split_whitespace().count() == 5), "每个面应有 4 个顶点");
        let q = m.quads[0];
        let expect = format!(
            "f {}//{} {}//{} {}//{} {}//{}",
            q[0] + 1,
            q[0] + 1,
            q[1] + 1,
            q[1] + 1,
            q[2] + 1,
            q[2] + 1,
            q[3] + 1,
            q[3] + 1
        );
        assert_eq!(faces[0], expect);
        // 顶点与法线数量不变
        assert_eq!(o.lines().filter(|l| l.starts_with("v ")).count(), m.positions.len());
        assert_eq!(o.lines().filter(|l| l.starts_with("vn ")).count(), m.normals.len());
        // STL / GLB 规范只支持三角面：四角面模式下仍输出三角化结果
        assert_eq!(
            export_with_faces(&m, ExportFormat::StlBinary, FaceMode::Quads),
            stl_binary(&m)
        );
        assert_eq!(
            export_with_faces(&m, ExportFormat::StlAscii, FaceMode::Quads),
            stl_ascii(&m).into_bytes()
        );
        assert_eq!(export_with_faces(&m, ExportFormat::Glb, FaceMode::Quads), glb(&m));
        assert_eq!(
            export_with_faces(&m, ExportFormat::Obj, FaceMode::Quads),
            o.as_bytes()
        );
    }

    #[test]
    fn glb_is_well_formed_and_matches_mesh() {
        let m = tetra();
        let bytes = glb_with_color(&m, [0.2, 0.4, 0.6]);
        assert_eq!(&bytes[0..4], b"glTF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 2);
        assert_eq!(
            u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize,
            bytes.len()
        );
        let jlen = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        assert_eq!(&bytes[16..20], b"JSON");
        assert_eq!(jlen % 4, 0);
        let json = std::str::from_utf8(&bytes[20..20 + jlen]).unwrap();
        assert!(json.contains("\"version\":\"2.0\""));
        assert!(json.contains("\"POSITION\":0"));
        assert!(json.contains("\"baseColorFactor\":[0.2000,0.4000,0.6000,1.0]"));
        let j = 20 + jlen;
        let blen = u32::from_le_bytes(bytes[j..j + 4].try_into().unwrap()) as usize;
        assert_eq!(&bytes[j + 4..j + 8], b"BIN\0");
        let bin = &bytes[j + 8..j + 8 + blen];
        assert_eq!(bin.len() % 4, 0);
        let nv = m.positions.len();
        let nt = m.tris.len();
        // 位置已转换为 Y-up：(x, y, z) → (x, z, −y)
        let p0 = m.positions[0];
        let x = f32::from_le_bytes(bin[0..4].try_into().unwrap());
        let y = f32::from_le_bytes(bin[4..8].try_into().unwrap());
        let z = f32::from_le_bytes(bin[8..12].try_into().unwrap());
        assert!((x - p0.x).abs() < 1e-6 && (y - p0.z).abs() < 1e-6 && (z + p0.y).abs() < 1e-6);
        // 法线起点
        let noff = nv * 12;
        let n0 = m.normals[0];
        let nx = f32::from_le_bytes(bin[noff..noff + 4].try_into().unwrap());
        let ny = f32::from_le_bytes(bin[noff + 4..noff + 8].try_into().unwrap());
        let nz = f32::from_le_bytes(bin[noff + 8..noff + 12].try_into().unwrap());
        assert!((nx - n0.x).abs() < 1e-6 && (ny - n0.z).abs() < 1e-6 && (nz + n0.y).abs() < 1e-6);
        // 索引起点
        let ioff = nv * 24;
        let idx: Vec<u32> = (0..3)
            .map(|k| {
                u32::from_le_bytes(bin[ioff + k * 4..ioff + k * 4 + 4].try_into().unwrap())
            })
            .collect();
        assert_eq!(idx, m.tris[0].to_vec());
        // JSON 中的计数
        assert!(json.contains(&format!("\"count\":{nv},\"type\":\"VEC3\"")));
        assert!(json.contains(&format!("\"count\":{},\"type\":\"SCALAR\"", nt * 3)));
        // 格式分派
        assert_eq!(
            ExportFormat::from_path(std::path::Path::new("a.glb")),
            ExportFormat::Glb
        );
        assert_eq!(ExportFormat::Glb.extension(), "glb");
        assert!(export(&m, ExportFormat::Glb).starts_with(b"glTF"));
    }
}