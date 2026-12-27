//! geoFunc 语法高亮：把源码切成带颜色的文本段，生成编辑器用的 `LayoutJob`。

use eframe::egui::text::LayoutJob;
use eframe::egui::{Color32, FontFamily, FontId, TextFormat};
use sdforge::eval;

/// 编辑器字号（与行号、状态栏共用）。
pub const EDITOR_FONT_SIZE: f32 = 13.5;

pub fn mono_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

// 配色：浅色编辑器底上的高对比但不过分鲜艳的语法色。
const C_DEFAULT: Color32 = Color32::from_rgb(26, 36, 52);
const C_COMMENT: Color32 = Color32::from_rgb(120, 136, 156);
const C_KEYWORD: Color32 = Color32::from_rgb(124, 58, 237);
const C_NUMBER: Color32 = Color32::from_rgb(194, 65, 12);
const C_BUILTIN: Color32 = Color32::from_rgb(29, 78, 216);
const C_FUNC: Color32 = Color32::from_rgb(37, 99, 235);
const C_METHOD: Color32 = Color32::from_rgb(15, 118, 110);
const C_CONST: Color32 = Color32::from_rgb(14, 116, 144);
const C_OP: Color32 = Color32::from_rgb(71, 85, 105);
const C_PUNCT: Color32 = Color32::from_rgb(100, 116, 139);

/// 为整段源码生成一个带语法着色的 `LayoutJob`。
///
/// `wrap_width` 传 `f32::INFINITY` 表示不自动折行（编辑器使用横向滚动）。
pub fn layout_job(text: &str, wrap_width: f32, font_id: &FontId, line_height: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let fmt = |color: Color32| TextFormat {
        font_id: font_id.clone(),
        color,
        line_height: Some(line_height),
        ..Default::default()
    };

    let b = text.as_bytes();
    let mut i = 0usize;
    // 上一个非空白字符（用于识别 `.方法名`）。
    let mut prev_non_space: Option<u8> = None;

    while i < b.len() {
        let c = b[i];

        // 行注释 // ...
        if c == b'/' && i + 1 < b.len() && b[i + 1] == b'/' {
            let start = i;
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            job.append(&text[start..i], 0.0, fmt(C_COMMENT));
            continue;
        }
        // 块注释 /* ... */
        if c == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(b.len());
            job.append(&text[start..i], 0.0, fmt(C_COMMENT));
            continue;
        }
        // 数字字面量
        if c.is_ascii_digit() || (c == b'.' && i + 1 < b.len() && b[i + 1].is_ascii_digit()) {
            let start = i;
            if c == b'0' && i + 1 < b.len() && (b[i + 1] == b'x' || b[i + 1] == b'X') {
                i += 2;
                while i < b.len() && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
            } else {
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                    i += 1;
                }
                if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                    let save = i;
                    i += 1;
                    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
                        i += 1;
                    }
                    if i < b.len() && b[i].is_ascii_digit() {
                        while i < b.len() && b[i].is_ascii_digit() {
                            i += 1;
                        }
                    } else {
                        i = save;
                    }
                }
            }
            job.append(&text[start..i], 0.0, fmt(C_NUMBER));
            prev_non_space = Some(b'0');
            continue;
        }
        // 标识符 / 关键字 / 内置函数 / 方法名
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let word = &text[start..i];
            let is_method = prev_non_space == Some(b'.');
            let mut j = i;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let is_call = j < b.len() && b[j] == b'(';
            let color = if is_method {
                C_METHOD
            } else if word == "let" || word == "def" {
                C_KEYWORD
            } else if word == "pi" || word == "tau" {
                C_CONST
            } else if eval::is_builtin(word) {
                C_BUILTIN
            } else if is_call {
                C_FUNC
            } else {
                C_DEFAULT
            };
            job.append(word, 0.0, fmt(color));
            prev_non_space = Some(b'a');
            continue;
        }
        // 空白（遇到换行后重置 `.` 判定）
        if c.is_ascii_whitespace() {
            let start = i;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if text[start..i].contains('\n') {
                prev_non_space = None;
            }
            job.append(&text[start..i], 0.0, fmt(C_DEFAULT));
            continue;
        }
        // 其余单字符（按 UTF-8 字符边界推进，兼容中文等非 ASCII 字符）
        let ch_len = text[i..].chars().next().map(|ch| ch.len_utf8()).unwrap_or(1);
        let s = &text[i..i + ch_len];
        let color = match c {
            b'|' | b'^' | b'&' | b'+' | b'-' | b'*' | b'/' | b'%' | b'=' => C_OP,
            b'(' | b')' | b'[' | b']' | b'{' | b'}' | b',' | b';' | b'.' | b':' => C_PUNCT,
            _ => C_DEFAULT,
        };
        job.append(s, 0.0, fmt(color));
        prev_non_space = Some(c);
        i += ch_len;
    }

    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_covers_entire_source() {
        let src = "// 注释\nlet r = 1.5; /* 块\n注释 */\ndef f(a) = sphere(a).move(0, 0, 1) | pi;\n";
        let font = mono_font(EDITOR_FONT_SIZE);
        let job = layout_job(src, f32::INFINITY, &font, 18.0);
        let joined: String = job.text.clone();
        assert_eq!(joined, src);
        assert!(job.sections.len() > 10);
    }

    #[test]
    fn keyword_and_builtin_get_distinct_colors() {
        let font = mono_font(EDITOR_FONT_SIZE);
        let job = layout_job("let s = sphere(1).move(0, 0, 1); // hi", f32::INFINITY, &font, 18.0);
        let color_of = |needle: &str| {
            job.sections
                .iter()
                .find(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0] == needle)
                .map(|s| s.format.color)
        };
        assert_eq!(color_of("let"), Some(C_KEYWORD));
        assert_eq!(color_of("sphere"), Some(C_BUILTIN));
        assert_eq!(color_of("move"), Some(C_METHOD));
        assert_eq!(color_of("// hi"), Some(C_COMMENT));
    }
}