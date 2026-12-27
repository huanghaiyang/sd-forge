//! geoFunc 词法分析：把源码切分为带字节区间（Span）的 Token 流。

/// 源码中的字节区间 `[start, end)`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub fn merge(a: Span, b: Span) -> Span {
        Span::new(a.start.min(b.start), a.end.max(b.end))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(f32),
    Ident(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Semi,
    Eq,
    Dot,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    StarStar,
    Pipe,
    Amp,
    Caret,
    Eof,
}

impl Tok {
    /// 用于报错时展示的符号名。
    pub fn describe(&self) -> String {
        match self {
            Tok::Num(v) => format!("数字 {v}"),
            Tok::Ident(s) => format!("`{s}`"),
            Tok::LParen => "`(`".into(),
            Tok::RParen => "`)`".into(),
            Tok::LBracket => "`[`".into(),
            Tok::RBracket => "`]`".into(),
            Tok::Comma => "`,`".into(),
            Tok::Semi => "`;`".into(),
            Tok::Eq => "`=`".into(),
            Tok::Dot => "`.`".into(),
            Tok::Plus => "`+`".into(),
            Tok::Minus => "`-`".into(),
            Tok::Star => "`*`".into(),
            Tok::Slash => "`/`".into(),
            Tok::Percent => "`%`".into(),
            Tok::StarStar => "`**`".into(),
            Tok::Pipe => "`|`".into(),
            Tok::Amp => "`&`".into(),
            Tok::Caret => "`^`".into(),
            Tok::Eof => "程序结尾".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct LexError {
    pub message: String,
    pub span: Span,
}

/// 行号 / 列号换算（行、列均从 1 开始；列按字符计数）。
#[derive(Clone, Debug)]
pub struct LineMap {
    line_starts: Vec<usize>,
    len: usize,
}

impl LineMap {
    pub fn new(src: &str) -> Self {
        let mut line_starts = vec![0usize];
        for (i, b) in src.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        Self {
            line_starts,
            len: src.len(),
        }
    }

    /// 返回 (行号, 列号)，均从 1 开始。
    pub fn line_col(&self, src: &str, byte: usize) -> (usize, usize) {
        let byte = byte.min(self.len);
        let line_idx = self.line_starts.partition_point(|&s| s <= byte).saturating_sub(1);
        let line_start = self.line_starts[line_idx];
        let col = src
            .get(line_start..byte)
            .map(|s| s.chars().count())
            .unwrap_or(0)
            + 1;
        (line_idx + 1, col)
    }

    pub fn line_of(&self, byte: usize) -> usize {
        self.line_starts
            .partition_point(|&s| s <= byte.min(self.len))
            .saturating_sub(1)
    }

    pub fn line_range(&self, src: &str, line_idx: usize) -> (usize, usize) {
        let start = self.line_starts[line_idx];
        let end = self
            .line_starts
            .get(line_idx + 1)
            .map(|&s| s)
            .unwrap_or(src.len());
        (start, end)
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }
}

pub fn tokenize(src: &str) -> Result<Vec<Token>, LexError> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut out = Vec::new();

    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' | b'\n' => {
                i += 1;
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'/' => {
                i += 2;
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'*' => {
                let start = i;
                i += 2;
                let mut closed = false;
                while i + 1 < len {
                    if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        i += 2;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    return Err(LexError {
                        message: "块注释 `/*` 没有闭合".into(),
                        span: Span::new(start, len),
                    });
                }
            }
            b'0'..=b'9' => {
                let start = i;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                // 小数点后必须紧跟数字，避免把 `1.` 之类的残缺写法吞掉
                if i + 1 < len && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                    i += 1;
                    while i < len && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                // 科学计数法
                if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
                    let mut j = i + 1;
                    if j < len && (bytes[j] == b'+' || bytes[j] == b'-') {
                        j += 1;
                    }
                    if j < len && bytes[j].is_ascii_digit() {
                        j += 1;
                        while j < len && bytes[j].is_ascii_digit() {
                            j += 1;
                        }
                        i = j;
                    } else {
                        return Err(LexError {
                            message: "科学计数法缺少指数（例如 `1e-3`）".into(),
                            span: Span::new(start, j.min(len)),
                        });
                    }
                }
                let text = &src[start..i];
                let value: f32 = text.parse().map_err(|_| LexError {
                    message: format!("无法解析的数字 `{text}`"),
                    span: Span::new(start, i),
                })?;
                if !value.is_finite() {
                    return Err(LexError {
                        message: format!("数字 `{text}` 超出可表示范围"),
                        span: Span::new(start, i),
                    });
                }
                out.push(Token {
                    tok: Tok::Num(value),
                    span: Span::new(start, i),
                });
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                out.push(Token {
                    tok: Tok::Ident(src[start..i].to_string()),
                    span: Span::new(start, i),
                });
            }
            b'(' | b')' | b'[' | b']' | b',' | b';' | b'=' | b'.' | b'+' | b'-' | b'/'
            | b'%' | b'|' | b'&' | b'^' => {
                let tok = match b {
                    b'(' => Tok::LParen,
                    b')' => Tok::RParen,
                    b'[' => Tok::LBracket,
                    b']' => Tok::RBracket,
                    b',' => Tok::Comma,
                    b';' => Tok::Semi,
                    b'=' => Tok::Eq,
                    b'.' => Tok::Dot,
                    b'+' => Tok::Plus,
                    b'-' => Tok::Minus,
                    b'/' => Tok::Slash,
                    b'%' => Tok::Percent,
                    b'|' => Tok::Pipe,
                    b'&' => Tok::Amp,
                    b'^' => Tok::Caret,
                    _ => unreachable!(),
                };
                out.push(Token {
                    tok,
                    span: Span::new(i, i + 1),
                });
                i += 1;
            }
            b'*' => {
                if i + 1 < len && bytes[i + 1] == b'*' {
                    out.push(Token {
                        tok: Tok::StarStar,
                        span: Span::new(i, i + 2),
                    });
                    i += 2;
                } else {
                    out.push(Token {
                        tok: Tok::Star,
                        span: Span::new(i, i + 1),
                    });
                    i += 1;
                }
            }
            _ => {
                // 取完整 UTF-8 字符作为错误区间
                let ch = src[i..].chars().next().unwrap();
                let end = i + ch.len_utf8();
                let message = if ch == '，' || ch == '；' || ch == '（' || ch == '）' || ch == '。' {
                    format!("检测到全角标点 `{ch}`，请改用半角符号")
                } else if ch == '×' || ch == '·' {
                    "检测到 `×`，乘法请使用 `*`".into()
                } else if ch == '—' || ch == '–' {
                    "检测到长横线，减法请使用 `-`".into()
                } else {
                    format!("不支持的字符 `{ch}`")
                };
                return Err(LexError {
                    message,
                    span: Span::new(i, end),
                });
            }
        }
    }

    out.push(Token {
        tok: Tok::Eof,
        span: Span::new(len, len),
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_idents() {
        let toks = tokenize("let a = 1.5 + 2e-3; // 注释\n/* 块 */ sphere(1)").unwrap();
        let kinds: Vec<String> = toks.iter().map(|t| format!("{:?}", t.tok)).collect();
        assert!(kinds.contains(&"Num(1.5)".to_string()));
        assert!(kinds.contains(&"Num(0.002)".to_string()));
        assert_eq!(toks.last().unwrap().tok, Tok::Eof);
    }

    #[test]
    fn fullwidth_punct_hint() {
        let err = tokenize("let a = 1；").unwrap_err();
        assert!(err.message.contains("全角标点"));
    }

    #[test]
    fn line_col() {
        let src = "abc\ndef\n中文";
        let map = LineMap::new(src);
        assert_eq!(map.line_col(src, 0), (1, 1));
        assert_eq!(map.line_col(src, 4), (2, 1));
        let zh = src.find("中").unwrap();
        assert_eq!(map.line_col(src, zh), (3, 1));
        assert_eq!(map.line_col(src, zh + 3), (3, 2));
    }

    #[test]
    fn unclosed_block_comment() {
        assert!(tokenize("/* abc").is_err());
    }
}