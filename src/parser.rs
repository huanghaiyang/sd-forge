//! geoFunc 语法分析：递归下降解析为 AST。
//!
//! 运算符优先级（由低到高）：
//! `|`  →  `^`  →  `&`  →  `+ -`  →  `* / %`  →  一元 `-`  →  `**`  →  后缀调用/方法
//! 其中 `+ -` 对数字是加减法，对图形是并集 / 差集。

use crate::ast::{BinOp, Expr, Param, Program, Stmt};
use crate::lexer::{Span, Tok, Token, tokenize};

#[derive(Clone, Debug)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

pub fn parse_program(src: &str) -> Result<Program, ParseError> {
    let tokens = tokenize(src).map_err(|e| ParseError {
        message: e.message,
        span: e.span,
    })?;
    let mut p = Parser { toks: tokens, pos: 0 };
    p.parse_program()
}

struct Parser {
    toks: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.toks[self.pos.min(self.toks.len() - 1)]
    }

    fn advance(&mut self) -> Token {
        let t = self.peek().clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek().tok, Tok::Eof)
    }

    fn err<T>(&self, message: impl Into<String>, span: Span) -> Result<T, ParseError> {
        Err(ParseError {
            message: message.into(),
            span,
        })
    }

    fn err_here<T>(&self, message: impl Into<String>) -> Result<T, ParseError> {
        self.err(message, self.peek().span)
    }

    fn is_ident(&self, name: &str) -> bool {
        matches!(&self.peek().tok, Tok::Ident(s) if s == name)
    }

    fn expect(&mut self, tok: Tok, what: &str) -> Result<Token, ParseError> {
        if self.peek().tok == tok {
            Ok(self.advance())
        } else {
            self.err_here(format!(
                "预期 {what}，但遇到 {}",
                self.peek().tok.describe()
            ))
        }
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Span), ParseError> {
        match &self.peek().tok {
            Tok::Ident(s) if s != "let" && s != "def" => {
                let s = s.clone();
                let sp = self.advance().span;
                Ok((s, sp))
            }
            _ => self.err_here(format!(
                "预期 {what}，但遇到 {}",
                self.peek().tok.describe()
            )),
        }
    }

    fn parse_program(&mut self) -> Result<Program, ParseError> {
        let mut stmts = Vec::new();
        while !self.at_eof() {
            if self.is_ident("let") {
                let kw = self.advance();
                let (name, name_span) = self.expect_ident("变量名")?;
                self.expect(Tok::Eq, "`=`（let 语句格式：let 名字 = 表达式;）")?;
                let value = self.parse_expr()?;
                if !matches!(self.peek().tok, Tok::Semi) {
                    return self.err_here(format!(
                        "let 语句缺少分号 `;`（在 {} 之前）",
                        self.peek().tok.describe()
                    ));
                }
                let semi = self.advance();
                let span = Span::merge(kw.span, semi.span);
                stmts.push(Stmt::Let {
                    name,
                    name_span,
                    value,
                    span,
                });
            } else if self.is_ident("def") {
                let kw = self.advance();
                let (name, name_span) = self.expect_ident("函数名")?;
                self.expect(Tok::LParen, "`(`（def 语句格式：def 名字(参数...) = 表达式;）")?;
                let mut params = Vec::new();
                if !matches!(self.peek().tok, Tok::RParen) {
                    loop {
                        let (pname, pspan) = self.expect_ident("参数名")?;
                        if params.iter().any(|p: &Param| p.name == pname) {
                            return self.err(format!("函数参数 `{pname}` 重复定义"), pspan);
                        }
                        params.push(Param {
                            name: pname,
                            span: pspan,
                        });
                        if matches!(self.peek().tok, Tok::Comma) {
                            self.advance();
                            continue;
                        }
                        break;
                    }
                }
                self.expect(Tok::RParen, "`)`")?;
                self.expect(Tok::Eq, "`=`")?;
                let body = self.parse_expr()?;
                if !matches!(self.peek().tok, Tok::Semi) {
                    return self.err_here(format!(
                        "def 语句缺少分号 `;`（在 {} 之前）",
                        self.peek().tok.describe()
                    ));
                }
                let semi = self.advance();
                let span = Span::merge(kw.span, semi.span);
                stmts.push(Stmt::Def {
                    name,
                    name_span,
                    params,
                    body,
                    span,
                });
            } else {
                let expr = self.parse_expr()?;
                if matches!(self.peek().tok, Tok::Semi) {
                    self.advance();
                } else if !self.at_eof() {
                    return self.err_here(format!(
                        "语句之间需要分号 `;`，但遇到 {}",
                        self.peek().tok.describe()
                    ));
                }
                stmts.push(Stmt::Expr(expr));
            }
        }
        if stmts.is_empty() {
            return self.err("程序为空：至少需要一个表达式作为模型", Span::new(0, 0));
        }
        Ok(Program { stmts })
    }

    // ── 表达式层级 ──────────────────────────────────────────────────────

    fn parse_expr(&mut self) -> Result<Expr, ParseError> {
        self.parse_union()
    }

    fn parse_union(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_xor()?;
        while matches!(self.peek().tok, Tok::Pipe) {
            self.advance();
            let rhs = self.parse_xor()?;
            let span = Span::merge(lhs.span(), rhs.span());
            lhs = Expr::Bin(BinOp::Union, Box::new(lhs), Box::new(rhs), span);
        }
        Ok(lhs)
    }

    fn parse_xor(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_intersect()?;
        while matches!(self.peek().tok, Tok::Caret) {
            self.advance();
            let rhs = self.parse_intersect()?;
            let span = Span::merge(lhs.span(), rhs.span());
            lhs = Expr::Bin(BinOp::Xor, Box::new(lhs), Box::new(rhs), span);
        }
        Ok(lhs)
    }

    fn parse_intersect(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_add()?;
        while matches!(self.peek().tok, Tok::Amp) {
            self.advance();
            let rhs = self.parse_add()?;
            let span = Span::merge(lhs.span(), rhs.span());
            lhs = Expr::Bin(BinOp::Intersect, Box::new(lhs), Box::new(rhs), span);
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_mul()?;
        loop {
            let op = match self.peek().tok {
                Tok::Plus => BinOp::Add,
                Tok::Minus => BinOp::Sub,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_mul()?;
            let span = Span::merge(lhs.span(), rhs.span());
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs), span);
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek().tok {
                Tok::Star => BinOp::Mul,
                Tok::Slash => BinOp::Div,
                Tok::Percent => BinOp::Rem,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_unary()?;
            let span = Span::merge(lhs.span(), rhs.span());
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs), span);
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, ParseError> {
        if matches!(self.peek().tok, Tok::Minus) {
            let m = self.advance();
            let inner = self.parse_unary()?;
            let span = Span::merge(m.span, inner.span());
            return Ok(Expr::Neg(Box::new(inner), span));
        }
        self.parse_power()
    }

    fn parse_power(&mut self) -> Result<Expr, ParseError> {
        let base = self.parse_postfix()?;
        if matches!(self.peek().tok, Tok::StarStar) {
            self.advance();
            // 右结合：2 ** 3 ** 2 = 2 ** (3 ** 2)
            let exp = self.parse_unary()?;
            let span = Span::merge(base.span(), exp.span());
            return Ok(Expr::Bin(BinOp::Pow, Box::new(base), Box::new(exp), span));
        }
        Ok(base)
    }

    fn parse_postfix(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.parse_primary()?;
        loop {
            match self.peek().tok {
                Tok::LParen => {
                    let (name, name_span) = match &expr {
                        Expr::Var(name, span) => (name.clone(), *span),
                        _ => {
                            return self.err_here(
                                "只有函数名可以调用（形如 `sphere(1)`）",
                            );
                        }
                    };
                    let (args, rparen) = self.parse_args()?;
                    let span = Span::merge(name_span, rparen.span);
                    expr = Expr::Call {
                        name,
                        name_span,
                        args,
                        span,
                    };
                }
                Tok::Dot => {
                    self.advance();
                    let (name, name_span) = self.expect_ident("方法名")?;
                    if !matches!(self.peek().tok, Tok::LParen) {
                        return self.err_here(format!(
                            "方法 `.{name}` 后面需要括号调用，例如 `.move(1, 0, 0)`"
                        ));
                    }
                    let (args, rparen) = self.parse_args()?;
                    let span = Span::merge(expr.span(), rparen.span);
                    expr = Expr::Method {
                        recv: Box::new(expr),
                        name,
                        name_span,
                        args,
                        span,
                    };
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    /// 解析 `(args...)`，返回参数列表与右括号 Token。
    fn parse_args(&mut self) -> Result<(Vec<Expr>, Token), ParseError> {
        self.expect(Tok::LParen, "`(`")?;
        let mut args = Vec::new();
        if !matches!(self.peek().tok, Tok::RParen) {
            loop {
                if matches!(self.peek().tok, Tok::RParen) {
                    // 允许尾随逗号
                    break;
                }
                args.push(self.parse_expr()?);
                if matches!(self.peek().tok, Tok::Comma) {
                    self.advance();
                    continue;
                }
                break;
            }
        }
        let rparen = self.expect(Tok::RParen, "`)`")?;
        Ok((args, rparen))
    }

    fn parse_primary(&mut self) -> Result<Expr, ParseError> {
        let tok = self.peek().clone();
        match tok.tok {
            Tok::Num(v) => {
                self.advance();
                Ok(Expr::Num(v, tok.span))
            }
            Tok::Ident(name) => {
                if name == "let" || name == "def" {
                    return self.err(
                        format!("关键字 `{name}` 不能出现在表达式里"),
                        tok.span,
                    );
                }
                self.advance();
                Ok(Expr::Var(name, tok.span))
            }
            Tok::LParen => {
                self.advance();
                let inner = self.parse_expr()?;
                let _rp = self.expect(Tok::RParen, "`)`")?;
                Ok(inner)
            }
            Tok::LBracket => {
                self.advance();
                let mut items = Vec::new();
                if !matches!(self.peek().tok, Tok::RBracket) {
                    loop {
                        if matches!(self.peek().tok, Tok::RBracket) {
                            break;
                        }
                        items.push(self.parse_expr()?);
                        if matches!(self.peek().tok, Tok::Comma) {
                            self.advance();
                            continue;
                        }
                        break;
                    }
                }
                let rb = self.expect(Tok::RBracket, "`]`")?;
                let span = Span::merge(tok.span, rb.span);
                Ok(Expr::List(items, span))
            }
            Tok::Eof => self.err("表达式不完整：在程序结尾处缺少内容", tok.span),
            other => self.err(
                format!("这里需要一个表达式，但遇到 {}", other.describe()),
                tok.span,
            ),
        }
    }
}

