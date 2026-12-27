//! SDForge 命令行工具：构建模型、导出 STL / OBJ / GLB、渲染预览图、检查语法、列出 geoFunc 内置函数。

use clap::{Parser, Subcommand};
use sdforge::eval::BUILTIN_DOCS;
use sdforge::examples::EXAMPLES;
use sdforge::export::{self, ExportFormat};
use sdforge::mesh::FaceMode;
use sdforge::render::{Camera, MATERIALS, RenderOptions, ShadeMode, material_color};
use sdforge::{BuildOutput, build, check};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Parser)]
#[command(
    name = "sdforge-cli",
    version,
    about = "SDForge · 3D 模型生成器命令行工具",
    long_about = "用集合语言 geoFunc 生成三维模型：\n  sdforge-cli build model.geo -o model.stl --res 160 --preview model.png"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 构建模型并导出 STL / OBJ / GLB（由输出扩展名决定），可选渲染预览图
    Build {
        /// 输入的 .geo 源码文件
        file: PathBuf,
        /// 输出文件（.stl、.obj 或 .glb）；缺省为与输入同名的 .stl
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// 网格分辨率：最长边的体素格数（8 ~ 384，越大越精细也越慢）
        #[arg(long, default_value_t = 128)]
        res: u32,
        /// 输出文本格式 STL（默认二进制 STL）
        #[arg(long)]
        ascii: bool,
        /// 面片类型：tri（三角面）/ quad（四角面：OBJ 按四边形面导出，线框预览不画对角线；STL / GLB 始终三角化）
        #[arg(long, default_value = "tri", value_parser = parse_faces)]
        faces: FaceMode,
        /// 同时渲染一张预览 PNG
        #[arg(long)]
        preview: Option<PathBuf>,
        /// 预览图宽度（像素）
        #[arg(long, default_value_t = 1280)]
        width: u32,
        /// 预览图高度（像素）
        #[arg(long, default_value_t = 900)]
        height: u32,
        /// 材质编号（0 陶土橙 / 1 钴蓝 / 2 青瓷 / 3 紫晶 / 4 银灰）
        #[arg(long, default_value_t = 0)]
        material: usize,
        /// 着色模式：solid（实体）/ wire（线框）/ both（实体 + 边线）
        #[arg(long, default_value = "both")]
        mode: String,
        /// 预览相机俯仰角（度）
        #[arg(long, default_value_t = 26.0)]
        pitch: f32,
        /// 预览相机方位角（度）
        #[arg(long, default_value_t = -56.0)]
        yaw: f32,
        /// 预览图不显示地面网格
        #[arg(long)]
        no_grid: bool,
    },
    /// 只做语法 / 类型检查，不网格化（很快）
    Check {
        /// 输入的 .geo 源码文件
        file: PathBuf,
    },
    /// 构建并打印网格统计（不写模型文件）
    Info {
        /// 输入的 .geo 源码文件
        file: PathBuf,
        /// 网格分辨率
        #[arg(long, default_value_t = 128)]
        res: u32,
    },
    /// 列出全部内置函数与语法速查
    List,
    /// 把内置示例 .geo 导出到指定目录
    Examples {
        /// 输出目录
        #[arg(default_value = "sdforge-examples")]
        dir: PathBuf,
    },
}

fn main() {
    let cli = Cli::parse();
    if let Err(err) = run(cli) {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

fn read_source(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("无法读取文件 {}：{e}", path.display()))
}

/// 解析 `--faces`：tri / triangle / 三角面 或 quad / 四角面。
fn parse_faces(s: &str) -> Result<FaceMode, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "tri" | "triangle" | "triangles" | "三角" | "三角面" => Ok(FaceMode::Triangles),
        "quad" | "quads" | "四角" | "四角面" => Ok(FaceMode::Quads),
        other => Err(format!(
            "未知的 --faces 取值 `{other}`：可选 tri（三角面）或 quad（四角面）"
        )),
    }
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.cmd {
        Cmd::Build {
            file,
            out,
            res,
            ascii,
            faces,
            preview,
            width,
            height,
            material,
            mode,
            pitch,
            yaw,
            no_grid,
        } => {
            let source = read_source(&file)?;
            let out = out.unwrap_or_else(|| file.with_extension("stl"));
            let src_path = file.to_string_lossy().to_string();
            let t0 = Instant::now();
            let output = build(&source, res).map_err(|d| d.render(&source))?;

            let mut format = ExportFormat::from_path(&out);
            if ascii && matches!(format, ExportFormat::StlBinary | ExportFormat::StlAscii) {
                format = ExportFormat::StlAscii;
            }
            let bytes = match format {
                // GLB 内嵌材质颜色：与 --material 选定的材质保持一致
                ExportFormat::Glb => export::glb_with_color(&output.mesh, material_color(material)),
                // OBJ 跟随 --faces（三角面 / 四角面）；STL 与 GLB 规范只支持三角面
                ExportFormat::Obj => export::obj_with_faces(&output.mesh, faces).into_bytes(),
                _ => export::export(&output.mesh, format),
            };
            if let Some(parent) = out.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("无法创建目录 {}：{e}", parent.display()))?;
                }
            }
            std::fs::write(&out, &bytes)
                .map_err(|e| format!("无法写入 {}：{e}", out.display()))?;

            println!("已生成模型：{src_path}");
            print_stats(&output);
            let face_note = match (format, faces) {
                (ExportFormat::Obj, FaceMode::Quads) => "，四角面",
                (ExportFormat::Obj, FaceMode::Triangles) => "，三角面",
                _ => "",
            };
            println!(
                "  模型输出 {}（{}，{}{}）",
                out.display(),
                format.label(),
                human_bytes(bytes.len() as u64),
                face_note
            );
            if faces == FaceMode::Quads {
                match format {
                    ExportFormat::Obj => {}
                    ExportFormat::Glb => println!(
                        "  提示     glTF 2.0 只支持三角面，已按三角化结果导出（顶点与四角面网格完全一致）"
                    ),
                    _ => println!(
                        "  提示     STL 只支持三角面，已按三角化结果导出（顶点与四角面网格完全一致）"
                    ),
                }
            }

            if let Some(png) = preview {
                let t_render = Instant::now();
                let rgba = render_preview(
                    &output, width, height, material, &mode, faces, yaw, pitch, no_grid,
                );
                let render_ms = t_render.elapsed().as_secs_f32() * 1000.0;
                if let Some(parent) = png.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("无法创建目录 {}：{e}", parent.display()))?;
                    }
                }
                let t_encode = Instant::now();
                let img = image::RgbaImage::from_raw(width, height, rgba)
                    .ok_or_else(|| "预览图缓冲区尺寸不一致".to_string())?;
                img.save(&png)
                    .map_err(|e| format!("无法保存预览图 {}：{e}", png.display()))?;
                let encode_ms = t_encode.elapsed().as_secs_f32() * 1000.0;
                println!(
                    "  预览图   {}（{}×{}，2× 超采样；渲染 {:.0} ms · 编码保存 {:.0} ms）",
                    png.display(),
                    width,
                    height,
                    render_ms,
                    encode_ms
                );
            }
            println!("  总耗时   {:.0} ms（含导出与渲染）", t0.elapsed().as_secs_f32() * 1000.0);
            Ok(())
        }
        Cmd::Check { file } => {
            let source = read_source(&file)?;
            let t0 = Instant::now();
            let info = check(&source).map_err(|d| d.render(&source))?;
            let b = info.bbox;
            println!("检查通过：{}", file.display());
            println!(
                "  包围盒  [{:.3}, {:.3}, {:.3}] .. [{:.3}, {:.3}, {:.3}]（尺寸 {:.3} × {:.3} × {:.3}）",
                b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z, b.size().x, b.size().y, b.size().z
            );
            println!("  字节码  {} 条指令 · 检查耗时 {:.1} ms", info.instructions, t0.elapsed().as_secs_f32() * 1000.0);
            Ok(())
        }
        Cmd::Info { file, res } => {
            let source = read_source(&file)?;
            let target = file.to_string_lossy().to_string();
            let output = build(&source, res).map_err(|d| d.render(&source))?;
            println!("模型：{target}");
            print_stats(&output);
            Ok(())
        }
        Cmd::List => {
            print_builtin_list();
            Ok(())
        }
        Cmd::Examples { dir } => {
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("无法创建目录 {}：{e}", dir.display()))?;
            for (i, ex) in EXAMPLES.iter().enumerate() {
                let name = format!("{:02}_{}.geo", i + 1, ex.id);
                let path = dir.join(&name);
                std::fs::write(&path, ex.code)
                    .map_err(|e| format!("无法写入 {}：{e}", path.display()))?;
                println!("{:>2}. {:<8} {}  →  {}", i + 1, ex.name, ex.description, path.display());
            }
            println!("共导出 {} 个示例到 {}", EXAMPLES.len(), dir.display());
            Ok(())
        }
    }
}

fn render_preview(
    output: &BuildOutput,
    width: u32,
    height: u32,
    material: usize,
    mode: &str,
    faces: FaceMode,
    yaw: f32,
    pitch: f32,
    no_grid: bool,
) -> Vec<u8> {
    let aspect = width as f32 / height.max(1) as f32;
    let mut cam = Camera::default_for(output.stats.bounds, aspect);
    cam.yaw = yaw.to_radians();
    cam.pitch = pitch.to_radians();
    let shade = match mode.to_ascii_lowercase().as_str() {
        "solid" => ShadeMode::Solid,
        "wire" => ShadeMode::Wire,
        _ => ShadeMode::SolidWire,
    };
    let mut opts = RenderOptions::new(width, height, cam);
    opts.material = material_color(material);
    opts.mode = shade;
    opts.faces = faces;
    opts.show_grid = !no_grid;
    opts.supersample = 2;
    sdforge::render::render(&output.mesh, &opts)
}

fn print_stats(output: &BuildOutput) {
    let s = &output.stats;
    let b = s.bounds;
    let t = &output.timings;
    println!("  分辨率   {}（最长边 {} 个采样格）", output.resolution, output.resolution);
    println!("  顶点     {}", fmt_int(s.vertices));
    println!("  三角形   {}", fmt_int(s.triangles));
    println!("  四角面   {}", fmt_int(s.quads));
    println!(
        "  边线     {}（四角面边框，不含三角化对角线）",
        fmt_int(s.edges)
    );
    println!(
        "  包围盒   [{:.3}, {:.3}, {:.3}] .. [{:.3}, {:.3}, {:.3}]（尺寸 {:.3} × {:.3} × {:.3}）",
        b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z, b.size().x, b.size().y, b.size().z
    );
    println!("  表面积   {:.3}", s.area);
    println!("  体积     {:.3}", s.volume);
    println!(
        "  耗时     {:.0} ms（求值 {:.1} ms · 采样 {:.0} ms · 提取 {:.0} ms）",
        t.total_ms, t.eval_ms, t.sample_ms, t.extract_ms
    );
}

fn print_builtin_list() {
    println!("geoFunc 内置函数速查（{} 条）", BUILTIN_DOCS.len());
    let mut current = "";
    for doc in BUILTIN_DOCS {
        if doc.category != current {
            current = doc.category;
            println!("\n【{current}】");
        }
        println!("  {:<36} {}", doc.signature, doc.summary);
        if !doc.example.is_empty() {
            println!("  {:<36} 例：{}", "", doc.example);
        }
    }
    println!("\n材质：");
    for (i, (name, _)) in MATERIALS.iter().enumerate() {
        println!("  {i} = {name}");
    }
}

fn fmt_int(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn human_bytes(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.2} MB", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{n} B")
    }
}