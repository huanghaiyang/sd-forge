//! 把应用图标与版本信息嵌入 Windows 可执行文件资源，
//! 使资源管理器、桌面快捷方式与任务栏显示正确的 SDForge 图标。

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let version = env!("CARGO_PKG_VERSION");
    let version4 = format!("{version}.0");

    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico")
        .set("ProductName", "SDForge")
        .set(
            "FileDescription",
            "SDForge —— 基于几何语言 geoFunc 与 Rust 的 3D 模型生成软件",
        )
        .set("FileVersion", &version4)
        .set("ProductVersion", &version4)
        .set("OriginalFilename", "sdforge.exe")
        .set(
            "LegalCopyright",
            "Copyright (c) 2026 SDForge contributors. MIT License.",
        );
    res.compile()
        .expect("无法编译 Windows 图标资源（需要 Windows SDK 的 rc.exe）");
}