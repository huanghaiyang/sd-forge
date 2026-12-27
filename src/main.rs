#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;

fn main() {
    if let Err(err) = run() {
        let _ = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("SDForge 启动失败")
            .set_description(format!("{err:#}"))
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

fn run() -> anyhow::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("SDForge · 几何语言 geoFunc 3D 模型生成器")
        .with_app_id("sdforge")
        .with_inner_size([1480.0, 920.0])
        .with_min_inner_size([1180.0, 740.0])
        .with_icon(load_icon());
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    // 可选命令行参数：要打开的 .geo 文件路径。
    let initial_file: Option<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .find(|p| p.is_file());
    eframe::run_native(
        "SDForge",
        options,
        Box::new(move |cc| {
            ui::theme::install(&cc.egui_ctx);
            Ok(Box::new(ui::app::App::new(cc, initial_file)))
        }),
    )
    .map_err(|err| anyhow::anyhow!("无法启动图形界面：{err}"))?;
    Ok(())
}

/// egui 窗口图标（任务栏 / 标题栏 / Alt+Tab）：128×128 原始 RGBA，由 scripts/gen_icon.py 生成。
fn load_icon() -> Arc<egui::IconData> {
    const ICON_RGBA: &[u8] = include_bytes!("../assets/icon_128.rgba");
    Arc::new(egui::IconData {
        rgba: ICON_RGBA.to_vec(),
        width: 128,
        height: 128,
    })
}