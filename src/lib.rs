//! SDForge —— 基于几何语言 geoFunc（SDF 距离场 + 集合运算）与 Rust 的 3D 模型生成引擎。
//!
//! 流水线：源码 → 词法 / 语法分析 → 求值得到 SDF 树 → 编译为线性字节码 →
//! 在自适应网格上采样 → Surface Nets 提取封闭网格（同时保留四角面与三角化结果）→
//! 导出 STL / OBJ / GLB / 预览图。
//!
//! 对外主要入口：[`check`]、[`build`]、[`build_mesh`]，以及 [`Diag`] 诊断渲染。

pub mod ast;
pub mod bytecode;
pub mod eval;
pub mod examples;
pub mod export;
pub mod lexer;
pub mod math;
pub mod mesh;
pub mod parser;
pub mod render;
pub mod sdf;

use crate::bytecode::CompiledSdf;
use crate::lexer::{LineMap, Span};
use crate::math::Aabb;
use crate::mesh::{Mesh, MeshStats};
use std::time::Instant;

pub use bytecode::CompiledSdf as Compiled;
pub use eval::EvalError;
pub use mesh::FaceMode;

/// 带源码位置的诊断信息。
#[derive(Clone, Debug)]
pub struct Diag {
    pub message: String,
    pub span: Option<Span>,
    pub line: Option<usize>,
    pub col: Option<usize>,
}

impl Diag {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            span: None,
            line: None,
            col: None,
        }
    }

    /// 生成带行号、源码行与 ^^^ 指示的完整错误文本。
    pub fn render(&self, source: &str) -> String {
        let (Some(line), Some(col)) = (self.line, self.col) else {
            return format!("错误：{}", self.message);
        };
        let lm = LineMap::new(source);
        let (ls, le) = lm.line_range(source, line - 1);
        let line_text = source[ls..le].trim_end_matches(['\n', '\r']);
        let line_no = line.to_string();
        let pad = " ".repeat(line_no.len());
        let mut out = format!(
            "错误（第 {line} 行，第 {col} 列）：{}\n{pad} |\n{line_no} | {line_text}\n{pad} | ",
            self.message
        );
        let (caret_start, caret_len) = match self.span {
            Some(sp) => {
                let a = sp.start.clamp(ls, le);
                let b = sp.end.clamp(a, le);
                let cs = source[ls..a].chars().count();
                let cl = source[a..b].chars().count().max(1);
                (cs, cl)
            }
            None => (col.saturating_sub(1), 1),
        };
        out.push_str(&" ".repeat(caret_start));
        out.push_str(&"^".repeat(caret_len));
        out
    }
}

fn make_diag(source: &str, message: impl Into<String>, span: Option<Span>) -> Diag {
    let (line, col) = match span {
        Some(sp) => {
            let lm = LineMap::new(source);
            let (l, c) = lm.line_col(source, sp.start);
            (Some(l), Some(c))
        }
        None => (None, None),
    };
    Diag {
        message: message.into(),
        span,
        line,
        col,
    }
}

/// 仅做语法 / 类型 / 编译检查（不网格化），返回包围盒与字节码规模。
#[derive(Clone, Debug)]
pub struct CheckInfo {
    pub bbox: Aabb,
    pub instructions: usize,
}

pub fn check(source: &str) -> Result<CheckInfo, Diag> {
    let ast = parser::parse_program(source)
        .map_err(|e| make_diag(source, e.message, Some(e.span)))?;
    let compiled = eval::evaluate_program(&ast).map_err(|e| make_diag(source, e.message, e.span))?;
    Ok(CheckInfo {
        bbox: compiled.bbox,
        instructions: compiled.instruction_count(),
    })
}

#[derive(Clone, Debug, Default)]
pub struct Timings {
    pub eval_ms: f32,
    pub sample_ms: f32,
    pub extract_ms: f32,
    pub total_ms: f32,
}

#[derive(Clone)]
pub struct BuildOutput {
    pub compiled: CompiledSdf,
    pub mesh: Mesh,
    pub stats: MeshStats,
    pub timings: Timings,
    /// 实际使用的分辨率（最长边体素格数）。
    pub resolution: u32,
}

impl std::fmt::Debug for BuildOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuildOutput")
            .field("stats", &self.stats)
            .field("timings", &self.timings)
            .finish()
    }
}

/// 解析 → 求值 → 编译 → 网格化，返回完整构建产物。
pub fn build(source: &str, resolution: u32) -> Result<BuildOutput, Diag> {
    let t0 = Instant::now();
    let ast = parser::parse_program(source)
        .map_err(|e| make_diag(source, e.message, Some(e.span)))?;
    let compiled = eval::evaluate_program(&ast).map_err(|e| make_diag(source, e.message, e.span))?;
    let eval_ms = t0.elapsed().as_secs_f32() * 1000.0;
    let extract = mesh::polygonize(&compiled, resolution).map_err(Diag::plain)?;
    let stats = extract.mesh.stats();
    let timings = Timings {
        eval_ms,
        sample_ms: extract.sample_ms,
        extract_ms: extract.extract_ms,
        total_ms: t0.elapsed().as_secs_f32() * 1000.0,
    };
    Ok(BuildOutput {
        compiled,
        mesh: extract.mesh,
        stats,
        timings,
        resolution,
    })
}

/// 只要网格（命令行 / 测试用）。
pub fn build_mesh(source: &str, resolution: u32) -> Result<Mesh, Diag> {
    build(source, resolution).map(|o| o.mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_has_line_and_caret() {
        let src = "let a = 1;\nsphere(1) + 2\n";
        let err = check(src).unwrap_err();
        let text = err.render(src);
        assert!(text.contains("第 2 行"), "{text}");
        assert!(text.contains("sphere(1) + 2"), "{text}");
        assert!(text.contains('^'), "{text}");
    }

    #[test]
    fn check_reports_bbox() {
        let info = check("box(2, 4, 6).move(0, 0, 1)").unwrap();
        assert!((info.bbox.size().x - 2.0).abs() < 1e-6);
        assert!((info.bbox.max.z - 4.0).abs() < 1e-6);
        assert!(info.instructions > 0);
    }

    #[test]
    fn build_pipeline_works() {
        let out = build("sphere(1)", 32).unwrap();
        assert!(out.stats.triangles > 100);
        assert!(out.stats.quads > 50);
        assert_eq!(out.stats.quads * 2, out.stats.triangles);
        assert_eq!(out.mesh.face_count(FaceMode::Quads), out.stats.quads);
        assert_eq!(out.mesh.face_count(FaceMode::Triangles), out.stats.triangles);
        assert!(out.stats.volume > 3.5);
        assert!(out.timings.total_ms >= 0.0);
    }
}