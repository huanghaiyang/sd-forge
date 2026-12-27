//! SDForge 主界面：左侧控制面板 + 中间语法高亮代码编辑器 + 右侧 3D 实时视口。

use crate::ui::highlight;
use crate::ui::theme;
use eframe::egui::{
    self, Align2, Color32, Context, Frame, Layout, Margin, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Ui,
};
use sdforge::eval::BUILTIN_DOCS;
use sdforge::examples::EXAMPLES;
use sdforge::export::{self, ExportFormat};
use sdforge::math::Vec3;
use sdforge::render::{self, Camera, RenderOptions, ShadeMode, MATERIALS};
use sdforge::{BuildOutput, Diag, FaceMode};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// 编辑后自动生成前等待的防抖时间。
const AUTO_DEBOUNCE: Duration = Duration::from_millis(320);
/// 交互（拖动 / 缩放）结束后，延迟多久重绘全分辨率画面。
const FINE_DELAY: Duration = Duration::from_millis(160);
/// 分辨率上下限与默认值（上限与 CLI 一致：最长边 384 个体素格）。
const RES_MIN: u32 = 24;
const RES_MAX: u32 = 384;
const RES_DEFAULT: u32 = 128;
/// 分辨率快捷档位（两行五列）：从 32 到 384，兼顾低面数快速预览与高精度细节。
const RES_PRESETS: [u32; 10] = [32, 48, 64, 96, 128, 160, 192, 256, 320, 384];
/// 每行档位按钮数量。
const RES_PRESET_COLS: usize = 5;

/// 新建模型的默认源码。
const NEW_TEMPLATE: &str = "\
// geoFunc 新模型：最后一条语句的值就是生成的模型
let body = roundBox(2.4, 2.4, 0.6, 0.22);
let boss = cylinder(0.72, 1.5).move(0, 0, 0.75);
smoothUnion(body, boss, 0.24) - cylinder(0.34, 3.0).move(0, 0, 0.95);
";

/// 视图预设：(名称, 方位角°, 俯仰角°)。第一个同时复位取景。
const VIEW_PRESETS: [(&str, f32, f32); 4] = [
    ("等轴测", -56.0, 26.0),
    ("前视", -90.0, 0.0),
    ("顶视", -90.0, 83.0),
    ("右视", 0.0, 0.0),
];

// ── 后台构建通道 ─────────────────────────────────────────────────────────

struct Job {
    id: u64,
    source: String,
    resolution: u32,
}

struct BuildDone {
    id: u64,
    result: Result<BuildOutput, Diag>,
}

enum ExportMsg {
    Preview(Result<(PathBuf, u32, u32), String>),
}

struct Built {
    output: BuildOutput,
    rev: u64,
}

/// 一次视口渲染的输入签名；任何一项变化都会触发重新渲染。
#[derive(Clone, PartialEq)]
struct RenderSig {
    rev: u64,
    w: u32,
    h: u32,
    tx: u32,
    ty: u32,
    tz: u32,
    yaw: u32,
    pitch: u32,
    dist: u32,
    material: usize,
    mode: u8,
    faces: u8,
    grid: bool,
}

pub struct App {
    // ── 源码与文件 ──
    source: String,
    /// 上次打开 / 保存 / 载入示例时的源码快照（用于判断是否有未保存修改）。
    baseline: String,
    file_path: Option<PathBuf>,
    example_idx: Option<usize>,

    // ── 构建参数 ──
    resolution: u32,
    auto_build: bool,
    needs_build: bool,
    edited_at: Option<Instant>,
    immediate_build: bool,

    // ── 构建结果与状态 ──
    built: Option<Built>,
    rev: u64,
    error: Option<Diag>,
    fit_on_next_build: bool,
    fit_pending: bool,
    view_aspect: f32,

    // ── 后台线程 ──
    job_tx: Sender<Job>,
    done_rx: Receiver<BuildDone>,
    in_flight: Option<u64>,
    pending_job: Option<Job>,
    job_seq: u64,
    latest_requested: u64,
    export_tx: Sender<ExportMsg>,
    export_rx: Receiver<ExportMsg>,

    // ── 视口与渲染 ──
    camera: Camera,
    material: usize,
    mode: ShadeMode,
    /// 当前面片类型：三角面 / 四角面（影响线框显示、统计与 OBJ 导出；网格本身两者都保留）。
    faces: FaceMode,
    show_grid: bool,
    texture: Option<TextureHandle>,
    render_sig: Option<RenderSig>,
    /// 最近一次视口渲染耗时（毫秒）。
    render_ms: f32,
    fine_due: Option<Instant>,
    pan_dragging: bool,

    // ── 编辑器游标（上一帧） ──
    cursor_line: usize,
    cursor_col: usize,

    // ── 语言速查窗口 ──
    show_docs: bool,
    docs_query: String,
    docs_cat: usize,

    // ── 其他界面状态 ──
    toast: Option<(String, Instant)>,

    // ── 自检截图（仅当环境变量 SDFORGE_SHOT 指向 PNG 路径时启用） ──
    shot_path: Option<PathBuf>,
    shot_frames: u32,
    shot_requested: bool,
    shot_done: Arc<AtomicBool>,
    /// 自检截图时把左侧滚动面板滚到指定偏移（环境变量 `SDFORGE_SIDE_SCROLL`，仅截图模式生效）。
    shot_side_scroll: Option<f32>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_file: Option<PathBuf>) -> Self {
        let ctx = cc.egui_ctx.clone();

        // 初始源码：命令行文件 > SDFORGE_EXAMPLE 指定示例 > 默认示例
        let mut example_idx: Option<usize> = Some(0);
        let mut file_path: Option<PathBuf> = None;
        let mut source = EXAMPLES[0].code.to_string();
        if let Ok(id) = std::env::var("SDFORGE_EXAMPLE") {
            if let Some(i) = EXAMPLES.iter().position(|e| e.id == id.trim()) {
                example_idx = Some(i);
                source = EXAMPLES[i].code.to_string();
            }
        }
        if let Some(path) = initial_file {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    source = text;
                    example_idx = None;
                    file_path = Some(path);
                }
                Err(e) => eprintln!("无法读取 {}：{e}", path.display()),
            }
        }

        let resolution = std::env::var("SDFORGE_RES")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(RES_DEFAULT)
            .clamp(RES_MIN, RES_MAX);

        let material = std::env::var("SDFORGE_MATERIAL")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(MATERIALS.len() - 1);

        let mode = match std::env::var("SDFORGE_MODE").as_deref() {
            Ok("solid") => ShadeMode::Solid,
            Ok("wire") => ShadeMode::Wire,
            _ => ShadeMode::SolidWire,
        };
        let faces = match std::env::var("SDFORGE_FACES").as_deref() {
            Ok("quad") | Ok("quads") | Ok("四角面") => FaceMode::Quads,
            _ => FaceMode::Triangles,
        };
        let show_grid = std::env::var("SDFORGE_GRID").as_deref() != Ok("0");
        let show_docs = std::env::var("SDFORGE_DOCS").as_deref() == Ok("1");
        let docs_query = std::env::var("SDFORGE_DOCS_Q").unwrap_or_default();

        let (job_tx, job_rx) = channel::<Job>();
        let (done_tx, done_rx) = channel::<BuildDone>();
        std::thread::spawn(move || {
            while let Ok(job) = job_rx.recv() {
                let result = sdforge::build(&job.source, job.resolution);
                if done_tx.send(BuildDone { id: job.id, result }).is_err() {
                    break;
                }
            }
        });
        let (export_tx, export_rx) = channel::<ExportMsg>();

        // 立即启动首个构建任务
        let first = Job {
            id: 1,
            source: source.clone(),
            resolution,
        };
        let _ = job_tx.send(first);

        let baseline = source.clone();
        let shot_path = std::env::var_os("SDFORGE_SHOT").map(PathBuf::from);
        let shot_side_scroll = shot_path.as_ref().and_then(|_| {
            std::env::var("SDFORGE_SIDE_SCROLL")
                .ok()
                .and_then(|v| v.trim().parse::<f32>().ok())
        });

        let app = Self {
            source,
            baseline,
            file_path,
            example_idx,
            resolution,
            auto_build: true,
            needs_build: false,
            edited_at: None,
            immediate_build: false,
            built: None,
            rev: 0,
            error: None,
            fit_on_next_build: true,
            fit_pending: true,
            view_aspect: 1.35,
            job_tx,
            done_rx,
            in_flight: Some(1),
            pending_job: None,
            job_seq: 1,
            latest_requested: 1,
            export_tx,
            export_rx,
            camera: Camera {
                target: Vec3::ZERO,
                yaw: (-56.0f32).to_radians(),
                pitch: (26.0f32).to_radians(),
                distance: 5.0,
                fov_deg: 34.0,
            },
            material,
            mode,
            faces,
            show_grid,
            texture: None,
            render_sig: None,
            render_ms: 0.0,
            fine_due: None,
            pan_dragging: false,
            cursor_line: 1,
            cursor_col: 1,
            show_docs,
            docs_query,
            docs_cat: 0,
            toast: None,
            shot_path,
            shot_frames: 0,
            shot_requested: false,
            shot_done: Arc::new(AtomicBool::new(false)),
            shot_side_scroll,
        };
        ctx.request_repaint();
        app
    }

    // ── 后台任务与构建状态 ────────────────────────────────────────────

    fn busy(&self) -> bool {
        self.in_flight.is_some() || self.pending_job.is_some()
    }

    fn poll_channels(&mut self, _ctx: &Context) {
        while let Ok(done) = self.done_rx.try_recv() {
            self.in_flight = None;
            if let Some(job) = self.pending_job.take() {
                self.in_flight = Some(job.id);
                let _ = self.job_tx.send(job);
            }
            if done.id == self.latest_requested {
                self.apply_build(done.result);
            }
        }
        while let Ok(msg) = self.export_rx.try_recv() {
            match msg {
                ExportMsg::Preview(Ok((path, w, h))) => {
                    self.toast(format!("已导出预览图 {w}×{h}：{}", path.display()));
                }
                ExportMsg::Preview(Err(e)) => self.toast(format!("导出预览图失败：{e}")),
            }
        }
    }

    fn request_build(&mut self, ctx: &Context) {
        self.job_seq += 1;
        let id = self.job_seq;
        self.latest_requested = id;
        let job = Job {
            id,
            source: self.source.clone(),
            resolution: self.resolution,
        };
        if self.in_flight.is_none() {
            self.in_flight = Some(id);
            let _ = self.job_tx.send(job);
        } else {
            self.pending_job = Some(job);
        }
        ctx.request_repaint();
    }

    fn apply_build(&mut self, result: Result<BuildOutput, Diag>) {
        match result {
            Ok(out) => {
                if self.fit_on_next_build {
                    self.fit_on_next_build = false;
                    self.fit_pending = true;
                }
                self.rev += 1;
                self.built = Some(Built {
                    output: out,
                    rev: self.rev,
                });
                self.error = None;
            }
            Err(diag) => {
                self.error = Some(diag);
            }
        }
    }

    fn auto_build_tick(&mut self, ctx: &Context) {
        if !self.needs_build {
            return;
        }
        if self.immediate_build {
            self.immediate_build = false;
            self.needs_build = false;
            self.request_build(ctx);
            return;
        }
        if self.auto_build {
            let due = self
                .edited_at
                .map(|t| t.elapsed() >= AUTO_DEBOUNCE)
                .unwrap_or(true);
            if due && self.in_flight.is_none() {
                self.needs_build = false;
                self.request_build(ctx);
            } else {
                ctx.request_repaint_after(Duration::from_millis(40));
            }
        }
    }

    fn mark_edited(&mut self) {
        self.needs_build = true;
        self.edited_at = Some(Instant::now());
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    // ── 文件与示例操作 ────────────────────────────────────────────────

    fn load_example(&mut self, idx: usize) {
        let Some(ex) = EXAMPLES.get(idx) else {
            return;
        };
        self.source = ex.code.to_string();
        self.baseline = self.source.clone();
        self.example_idx = Some(idx);
        self.file_path = None;
        self.fit_pending = true;
        self.needs_build = true;
        self.immediate_build = true;
        self.toast(format!("已载入示例：{}", ex.name));
    }

    fn new_source(&mut self) {
        self.source = NEW_TEMPLATE.to_string();
        self.baseline = self.source.clone();
        self.example_idx = None;
        self.file_path = None;
        self.fit_pending = true;
        self.needs_build = true;
        self.immediate_build = true;
        self.toast("已新建模型");
    }

    fn open_source(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("geoFunc 源码 (*.geo)", &["geo"])
            .add_filter("所有文件", &["*"])
            .pick_file()
        else {
            return;
        };
        self.load_file(path);
    }

    fn load_file(&mut self, path: PathBuf) {
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                self.source = text;
                self.baseline = self.source.clone();
                self.file_path = Some(path.clone());
                self.example_idx = None;
                self.fit_pending = true;
                self.needs_build = true;
                self.immediate_build = true;
                self.toast(format!("已打开 {}", path.display()));
            }
            Err(e) => self.toast(format!("无法打开 {}：{e}", path.display())),
        }
    }

    fn save_source(&mut self) {
        let path = match self.file_path.clone() {
            Some(p) => p,
            None => {
                let Some(p) = rfd::FileDialog::new()
                    .add_filter("geoFunc 源码 (*.geo)", &["geo"])
                    .set_file_name(format!("{}.geo", self.default_stem()))
                    .save_file()
                else {
                    return;
                };
                p
            }
        };
        match std::fs::write(&path, &self.source) {
            Ok(()) => {
                self.baseline = self.source.clone();
                self.file_path = Some(path.clone());
                self.toast(format!("已保存 {}", path.display()));
            }
            Err(e) => self.toast(format!("保存失败：{e}")),
        }
    }

    fn display_file_name(&self) -> String {
        if let Some(p) = &self.file_path {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                return name.to_string();
            }
        }
        if let Some(i) = self.example_idx {
            return format!("{}.geo", EXAMPLES[i].id);
        }
        "未命名.geo".to_string()
    }

    fn default_stem(&self) -> String {
        if let Some(p) = &self.file_path {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                return stem.to_string();
            }
        }
        if let Some(i) = self.example_idx {
            return EXAMPLES[i].id.to_string();
        }
        "model".to_string()
    }

    // ── 导出 ──────────────────────────────────────────────────────────

    fn export_model(&mut self, fmt: ExportFormat) {
        let Some(built) = &self.built else {
            self.toast("还没有可导出的模型，请先生成");
            return;
        };
        let (filter, ext) = match fmt {
            ExportFormat::StlBinary | ExportFormat::StlAscii => ("STL 模型 (*.stl)", "stl"),
            ExportFormat::Obj => ("OBJ 模型 (*.obj)", "obj"),
            ExportFormat::Glb => ("glTF 二进制 (*.glb)", "glb"),
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter(filter, &[ext])
            .set_file_name(format!("{}.{ext}", self.default_stem()))
            .save_file()
        else {
            return;
        };
        let bytes = match fmt {
            // GLB 内嵌当前材质颜色；glTF 规范只支持三角面
            ExportFormat::Glb => export::glb_with_color(
                &built.output.mesh,
                render::material_color(self.material),
            ),
            // OBJ 跟随当前面片类型：三角面 f a b c / 四角面 f a b c d
            ExportFormat::Obj => export::obj_with_faces(&built.output.mesh, self.faces).into_bytes(),
            _ => export::export(&built.output.mesh, fmt),
        };
        match std::fs::write(&path, &bytes) {
            Ok(()) => {
                let label = match fmt {
                    ExportFormat::Obj => format!("OBJ · {}", self.faces.label()),
                    other => other.label().to_string(),
                };
                let size = fmt_bytes(bytes.len() as u64);
                self.toast(format!("已导出 {label}（{size}）：{}", path.display()));
            }
            Err(e) => self.toast(format!("导出失败：{e}")),
        }
    }

    fn export_preview(&mut self, ctx: &Context) {
        let Some(built) = &self.built else {
            self.toast("还没有可导出的模型，请先生成");
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG 图片 (*.png)", &["png"])
            .set_file_name(format!("{}.png", self.default_stem()))
            .save_file()
        else {
            return;
        };
        let w = 1600u32;
        let h = ((w as f32 / self.view_aspect.clamp(0.7, 1.8)).round() as u32).clamp(900, 1600);
        let mut opts = RenderOptions::new(w, h, self.camera);
        opts.material = render::material_color(self.material);
        opts.mode = self.mode;
        opts.faces = self.faces;
        opts.show_grid = self.show_grid;
        opts.supersample = 2;
        let mesh = built.output.mesh.clone();
        let tx = self.export_tx.clone();
        self.toast("正在后台渲染 2× 超采样预览图…");
        ctx.request_repaint();
        std::thread::spawn(move || {
            let rgba = render::render(&mesh, &opts);
            let res = match image::RgbaImage::from_raw(w, h, rgba) {
                Some(img) => match img.save(&path) {
                    Ok(()) => Ok((path, w, h)),
                    Err(e) => Err(format!("写入 PNG 失败：{e}")),
                },
                None => Err("渲染缓冲区尺寸不匹配".to_string()),
            };
            let _ = tx.send(ExportMsg::Preview(res));
        });
    }

    // ── 视图操作 ──────────────────────────────────────────────────────

    fn fit_camera(&mut self) {
        if let Some(b) = &self.built {
            let bounds = b.output.compiled.bbox;
            if bounds.is_valid() {
                self.camera.fit(bounds, self.view_aspect);
            }
        } else {
            self.fit_pending = true;
        }
    }

    fn apply_view_preset(&mut self, i: usize) {
        let Some(&(_, yaw, pitch)) = VIEW_PRESETS.get(i) else {
            return;
        };
        self.camera.yaw = yaw.to_radians();
        self.camera.pitch = pitch.to_radians();
        if i == 0 {
            self.fit_camera();
        }
    }

    fn status(&self) -> (&'static str, Color32, Color32) {
        if self.busy() {
            ("生成中…", theme::warn(), theme::warn_soft())
        } else if self.error.is_some() {
            ("有错误", theme::danger(), theme::danger_soft())
        } else if self.needs_build {
            ("待生成", theme::primary(), theme::primary_soft())
        } else if self.built.is_some() {
            ("已就绪", theme::success(), theme::success_soft())
        } else {
            ("准备中", theme::text_muted(), theme::surface_alt())
        }
    }

    // ── 顶栏 ──────────────────────────────────────────────────────────

    fn show_header(&mut self, ui: &mut Ui) {
        egui::Panel::top("header")
            .exact_size(70.0)
            .resizable(false)
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(theme::surface())
                    .inner_margin(Margin::symmetric(18, 10)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    // ── Logo：等轴测立方体 ──
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(38.0, 38.0), Sense::hover());
                    let p = ui.painter().clone();
                    p.rect_filled(rect, 11, theme::ink());
                    let c = rect.center();
                    let r = 9.6;
                    let k = 0.8660;
                    let top = c + egui::vec2(0.0, -r);
                    let ur = c + egui::vec2(r * k, -r * 0.5);
                    let lr = c + egui::vec2(r * k, r * 0.5);
                    let bot = c + egui::vec2(0.0, r);
                    let ll = c + egui::vec2(-r * k, r * 0.5);
                    let ul = c + egui::vec2(-r * k, -r * 0.5);
                    // 顶面：橙色高亮
                    p.add(egui::Shape::convex_polygon(
                        vec![top, ur, c, ul],
                        Color32::from_rgba_unmultiplied(255, 150, 64, 70),
                        Stroke::NONE,
                    ));
                    let stroke = Stroke::new(1.5, Color32::WHITE);
                    for (a, b) in [
                        (top, ur),
                        (ur, lr),
                        (lr, bot),
                        (bot, ll),
                        (ll, ul),
                        (ul, top),
                        (c, ul),
                        (c, ur),
                        (c, bot),
                    ] {
                        p.line_segment([a, b], stroke);
                    }
                    p.circle_filled(top, 2.0, Color32::from_rgb(255, 168, 76));

                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(theme::bold("SDForge", 20.0, theme::fg()));
                            let (chip, _) =
                                ui.allocate_exact_size(egui::vec2(34.0, 16.0), Sense::hover());
                            let p = ui.painter().clone();
                            p.rect_filled(chip, 5, theme::primary_soft());
                            p.text(
                                chip.center(),
                                Align2::CENTER_CENTER,
                                "v0.1",
                                theme::bold_font(10.0),
                                theme::primary_text(),
                            );
                        });
                        ui.label(theme::text(
                            "几何语言 geoFunc · SDF 集合建模 · 纯 Rust 软件渲染",
                            12.0,
                            theme::text_muted(),
                        ));
                    });

                    ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                        self.status_pill(ui);
                        ui.add_space(2.0);
                        if header_button(ui, "语言速查")
                            .on_hover_text("查看 geoFunc 的全部运算符、内置函数与方法")
                            .clicked()
                        {
                            self.show_docs = true;
                        }
                        if header_button(ui, "保存")
                            .on_hover_text("保存当前 .geo 源码（Ctrl+S）")
                            .clicked()
                        {
                            self.save_source();
                        }
                        if header_button(ui, "打开")
                            .on_hover_text("打开 .geo 源码文件（Ctrl+O），也可以把文件拖进窗口")
                            .clicked()
                        {
                            self.open_source();
                        }
                        if header_button(ui, "新建").clicked() {
                            self.new_source();
                        }
                    });
                });
            });
    }

    fn status_pill(&self, ui: &mut Ui) {
        let (text, dot, fill) = self.status();
        Frame::new()
            .fill(fill)
            .corner_radius(14)
            .inner_margin(Margin::symmetric(11, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, dot);
                    ui.label(theme::bold(text, 12.0, theme::fg()));
                });
            });
    }

    // ── 左侧控制面板 ──────────────────────────────────────────────────

    fn show_side_panel(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::Panel::left("controls")
            .exact_size(322.0)
            .resizable(false)
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(theme::surface())
                    .inner_margin(Margin::symmetric(16, 12)),
            )
            .show(ui, |ui| {
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt("side_scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible);
                if let Some(off) = self.shot_side_scroll {
                    scroll = scroll.vertical_scroll_offset(off);
                }
                scroll.show(ui, |ui| {
                        self.side_examples(ui);
                        self.side_resolution(ui);
                        self.side_appearance(ui);
                        self.side_view(ui);
                        self.side_export(ui, &ctx);
                        self.side_stats(ui);
                        ui.add_space(8.0);
                    });
            });
    }

    fn side_examples(&mut self, ui: &mut Ui) {
        section_title(ui, "1", "示例模型");
        let cols = 3usize;
        let gap = 6.0;
        let tile_w = ((ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32)
            .floor()
            .max(60.0);
        let mut clicked: Option<usize> = None;
        let rows = EXAMPLES.len().div_ceil(cols);
        for row in 0..rows {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for col in 0..cols {
                    let idx = row * cols + col;
                    if idx >= EXAMPLES.len() {
                        break;
                    }
                    let ex = &EXAMPLES[idx];
                    let short = ex.name.split(" · ").next().unwrap_or(ex.name);
                    let selected = self.example_idx == Some(idx);
                    let (fill, fg, stroke) = if selected {
                        (
                            theme::primary_soft(),
                            theme::primary_text(),
                            Stroke::new(1.2, theme::primary()),
                        )
                    } else {
                        (
                            theme::surface(),
                            theme::text_sub(),
                            Stroke::new(1.0, theme::border()),
                        )
                    };
                    let text = if selected {
                        theme::bold(short, 12.5, fg)
                    } else {
                        theme::text(short, 12.5, fg)
                    };
                    let btn = egui::Button::new(text)
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(9)
                        .min_size(egui::vec2(tile_w, 32.0));
                    let resp = ui
                        .add_sized([tile_w, 32.0], btn)
                        .on_hover_text(format!("{}\n{}", ex.name, ex.description));
                    if resp.clicked() {
                        clicked = Some(idx);
                    }
                }
            });
        }
        if let Some(idx) = clicked {
            self.load_example(idx);
        }
        ui.add_space(4.0);
        if let Some(i) = self.example_idx {
            ui.label(theme::bold(EXAMPLES[i].name, 12.5, theme::fg()));
            ui.label(theme::text(EXAMPLES[i].description, 11.5, theme::text_sub()));
        } else if let Some(p) = &self.file_path {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("未命名.geo");
            ui.label(theme::text(format!("已打开：{name}"), 11.5, theme::text_sub()))
                .on_hover_text(p.display().to_string());
        } else {
            ui.label(theme::text("未命名模型：修改代码后按 F5 生成", 11.5, theme::text_sub()));
        }
        ui.add_space(4.0);
        hint(ui, "点击示例会立即载入并重新生成；再点一次可恢复示例原始代码。");
    }

    fn side_resolution(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        section_title(ui, "2", "网格与面片");
        ui.horizontal(|ui| {
            ui.label(theme::bold(format!("{}", self.resolution), 22.0, theme::primary_text()));
            ui.label(theme::text("体素格数（最长边）", 12.0, theme::text_sub()));
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(b) = &self.built {
                    ui.label(theme::text(
                        format!("当前结果 {}", b.output.resolution),
                        11.5,
                        theme::text_muted(),
                    ));
                }
            });
        });
        ui.spacing_mut().slider_width = ui.available_width();
        let resp = ui.add(
            egui::Slider::new(&mut self.resolution, RES_MIN..=RES_MAX)
                .show_value(false)
                .trailing_fill(true),
        );
        if resp.changed() {
            self.mark_edited();
        }
        ui.add_space(2.0);
        // 快捷档位：两行五列，覆盖 32 ~ 384
        let gap = 6.0;
        let cols = RES_PRESET_COLS as f32;
        let w = ((ui.available_width() - gap * (cols - 1.0)) / cols).floor().max(40.0);
        for row in 0..RES_PRESETS.len() / RES_PRESET_COLS {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for col in 0..RES_PRESET_COLS {
                    let preset = RES_PRESETS[row * RES_PRESET_COLS + col];
                    let sel = self.resolution == preset;
                    let (fill, fg, stroke) = if sel {
                        (
                            theme::primary_soft(),
                            theme::primary_text(),
                            Stroke::new(1.2, theme::primary()),
                        )
                    } else {
                        (
                            theme::surface(),
                            theme::text_sub(),
                            Stroke::new(1.0, theme::border()),
                        )
                    };
                    let text = if sel {
                        theme::bold(format!("{preset}"), 12.0, fg)
                    } else {
                        theme::text(format!("{preset}"), 12.0, fg)
                    };
                    let btn = egui::Button::new(text)
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(8);
                    if ui.add_sized([w, 27.0], btn).clicked() && !sel {
                        self.resolution = preset;
                        self.mark_edited();
                    }
                }
            });
        }
        // 精确输入：任意格数（24 ~ 384），拖动或用键盘输入
        ui.horizontal(|ui| {
            hint(ui, "精确格数（可拖动或键入）");
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                let resp = ui
                    .add(
                        egui::DragValue::new(&mut self.resolution)
                            .range(RES_MIN..=RES_MAX)
                            .speed(1.0)
                            .update_while_editing(false)
                            .suffix(" 格"),
                    )
                    .on_hover_text("拖动增减，或点击后直接输入 24 ~ 384 之间的任意整数");
                if resp.changed() {
                    self.mark_edited();
                }
            });
        });
        hint(ui, "分辨率越高，曲面越平滑、细节越多，生成也越慢。");

        ui.add_space(5.0);
        // 面片类型：三角面 / 四角面（网格同时保留两种索引，切换只影响显示、统计与 OBJ 导出）
        ui.label(theme::text("面片类型", 12.0, theme::text_sub()));
        ui.add_space(1.0);
        pill_group(
            ui,
            &mut self.faces,
            &[(FaceMode::Triangles, "三角面"), (FaceMode::Quads, "四角面")],
        );
        ui.add_space(1.0);
        hint(
            ui,
            match self.faces {
                FaceMode::Triangles => {
                    "线框显示三角化对角线；OBJ 按三角面导出（STL / GLB 固定为三角面）。"
                }
                FaceMode::Quads => {
                    "线框只画四角面的 4 条边框；OBJ 按四边形导出，STL / GLB 仍自动三角化。"
                }
            },
        );
    }

    fn side_appearance(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        section_title(ui, "3", "外观与着色");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for (i, (name, rgb)) in MATERIALS.iter().enumerate() {
                let selected = self.material == i;
                if swatch(ui, rgb_to_color(*rgb), selected)
                    .on_hover_text(*name)
                    .clicked()
                {
                    self.material = i;
                }
            }
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(theme::text(MATERIALS[self.material].0, 12.5, theme::text_sub()));
            });
        });
        ui.add_space(2.0);
        let options = [
            (ShadeMode::Solid, "实体"),
            (ShadeMode::SolidWire, "实体 + 边线"),
            (ShadeMode::Wire, "线框"),
        ];
        if pill_group(ui, &mut self.mode, &options) {
            // 着色模式变化由 RenderSig 自动触发重绘
        }
        ui.add_space(2.0);
        ui.checkbox(
            &mut self.show_grid,
            theme::text("显示地面参考网格", 13.0, theme::fg()),
        );
    }

    fn side_view(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        section_title(ui, "4", "视图");
        let gap = 6.0;
        let w = ((ui.available_width() - gap * 3.0) / 4.0).floor().max(40.0);
        let mut clicked: Option<usize> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (i, (name, _, _)) in VIEW_PRESETS.iter().enumerate() {
                let btn = egui::Button::new(theme::text(*name, 12.5, theme::fg()))
                    .fill(theme::surface())
                    .stroke(Stroke::new(1.0, theme::border()))
                    .corner_radius(9);
                let tip = if i == 0 {
                    "复位为等轴测视角并让模型居中"
                } else {
                    "切换到该视角方向（保持当前缩放）"
                };
                if ui
                    .add_sized([w, 30.0], btn)
                    .on_hover_text(tip)
                    .clicked()
                {
                    clicked = Some(i);
                }
            }
        });
        if let Some(i) = clicked {
            self.apply_view_preset(i);
        }
        hint(
            ui,
            "左键拖动旋转 · 右键 / Shift+左键平移 · 滚轮缩放 · 双击视口复位",
        );
    }

    fn side_export(&mut self, ui: &mut Ui, ctx: &Context) {
        ui.add_space(6.0);
        section_title(ui, "5", "导出");
        let has = self.built.is_some();
        let w = ui.available_width();
        let bw3 = ((w - 12.0) / 3.0).floor();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let stl = egui::Button::new(theme::bold("导出 STL", 12.5, Color32::WHITE))
                .fill(theme::primary())
                .stroke(Stroke::NONE)
                .corner_radius(9);
            if ui
                .add_enabled(has, stl.min_size(egui::vec2(bw3, 32.0)))
                .on_hover_text("二进制 STL：3D 打印、切片软件通用（Z 轴向上，始终三角面）")
                .clicked()
            {
                self.export_model(ExportFormat::StlBinary);
            }
            let obj = egui::Button::new(theme::text("导出 OBJ", 12.5, theme::fg()))
                .fill(theme::surface())
                .stroke(Stroke::new(1.0, theme::border()))
                .corner_radius(9);
            let obj_tip = match self.faces {
                FaceMode::Triangles => {
                    "带顶点法线的 OBJ 网格，三角面（f a b c），可导入 Blender 等软件（Z 轴向上）"
                }
                FaceMode::Quads => {
                    "带顶点法线的 OBJ 网格，四角面（f a b c d），可导入 Blender 等软件（Z 轴向上）"
                }
            };
            if ui
                .add_enabled(has, obj.min_size(egui::vec2(bw3, 32.0)))
                .on_hover_text(obj_tip)
                .clicked()
            {
                self.export_model(ExportFormat::Obj);
            }
            let glb = egui::Button::new(theme::text("导出 GLB", 12.5, theme::fg()))
                .fill(theme::surface())
                .stroke(Stroke::new(1.0, theme::border()))
                .corner_radius(9);
            if ui
                .add_enabled(has, glb.min_size(egui::vec2(bw3, 32.0)))
                .on_hover_text(
                    "glTF 2.0 二进制（.glb）：内嵌法线与当前材质颜色，Y 轴向上，始终三角面，可直接拖入 Blender、3D 查看器或网页 three.js",
                )
                .clicked()
            {
                self.export_model(ExportFormat::Glb);
            }
        });
        ui.add_space(2.0);
        let png = egui::Button::new(theme::text("导出预览图 PNG（2× 超采样）", 12.5, theme::fg()))
            .fill(theme::surface())
            .stroke(Stroke::new(1.0, theme::border()))
            .corner_radius(9);
        if ui
            .add_enabled(has, png.min_size(egui::vec2(w, 32.0)))
            .on_hover_text("按当前视角、材质与着色模式在后台渲染高清 PNG")
            .clicked()
        {
            self.export_preview(ctx);
        }
    }

    fn side_stats(&self, ui: &mut Ui) {
        ui.add_space(6.0);
        section_title(ui, "6", "构建信息");
        let Some(b) = &self.built else {
            hint(ui, "尚未生成模型。");
            return;
        };
        let st = &b.output.stats;
        let tm = &b.output.timings;
        let sz = st.bounds.size();
        egui::Grid::new("stats_grid")
            .num_columns(2)
            .spacing([10.0, 5.0])
            .min_col_width(88.0)
            .show(ui, |ui| {
                stat_row(ui, "顶点", &fmt_thousands(st.vertices as u64));
                stat_row(ui, "三角面", &fmt_thousands(st.triangles as u64));
                stat_row(ui, "四角面", &fmt_thousands(st.quads as u64));
                stat_row(ui, "边线（四角面边框）", &fmt_thousands(st.edges as u64));
                stat_row(ui, "表面积", &format!("{:.2}", st.area));
                stat_row(ui, "体积", &format!("{:.2}", st.volume));
                stat_row(
                    ui,
                    "包围盒",
                    &format!("{:.2} × {:.2} × {:.2}", sz.x, sz.y, sz.z),
                );
                stat_row(ui, "网格分辨率", &format!("{} 格", b.output.resolution));
                stat_row(
                    ui,
                    "字节码指令",
                    &fmt_thousands(b.output.compiled.instruction_count() as u64),
                );
                stat_row(
                    ui,
                    "求值 / 采样 / 提取",
                    &format!("{:.1} / {:.1} / {:.1} ms", tm.eval_ms, tm.sample_ms, tm.extract_ms),
                );
                stat_row(
                    ui,
                    "视口渲染",
                    &if self.render_ms > 0.0 {
                        format!("{:.0} ms（{} 线程并行）", self.render_ms, rayon::current_num_threads())
                    } else {
                        "—".to_string()
                    },
                );
                stat_row(ui, "总耗时", &format!("{:.0} ms", tm.total_ms));
            });
        if self.needs_build || self.busy() {
            ui.add_space(3.0);
            hint(ui, "代码或精度已变更，以上为上一次构建结果。");
        }
    }

    // ── 编辑器面板 ────────────────────────────────────────────────────

    fn show_editor_panel(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::Panel::left("editor")
            .resizable(true)
            .default_size(468.0)
            .min_size(340.0)
            .max_size(700.0)
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(theme::bg())
                    .inner_margin(Margin::symmetric(14, 12)),
            )
            .show(ui, |ui| {
                // 顶栏：文件名、游标、自动生成开关、生成按钮
                ui.horizontal(|ui| {
                    ui.label(theme::bold(self.display_file_name(), 13.5, theme::fg()));
                    if self.source != self.baseline {
                        ui.label(theme::bold("●", 9.0, theme::primary_text()))
                            .on_hover_text("有未保存的修改");
                    }
                    ui.label(theme::text(
                        format!("行 {}, 列 {}", self.cursor_line, self.cursor_col),
                        11.5,
                        theme::text_muted(),
                    ));
                    ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                        let gen_btn = egui::Button::new(theme::bold("生成  F5", 12.5, Color32::WHITE))
                            .fill(theme::primary())
                            .stroke(Stroke::NONE)
                            .corner_radius(8)
                            .min_size(egui::vec2(84.0, 28.0));
                        if ui
                            .add(gen_btn)
                            .on_hover_text("立即按当前源码和精度重新生成（F5 / Ctrl+Enter）")
                            .clicked()
                        {
                            self.needs_build = false;
                            self.immediate_build = false;
                            self.request_build(&ctx);
                        }
                        if ui
                            .checkbox(
                                &mut self.auto_build,
                                theme::text("自动生成", 12.0, theme::text_sub()),
                            )
                            .on_hover_text("停止输入约 0.3 秒后自动重新生成")
                            .changed()
                            && self.auto_build
                        {
                            self.needs_build = true;
                            self.edited_at = Some(Instant::now());
                        }
                    });
                });
                ui.add_space(6.0);

                let card_h = (ui.available_height() - 2.0).max(140.0);
                let font = highlight::mono_font(highlight::EDITOR_FONT_SIZE);
                let line_h = ui.fonts_mut(|f| f.row_height(&font)) + ui.spacing().extra_text_line_spacing;
                let panel_w = ui.available_width();
                let line_count = self.source.matches('\n').count() + 1;
                let digits = line_count.to_string().len().max(2);
                let gutter_w = digits as f32 * 8.4 + 24.0;
                // 先量一下代码的最大行宽，决定 TextEdit 的期望宽度（超出面板时出现横向滚动条）
                let probe_job = highlight::layout_job(&self.source, f32::INFINITY, &font, line_h);
                let probe = ui.fonts_mut(|f| f.layout_job(probe_job));
                let code_w = probe.size().x;
                drop(probe);
                let desired_code_w = (code_w + 26.0).max((panel_w - gutter_w - 24.0).max(120.0));
                let rows = ((((card_h - 28.0) / line_h.max(1.0)).floor() as usize)).max(8);

                let mut edited = false;
                let mut new_cursor: Option<(usize, usize)> = None;
                Frame::new()
                    .fill(theme::surface())
                    .stroke(Stroke::new(1.0, theme::border()))
                    .corner_radius(12)
                    .inner_margin(Margin::same(0))
                    .show(ui, |ui| {
                        ui.set_min_size(egui::vec2(panel_w, card_h));
                        egui::ScrollArea::both()
                            .id_salt("code_scroll")
                            .max_height(card_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0;
                                    // 行号栏
                                    let nums: String = (1..=line_count)
                                        .map(|i| format!("{i:>width$}", width = digits))
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    ui.vertical(|ui| {
                                        ui.add_space(8.0);
                                        let galley = ui.fonts_mut(|f| {
                                            f.layout_no_wrap(
                                                nums,
                                                font.clone(),
                                                theme::text_muted(),
                                            )
                                        });
                                        let (rect, _) = ui.allocate_exact_size(
                                            egui::vec2(gutter_w, galley.size().y),
                                            Sense::hover(),
                                        );
                                        let x = rect.right() - 9.0 - galley.size().x;
                                        ui.painter().galley(
                                            Pos2::new(x.max(rect.left() + 4.0), rect.top()),
                                            galley,
                                            theme::text_muted(),
                                        );
                                    });
                                    // 代码区
                                    let mut layouter = |ui: &Ui,
                                                        buf: &dyn egui::TextBuffer,
                                                        _wrap_width: f32| {
                                        let job = highlight::layout_job(
                                            buf.as_str(),
                                            f32::INFINITY,
                                            &font,
                                            line_h,
                                        );
                                        ui.fonts_mut(|f| f.layout_job(job))
                                    };
                                    let output = egui::TextEdit::multiline(&mut self.source)
                                        .id_salt("sdforge_code_editor")
                                        .code_editor()
                                        .desired_width(desired_code_w)
                                        .desired_rows(rows)
                                        .frame(Frame::new())
                                        .margin(Margin::symmetric(10, 8))
                                        .layouter(&mut layouter)
                                        .show(ui);
                                    if output.response.changed() {
                                        edited = true;
                                    }
                                    if let Some(range) = output.cursor_range {
                                        let idx = range.primary.index.0;
                                        new_cursor = Some(line_col_of(&self.source, idx));
                                    }
                                });
                            });
                    });
                if edited {
                    self.mark_edited();
                }
                if let Some((l, c)) = new_cursor {
                    self.cursor_line = l;
                    self.cursor_col = c;
                }
            });
    }

    // ── 3D 视口 ───────────────────────────────────────────────────────

    fn show_viewport(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(theme::bg())
                    .inner_margin(Margin::symmetric(14, 12)),
            )
            .show(ui, |ui| {
                // 顶栏：模型标题 + 操作提示
                ui.horizontal(|ui| {
                    let title = if let Some(i) = self.example_idx {
                        EXAMPLES[i].name.to_string()
                    } else {
                        self.display_file_name()
                    };
                    ui.label(theme::bold(title, 15.0, theme::fg()));
                    if let Some(b) = &self.built {
                        ui.label(theme::text(
                            format!(
                                "· {} 顶点 · {} {}",
                                fmt_thousands(b.output.stats.vertices as u64),
                                fmt_thousands(b.output.mesh.face_count(self.faces) as u64),
                                self.faces.label()
                            ),
                            12.0,
                            theme::text_muted(),
                        ));
                    }
                    ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(theme::text(
                            "左键旋转 · 右键 / Shift 平移 · 滚轮缩放 · 双击复位",
                            11.5,
                            theme::text_muted(),
                        ));
                    });
                });
                ui.add_space(6.0);

                let err_h = if self.error.is_some() { 132.0 } else { 0.0 };
                let view_h = (ui.available_height() - err_h - if err_h > 0.0 { 8.0 } else { 0.0 })
                    .max(160.0);
                let view_w = ui.available_width();
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(view_w, view_h),
                    Sense::click_and_drag(),
                );
                self.view_aspect = (rect.width() / rect.height().max(1.0)).max(0.05);

                // 新模型首次生成后，按真实视口宽高比取景
                if self.fit_pending && self.built.is_some() {
                    self.fit_pending = false;
                    self.fit_camera();
                }

                // ── 相机交互 ──
                let now = Instant::now();
                let mut cam_changed = false;
                let shift = ui.input(|i| i.modifiers.shift);
                if response.dragged_by(egui::PointerButton::Primary) {
                    let d = response.drag_delta();
                    if d != egui::Vec2::ZERO {
                        if shift {
                            self.camera.pan(d.x, d.y, rect.height());
                        } else {
                            self.camera.orbit(d.x, d.y);
                        }
                        cam_changed = true;
                    }
                }
                let other_down = ui.input(|i| {
                    i.pointer.button_down(egui::PointerButton::Secondary)
                        || i.pointer.button_down(egui::PointerButton::Middle)
                });
                if other_down && (response.hovered() || self.pan_dragging) {
                    let d = ui.input(|i| i.pointer.delta());
                    if d != egui::Vec2::ZERO {
                        self.camera.pan(d.x, d.y, rect.height());
                        cam_changed = true;
                    }
                    self.pan_dragging = true;
                } else {
                    self.pan_dragging = false;
                }
                if response.hovered() {
                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll.abs() > 0.01 {
                        self.camera.zoom(scroll);
                        cam_changed = true;
                    }
                }
                if response.double_clicked() {
                    self.fit_camera();
                    cam_changed = true;
                }
                let dragging_now =
                    response.dragged() || self.pan_dragging || (response.hovered() && other_down);
                if dragging_now {
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                if cam_changed || dragging_now {
                    self.fine_due = Some(now + FINE_DELAY);
                }

                // 交互中用半分辨率草稿保证流畅，停手后再补一张全分辨率
                let mut quality = 1.0f32;
                let mut repaint_after: Option<Duration> = None;
                if dragging_now {
                    quality = 0.5;
                } else if let Some(t) = self.fine_due {
                    if now >= t {
                        self.fine_due = None;
                    } else {
                        quality = 0.5;
                        repaint_after = Some(t.saturating_duration_since(now));
                    }
                }
                if let Some(d) = repaint_after {
                    ctx.request_repaint_after(d.max(Duration::from_millis(5)));
                }

                // ── 渲染并贴出画面 ──
                let mut painted = false;
                if let Some(built) = &self.built {
                    let ppp = ctx.pixels_per_point();
                    let w = ((rect.width() * ppp * quality).round() as u32).clamp(64, 2560);
                    let h = ((rect.height() * ppp * quality).round() as u32).clamp(64, 2560);
                    let sig = RenderSig {
                        rev: built.rev,
                        w,
                        h,
                        tx: self.camera.target.x.to_bits(),
                        ty: self.camera.target.y.to_bits(),
                        tz: self.camera.target.z.to_bits(),
                        yaw: self.camera.yaw.to_bits(),
                        pitch: self.camera.pitch.to_bits(),
                        dist: self.camera.distance.to_bits(),
                        material: self.material,
                        mode: self.mode as u8,
                        faces: self.faces as u8,
                        grid: self.show_grid,
                    };
                    if self.render_sig.as_ref() != Some(&sig) || self.texture.is_none() {
                        let mut opts = RenderOptions::new(w, h, self.camera);
                        opts.material = render::material_color(self.material);
                        opts.mode = self.mode;
                        opts.faces = self.faces;
                        opts.show_grid = self.show_grid;
                        opts.supersample = 1;
                        let t_render = Instant::now();
                        let mut rgba = render::render(&built.output.mesh, &opts);
                        self.render_ms = t_render.elapsed().as_secs_f32() * 1000.0;
                        round_corners_alpha(&mut rgba, w, h, 13.0 * ppp * quality);
                        let img = egui::ColorImage::from_rgba_unmultiplied(
                            [w as usize, h as usize],
                            &rgba,
                        );
                        match &mut self.texture {
                            Some(tex) => tex.set(img, TextureOptions::LINEAR),
                            None => {
                                self.texture =
                                    Some(ctx.load_texture("viewport", img, TextureOptions::LINEAR))
                            }
                        }
                        self.render_sig = Some(sig);
                    }
                    if let Some(tex) = &self.texture {
                        ui.painter().image(
                            tex.id(),
                            rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        painted = true;
                    }

                    // 浮层信息：左上角材质/模式，右下角统计
                    let left_label = format!("{} · {}", MATERIALS[self.material].0, self.mode.label());
                    paint_chip(ui, rect, Align2::LEFT_TOP, egui::vec2(14.0, 12.0), &left_label, 12.0);
                    let right_label = format!(
                        "分辨率 {} · {} {} · {} 顶点",
                        built.output.resolution,
                        fmt_thousands(built.output.mesh.face_count(self.faces) as u64),
                        self.faces.label(),
                        fmt_thousands(built.output.stats.vertices as u64)
                    );
                    paint_chip(
                        ui,
                        rect,
                        Align2::RIGHT_BOTTOM,
                        egui::vec2(-14.0, -12.0),
                        &right_label,
                        12.0,
                    );
                }

                if !painted {
                    ui.painter()
                        .rect_filled(rect, 13, Color32::from_rgb(27, 36, 52));
                    let (msg, color) = if let Some(err) = &self.error {
                        (
                            format!("模型生成失败：{}", truncate(&err.message, 42)),
                            Color32::from_rgb(255, 176, 176),
                        )
                    } else if self.busy() {
                        (
                            "正在生成首个模型…".to_string(),
                            Color32::from_rgb(196, 206, 222),
                        )
                    } else if self.needs_build {
                        (
                            "按 F5 或点击「生成」开始构建模型".to_string(),
                            Color32::from_rgb(196, 206, 222),
                        )
                    } else {
                        ("暂无模型".to_string(), Color32::from_rgb(196, 206, 222))
                    };
                    ui.painter()
                        .text(rect.center(), Align2::CENTER_CENTER, msg, theme::font(15.0), color);
                }
                // 视口边框
                ui.painter().rect_stroke(
                    rect,
                    13,
                    Stroke::new(1.0, Color32::from_rgb(44, 56, 76)),
                    StrokeKind::Inside,
                );

                // ── 错误诊断卡片 ──
                if let Some(err) = &self.error {
                    ui.add_space(8.0);
                    let text = err.render(&self.source);
                    Frame::new()
                        .fill(theme::danger_soft())
                        .stroke(Stroke::new(1.0, Color32::from_rgb(248, 196, 198)))
                        .corner_radius(12)
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(theme::bold("编译失败", 13.5, theme::danger_text()));
                                if let (Some(l), Some(c)) = (err.line, err.col) {
                                    ui.label(theme::text(
                                        format!("第 {l} 行 · 第 {c} 列"),
                                        12.0,
                                        theme::danger_text(),
                                    ));
                                }
                                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(theme::text(
                                        "修改代码后会自动重新生成（或按 F5）",
                                        11.5,
                                        theme::danger_text(),
                                    ));
                                });
                            });
                            ui.add_space(2.0);
                            egui::ScrollArea::vertical()
                                .id_salt("diag_scroll")
                                .max_height(80.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(text)
                                            .font(highlight::mono_font(12.5))
                                            .color(theme::danger_text()),
                                    );
                                });
                        });
                }
            });
    }

    // ── 语言速查窗口 ──────────────────────────────────────────────────

    fn show_docs_window(&mut self, ctx: &Context) {
        if !self.show_docs {
            return;
        }
        let mut open = self.show_docs;
        egui::Window::new("geoFunc 语言速查")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .title_frame(
                Frame::new()
                    .fill(theme::surface())
                    .inner_margin(Margin::symmetric(14, 8)),
            )
            .frame(
                Frame::new()
                    .fill(theme::surface())
                    .stroke(Stroke::new(1.0, theme::border_strong()))
                    .corner_radius(14)
                    .inner_margin(Margin::symmetric(16, 12)),
            )
            .default_size(egui::vec2(640.0, 600.0))
            .default_pos(egui::pos2(420.0, 96.0))
            .show(ctx, |ui| {
                ui.label(theme::text(
                    "每个图元都是带符号距离函数（SDF）：并 / 交 / 差 / 异或就是 min / max，最后一条顶层语句的值就是模型。",
                    12.5,
                    theme::text_sub(),
                ));
                ui.add_space(4.0);
                let mut cats: Vec<&'static str> = Vec::new();
                for d in BUILTIN_DOCS {
                    if !cats.contains(&d.category) {
                        cats.push(d.category);
                    }
                }
                ui.horizontal(|ui| {
                    let search = egui::TextEdit::singleline(&mut self.docs_query)
                        .hint_text("搜索函数名、功能或示例…")
                        .desired_width(240.0);
                    ui.add(search);
                    if !self.docs_query.is_empty() && header_button(ui, "清空").clicked() {
                        self.docs_query.clear();
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                    if docs_chip(ui, "全部", self.docs_cat == 0).clicked() {
                        self.docs_cat = 0;
                    }
                    for (i, cat) in cats.iter().enumerate() {
                        if docs_chip(ui, cat, self.docs_cat == i + 1).clicked() {
                            self.docs_cat = i + 1;
                        }
                    }
                });
                ui.add_space(4.0);

                let q = self.docs_query.trim().to_lowercase();
                let cat_sel = self.docs_cat;
                let matcher = |d: &sdforge::eval::BuiltinDoc| -> bool {
                    let cat_ok = cat_sel == 0 || cats.get(cat_sel - 1) == Some(&d.category);
                    if !cat_ok {
                        return false;
                    }
                    if q.is_empty() {
                        return true;
                    }
                    d.name.to_lowercase().contains(&q)
                        || d.signature.to_lowercase().contains(&q)
                        || d.summary.to_lowercase().contains(&q)
                        || d.example.to_lowercase().contains(&q)
                        || d.category.contains(q.as_str())
                };
                let total = BUILTIN_DOCS.iter().filter(|d| matcher(d)).count();
                ui.label(theme::text(format!("共 {total} 条"), 11.5, theme::text_muted()));
                egui::ScrollArea::vertical()
                    .id_salt("docs_scroll")
                    .auto_shrink([false, false])
                    .max_height(440.0)
                    .show(ui, |ui| {
                        if total == 0 {
                            ui.add_space(24.0);
                            ui.label(theme::text(
                                "没有匹配的条目，换个关键词试试。",
                                13.0,
                                theme::text_muted(),
                            ));
                            return;
                        }
                        for cat in &cats {
                            let items: Vec<&sdforge::eval::BuiltinDoc> = BUILTIN_DOCS
                                .iter()
                                .filter(|d| d.category == *cat && matcher(d))
                                .collect();
                            if items.is_empty() {
                                continue;
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(theme::bold(*cat, 13.0, theme::fg()));
                                ui.label(theme::text(
                                    format!("{} 条", items.len()),
                                    11.0,
                                    theme::text_muted(),
                                ));
                            });
                            for d in items {
                                Frame::new()
                                    .fill(theme::surface_alt())
                                    .stroke(Stroke::new(1.0, theme::border()))
                                    .corner_radius(10)
                                    .inner_margin(Margin::symmetric(11, 8))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.label(
                                            egui::RichText::new(d.signature)
                                                .font(highlight::mono_font(13.0))
                                                .color(theme::primary_text()),
                                        );
                                        ui.label(theme::text(d.summary, 13.0, theme::fg()));
                                        if !d.example.is_empty() {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                ui.label(theme::text("示例", 11.0, theme::text_muted()));
                                                ui.label(
                                                    egui::RichText::new(d.example)
                                                        .font(highlight::mono_font(12.0))
                                                        .color(Color32::from_rgb(15, 118, 110)),
                                                );
                                            });
                                        }
                                    });
                                ui.add_space(4.0);
                            }
                        }
                        ui.add_space(6.0);
                    });
            });
        self.show_docs = open;
    }

    // ── 提示条（Toast） ───────────────────────────────────────────────

    fn show_toast(&mut self, ctx: &Context) {
        if let Some((_, t)) = &self.toast {
            if t.elapsed() > Duration::from_millis(3200) {
                self.toast = None;
            }
        }
        let Some((msg, _)) = &self.toast else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(200));
        egui::Area::new(egui::Id::unique("sdforge_toast"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_BOTTOM, [0.0, -24.0])
            .interactable(false)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(theme::ink())
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(16, 9))
                    .show(ui, |ui| {
                        ui.label(theme::text(msg.clone(), 13.0, Color32::WHITE));
                    });
            });
    }

    // ── 快捷键、拖放与自检截图 ────────────────────────────────────────

    fn handle_shortcuts(&mut self, ctx: &Context) {
        let (f5, ctrl_enter, ctrl_s, ctrl_o) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, egui::Key::F5),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::S),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::O),
            )
        });
        if f5 || ctrl_enter {
            self.needs_build = false;
            self.immediate_build = false;
            self.request_build(ctx);
        }
        if ctrl_s {
            self.save_source();
        }
        if ctrl_o {
            self.open_source();
        }
    }

    fn handle_dropped_files(&mut self, ctx: &Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if let Some(path) = dropped.into_iter().find(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("geo"))
                .unwrap_or(false)
        }) {
            self.load_file(path);
        }
    }

    /// 自检用：设置环境变量 `SDFORGE_SHOT=<png路径>` 时，等待首次模型渲染完成后
    /// 截取整窗 PNG 并退出。仅用于开发验证。
    fn handle_screenshot(&mut self, ctx: &Context) {
        let Some(path) = self.shot_path.clone() else {
            return;
        };
        self.shot_frames += 1;
        ctx.request_repaint();
        if !self.shot_requested
            && self.shot_frames >= 14
            && (self.texture.is_some() || self.error.is_some())
            && !self.busy()
        {
            self.shot_requested = true;
            let done = self.shot_done.clone();
            ctx.request_screenshot(move |image| {
                let w = image.width() as u32;
                let h = image.height() as u32;
                let raw = image.as_raw().to_vec();
                if let Some(rgba) = image::RgbaImage::from_raw(w, h, raw) {
                    let _ = rgba.save(&path);
                }
                done.store(true, Ordering::Relaxed);
            });
        }
        if self.shot_requested {
            let finished = self.shot_done.load(Ordering::Relaxed);
            if (finished && self.shot_frames >= 16) || self.shot_frames >= 1500 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_channels(&ctx);
        self.handle_dropped_files(&ctx);
        self.handle_shortcuts(&ctx);

        self.show_header(ui);
        self.show_side_panel(ui);
        self.show_editor_panel(ui);
        self.show_viewport(ui);
        self.show_docs_window(&ctx);
        self.show_toast(&ctx);

        self.auto_build_tick(&ctx);
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        self.handle_screenshot(&ctx);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::bg().to_normalized_gamma_f32()
    }
}

// ── 小工具与绘制辅助 ──────────────────────────────────────────────────

fn header_button(ui: &mut Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(theme::text(label, 13.0, theme::fg()))
        .fill(theme::surface())
        .stroke(Stroke::new(1.0, theme::border()))
        .corner_radius(9)
        .min_size(egui::vec2(0.0, 32.0));
    ui.add(btn)
}

fn section_title(ui: &mut Ui, index: &str, title: &str) {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::hover());
        let p = ui.painter().clone();
        p.circle_filled(rect.center(), 9.0, theme::primary_soft());
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            index,
            theme::bold_font(11.0),
            theme::primary_text(),
        );
        ui.add_space(1.0);
        ui.label(theme::bold(title, 13.5, theme::fg()));
    });
    ui.add_space(5.0);
}

fn hint(ui: &mut Ui, text: impl Into<String>) {
    ui.label(theme::text(text, 11.5, theme::text_muted()));
}

/// 等宽分段选择按钮（选中项高亮）；返回是否发生变化。
fn pill_group<T: Copy + PartialEq>(ui: &mut Ui, current: &mut T, options: &[(T, &str)]) -> bool {
    let total_w = ui.available_width();
    let n = options.len().max(1) as f32;
    let gap = 6.0;
    let w = ((total_w - gap * (n - 1.0)) / n).floor().max(40.0);
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (val, label) in options {
            let selected = *current == *val;
            let (fill, fg, stroke) = if selected {
                (
                    theme::primary_soft(),
                    theme::primary_text(),
                    Stroke::new(1.2, theme::primary()),
                )
            } else {
                (
                    theme::surface(),
                    theme::text_sub(),
                    Stroke::new(1.0, theme::border()),
                )
            };
            let text = if selected {
                theme::bold(*label, 12.5, fg)
            } else {
                theme::text(*label, 12.5, fg)
            };
            let btn = egui::Button::new(text)
                .fill(fill)
                .stroke(stroke)
                .corner_radius(9);
            if ui.add_sized([w, 30.0], btn).clicked() && !selected {
                *current = *val;
                changed = true;
            }
        }
    });
    changed
}

/// 圆形材质色块；选中时外圈高亮。
fn swatch(ui: &mut Ui, color: Color32, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(36.0, 34.0), Sense::click());
    let c = rect.center();
    let p = ui.painter();
    if selected {
        p.circle_stroke(c, 15.5, Stroke::new(2.0, theme::primary()));
    } else if response.hovered() {
        p.circle_stroke(c, 15.5, Stroke::new(1.5, theme::border_strong()));
    }
    p.circle_filled(c, 11.5, color);
    // 给浅色色块加一圈淡描边，避免融进白底
    p.circle_stroke(c, 11.5, Stroke::new(1.0, Color32::from_rgba_unmultiplied(20, 28, 40, 40)));
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn docs_chip(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let (fill, fg, stroke) = if selected {
        (
            theme::primary_soft(),
            theme::primary_text(),
            Stroke::new(1.2, theme::primary()),
        )
    } else {
        (
            theme::surface(),
            theme::text_sub(),
            Stroke::new(1.0, theme::border()),
        )
    };
    let text = if selected {
        theme::bold(label, 12.0, fg)
    } else {
        theme::text(label, 12.0, fg)
    };
    let btn = egui::Button::new(text)
        .fill(fill)
        .stroke(stroke)
        .corner_radius(8);
    ui.add(btn)
}

fn stat_row(ui: &mut Ui, key: &str, value: &str) {
    ui.label(theme::text(key, 12.0, theme::text_sub()));
    ui.label(theme::bold(value, 12.5, theme::fg()));
    ui.end_row();
}

fn rgb_to_color(rgb: [f32; 3]) -> Color32 {
    let f = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(f(rgb[0]), f(rgb[1]), f(rgb[2]))
}

/// 在视口内画一个半透明深色信息胶囊。
fn paint_chip(ui: &Ui, bounds: Rect, anchor: Align2, margin: egui::Vec2, text: &str, size: f32) {
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        theme::font(size),
        Color32::from_rgb(236, 241, 249),
    );
    let pad = egui::vec2(10.0, 5.0);
    let chip_size = galley.size() + pad * 2.0;
    let area = Rect::from_min_max(
        bounds.min + egui::vec2(margin.x.abs(), margin.y.abs()),
        bounds.max - egui::vec2(margin.x.abs(), margin.y.abs()),
    );
    let chip = anchor.align_size_within_rect(chip_size, area);
    ui.painter()
        .rect_filled(chip, 8, Color32::from_rgba_unmultiplied(12, 18, 30, 150));
    ui.painter().galley(chip.min + pad, galley, Color32::WHITE);
}

/// 给 RGBA 画面加圆角 alpha 遮罩（四角外透明 + 1px 抗锯齿）。
fn round_corners_alpha(rgba: &mut [u8], w: u32, h: u32, radius: f32) {
    let r = radius.clamp(0.0, w.min(h) as f32 * 0.5);
    if r < 0.5 {
        return;
    }
    let wf = w as f32;
    let hf = h as f32;
    for y in 0..h {
        let py = y as f32 + 0.5;
        // 只处理上下两条可能落在圆角区域的带，中间行整行跳过
        if py >= r && py <= hf - r {
            continue;
        }
        for x in 0..w {
            let px = x as f32 + 0.5;
            let cx = if px < r {
                r
            } else if px > wf - r {
                wf - r
            } else {
                px
            };
            let cy = if py < r {
                r
            } else if py > hf - r {
                hf - r
            } else {
                py
            };
            let dx = px - cx;
            let dy = py - cy;
            let d = (dx * dx + dy * dy).sqrt();
            if d > r - 0.5 {
                let a = (r + 0.5 - d).clamp(0.0, 1.0);
                let idx = ((y * w + x) * 4 + 3) as usize;
                rgba[idx] = ((rgba[idx] as f32) * a).round() as u8;
            }
        }
    }
}

fn line_col_of(text: &str, char_idx: usize) -> (usize, usize) {
    let mut line = 1usize;
    let mut col = 1usize;
    for (n, ch) in text.chars().enumerate() {
        if n >= char_idx {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

fn fmt_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

fn fmt_bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.2} MB", n as f64 / (1024.0 * 1024.0))
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}