//! 界面主题：浅色配色 + 中文字体注册（与 SDForge 视觉规范一致）。

use eframe::egui::{
    self, Color32, Context, FontData, FontDefinitions, FontFamily, FontId, RichText, Stroke,
    TextStyle, Visuals, vec2,
};
use std::path::Path;
use std::sync::Arc;

// ── 配色 ────────────────────────────────────────────────────────────────
pub fn bg() -> Color32 {
    Color32::from_rgb(243, 246, 251)
}
pub fn surface() -> Color32 {
    Color32::from_rgb(255, 255, 255)
}
pub fn surface_alt() -> Color32 {
    Color32::from_rgb(247, 249, 252)
}
pub fn border() -> Color32 {
    Color32::from_rgb(227, 233, 241)
}
pub fn border_strong() -> Color32 {
    Color32::from_rgb(201, 211, 224)
}
pub fn fg() -> Color32 {
    Color32::from_rgb(22, 32, 46)
}
pub fn text_sub() -> Color32 {
    Color32::from_rgb(94, 108, 130)
}
pub fn text_muted() -> Color32 {
    Color32::from_rgb(147, 160, 178)
}
pub fn primary() -> Color32 {
    Color32::from_rgb(43, 110, 255)
}
pub fn primary_soft() -> Color32 {
    Color32::from_rgb(233, 241, 255)
}
pub fn primary_text() -> Color32 {
    Color32::from_rgb(34, 92, 224)
}
pub fn ink() -> Color32 {
    Color32::from_rgb(20, 28, 40)
}
pub fn danger() -> Color32 {
    Color32::from_rgb(229, 72, 77)
}
pub fn danger_soft() -> Color32 {
    Color32::from_rgb(254, 236, 237)
}
pub fn danger_text() -> Color32 {
    Color32::from_rgb(153, 27, 27)
}
pub fn success() -> Color32 {
    Color32::from_rgb(14, 159, 110)
}
pub fn success_soft() -> Color32 {
    Color32::from_rgb(228, 247, 241)
}
pub fn warn() -> Color32 {
    Color32::from_rgb(180, 83, 9)
}
pub fn warn_soft() -> Color32 {
    Color32::from_rgb(254, 243, 199)
}

// ── 字体 ────────────────────────────────────────────────────────────────
pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn bold_family() -> FontFamily {
    FontFamily::Name(Arc::from("bold"))
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

pub fn text(value: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(value).font(font(size)).color(color)
}

pub fn bold(value: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(value).font(bold_font(size)).color(color)
}

/// 安装字体并应用整体样式（只在程序启动时调用一次）。
pub fn install(ctx: &Context) {
    install_fonts(ctx);
    apply(ctx);
}

fn apply(ctx: &Context) {
    ctx.set_theme(egui::ThemePreference::Light);
    let mut visuals = Visuals::light();
    visuals.panel_fill = bg();
    visuals.window_fill = surface();
    visuals.extreme_bg_color = surface_alt();
    visuals.faint_bg_color = surface_alt();
    visuals.override_text_color = Some(fg());
    visuals.selection.bg_fill = primary_soft();
    visuals.selection.stroke = Stroke::new(1.0, primary());
    visuals.hyperlink_color = primary();
    visuals.widgets.noninteractive.bg_fill = surface();
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, fg());
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, border());
    visuals.widgets.inactive.bg_fill = surface();
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, border());
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, fg());
    visuals.widgets.hovered.bg_fill = surface_alt();
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, border_strong());
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, fg());
    visuals.widgets.active.bg_fill = primary_soft();
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, primary());
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, fg());
    visuals.widgets.open.bg_fill = surface();
    visuals.widgets.open.weak_bg_fill = surface();
    ctx.set_visuals(visuals.clone());

    ctx.all_styles_mut(|style| {
        style.visuals = visuals.clone();
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size = vec2(36.0, 30.0);
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.floating = true;
        style.text_styles.insert(TextStyle::Body, font(14.0));
        style.text_styles.insert(TextStyle::Button, font(13.5));
        style.text_styles.insert(TextStyle::Small, font(12.0));
        style.text_styles.insert(TextStyle::Monospace, font(13.0));
        style.text_styles.insert(TextStyle::Heading, bold_font(22.0));
    });
}

fn install_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();

    let regular_candidates: &[&str] = &[
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\msyh.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
        "/System/Library/Fonts/PingFang.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    ];
    let bold_candidates: &[&str] = &[
        r"C:\Windows\Fonts\msyhbd.ttc",
        r"C:\Windows\Fonts\msyhbd.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        "/System/Library/Fonts/PingFang.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Bold.ttc",
    ];

    let regular = read_first(regular_candidates).or_else(|| read_first(bold_candidates));
    let bold = read_first(bold_candidates).or_else(|| regular.clone());

    let has_regular = if let Some(bytes) = regular {
        fonts
            .font_data
            .insert("cjk".to_string(), Arc::new(FontData::from_owned(bytes)));
        true
    } else {
        false
    };
    let has_bold = if let Some(bytes) = bold {
        fonts
            .font_data
            .insert("cjk_bold".to_string(), Arc::new(FontData::from_owned(bytes)));
        true
    } else {
        false
    };

    let default_prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    if has_regular {
        // CJK 字体放在最前：中英文都用同一种字体的字形，观感统一。
        let prop = fonts.families.entry(FontFamily::Proportional).or_default();
        prop.retain(|name| name != "cjk");
        prop.insert(0, "cjk".to_string());
        // 代码编辑器使用等宽字体，中文注释回退到 CJK 字体。
        let mono = fonts.families.entry(FontFamily::Monospace).or_default();
        if !mono.iter().any(|name| name == "cjk") {
            mono.push("cjk".to_string());
        }
    }

    let mut bold_chain = Vec::new();
    if has_bold {
        bold_chain.push("cjk_bold".to_string());
    }
    if has_regular {
        bold_chain.push("cjk".to_string());
    }
    for name in &default_prop {
        if !bold_chain.contains(name) {
            bold_chain.push(name.clone());
        }
    }
    fonts.families.insert(bold_family(), bold_chain);

    ctx.set_fonts(fonts);
}

fn read_first(paths: &[&str]) -> Option<Vec<u8>> {
    for path in paths {
        if Path::new(path).is_file() {
            if let Ok(bytes) = std::fs::read(path) {
                if !bytes.is_empty() {
                    return Some(bytes);
                }
            }
        }
    }
    None
}