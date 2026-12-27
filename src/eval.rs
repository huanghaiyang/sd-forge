//! geoFunc 求值器：把 AST 求值为二维 / 三维 SDF 树，再编译为字节码。
//!
//! 值是动态类型的：`Num`（数字）、`S2`（二维轮廓）、`S3`（三维模型）、
//! `List`（坐标列表）与 `Func`（用户用 `def` 定义的函数）。

use crate::ast::{BinOp, Expr, Program, Stmt};
use crate::bytecode::{CompiledSdf, compile};
use crate::lexer::Span;
use crate::math::{Axis, Vec2, Vec3};
use crate::sdf::{Sdf, Sdf2, Sdf2Ref, SdfRef};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct EvalError {
    pub message: String,
    pub span: Option<Span>,
}

impl EvalError {
    fn at(span: Span, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            span: Some(span),
        }
    }

    fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            span: None,
        }
    }
}

// ── 运行时值 ────────────────────────────────────────────────────────────

type Env = Rc<HashMap<String, Value>>;

#[derive(Clone)]
pub struct UserFunc {
    pub name: String,
    pub params: Vec<String>,
    pub body: Expr,
    pub captured: Env,
}

#[derive(Clone)]
pub enum Value {
    Num(f32),
    S2(Sdf2Ref),
    S3(SdfRef),
    List(Rc<Vec<Value>>),
    Func(Rc<UserFunc>),
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Num(_) => "数字",
            Value::S2(_) => "二维轮廓",
            Value::S3(_) => "三维模型",
            Value::List(_) => "列表",
            Value::Func(_) => "函数",
        }
    }
}

// ── 入口 ────────────────────────────────────────────────────────────────

pub fn evaluate_program(program: &Program) -> Result<CompiledSdf, EvalError> {
    let mut map: HashMap<String, Value> = HashMap::new();
    map.insert("pi".into(), Value::Num(std::f32::consts::PI));
    map.insert("tau".into(), Value::Num(std::f32::consts::TAU));
    let mut env: Env = Rc::new(map);
    let mut last: Option<Value> = None;
    let mut last_span: Option<Span> = None;

    for stmt in &program.stmts {
        match stmt {
            Stmt::Let {
                name,
                value,
                span: _,
                name_span: _,
            } => {
                let v = eval_expr(value, &env, 0)?;
                Rc::make_mut(&mut env).insert(name.clone(), v.clone());
                last = Some(v);
                last_span = Some(value.span());
            }
            Stmt::Def {
                name,
                params,
                body,
                .. 
            } => {
                let func = UserFunc {
                    name: name.clone(),
                    params: params.iter().map(|p| p.name.clone()).collect(),
                    body: body.clone(),
                    captured: env.clone(),
                };
                Rc::make_mut(&mut env).insert(name.clone(), Value::Func(Rc::new(func)));
            }
            Stmt::Expr(e) => {
                let v = eval_expr(e, &env, 0)?;
                last_span = Some(e.span());
                last = Some(v);
            }
        }
    }

    let Some(value) = last else {
        return Err(EvalError::plain(
            "程序没有生成任何模型（只有 let / def 语句，缺少最终的三维模型表达式）",
        ));
    };

    match value {
        Value::S3(root) => compile(&root).map_err(|m| EvalError {
            message: m,
            span: last_span,
        }),
        Value::S2(_) => Err(EvalError {
            message: "程序的结果是二维轮廓，还不是三维模型：请用 extrude(轮廓, 高度) 或 revolve(轮廓) 把它变成三维模型".into(),
            span: last_span,
        }),
        Value::Num(_) => Err(EvalError {
            message: "程序的结果是一个数字，不是三维模型（最后的表达式需要是一个三维模型）"
                .into(),
            span: last_span,
        }),
        Value::List(_) => Err(EvalError {
            message: "程序的结果是一个列表，不是三维模型（最后的表达式需要是一个三维模型）"
                .into(),
            span: last_span,
        }),
        Value::Func(_) => Err(EvalError {
            message: "程序的结果是一个函数，不是三维模型（最后的表达式需要是一个三维模型）"
                .into(),
            span: last_span,
        }),
    }
}

// ── 表达式求值 ──────────────────────────────────────────────────────────

const MAX_DEPTH: usize = 200;

fn eval_expr(expr: &Expr, env: &Env, depth: usize) -> Result<Value, EvalError> {
    if depth > MAX_DEPTH {
        return Err(EvalError::at(
            expr.span(),
            "表达式或函数调用嵌套过深（可能存在无限递归）",
        ));
    }
    match expr {
        Expr::Num(v, _) => Ok(Value::Num(*v)),
        Expr::Var(name, span) => {
            if let Some(v) = env.get(name) {
                return Ok(v.clone());
            }
            if is_builtin(name) {
                return Err(EvalError::at(
                    *span,
                    format!("`{name}` 是内置函数，调用时需要加括号，例如 `{name}(...)`"),
                ));
            }
            let hint = nearest(name, BUILTIN_DOCS.iter().filter(|d| !d.name.is_empty()).map(|d| d.name))
                .or_else(|| nearest(name, env.keys().map(|s| s.as_str())));
            let msg = match hint {
                Some(h) => format!("未定义的名称 `{name}`，你是不是想写 `{h}`？"),
                None => format!("未定义的名称 `{name}`"),
            };
            Err(EvalError::at(*span, msg))
        }
        Expr::List(items, _) => {
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(eval_expr(it, env, depth + 1)?);
            }
            Ok(Value::List(Rc::new(out)))
        }
        Expr::Neg(inner, span) => match eval_expr(inner, env, depth + 1)? {
            Value::Num(v) => Ok(Value::Num(-v)),
            other => Err(EvalError::at(
                *span,
                format!("负号 `-` 只能用于数字，不能用于{}", other.type_name()),
            )),
        },
        Expr::Bin(op, a_expr, b_expr, span) => {
            let a = eval_expr(a_expr, env, depth + 1)?;
            let b = eval_expr(b_expr, env, depth + 1)?;
            eval_bin(*op, a, b, *span)
        }
        Expr::Call {
            name,
            name_span,
            args,
            span,
        } => {
            let mut vals = Vec::with_capacity(args.len());
            for a in args {
                vals.push(eval_expr(a, env, depth + 1)?);
            }
            // 用户用 def 定义的函数优先于内置函数
            if let Some(Value::Func(f)) = env.get(name) {
                return call_user_func(f.clone(), &vals, *span, depth + 1);
            }
            if is_builtin(name) {
                return call_builtin(name, &vals, *span);
            }
            if env.contains_key(name) {
                return Err(EvalError::at(
                    *span,
                    format!("`{name}` 不是函数，不能加括号调用"),
                ));
            }
            let hint = nearest(name, BUILTIN_DOCS.iter().filter(|d| !d.name.is_empty()).map(|d| d.name))
                .or_else(|| {
                    nearest(
                        name,
                        env.iter()
                            .filter(|(_, v)| matches!(v, Value::Func(_)))
                            .map(|(k, _)| k.as_str()),
                    )
                });
            let msg = match hint {
                Some(h) => format!("未知函数 `{name}`，你是不是想用 `{h}`？"),
                None => format!("未知函数 `{name}`（可用 `list` 子命令或界面里的语言速查查看全部内置函数）"),
            };
            let _ = name_span;
            Err(EvalError::at(*span, msg))
        }
        Expr::Method {
            recv,
            name,
            name_span,
            args,
            span,
        } => {
            let recv_val = eval_expr(recv, env, depth + 1)?;
            let mut arg_vals = Vec::with_capacity(args.len());
            for a in args {
                arg_vals.push(eval_expr(a, env, depth + 1)?);
            }
            call_method(name, recv_val, arg_vals, *span, *name_span)
        }
    }
}

fn eval_bin(op: BinOp, a: Value, b: Value, span: Span) -> Result<Value, EvalError> {
    let num = |v: &Value| -> Option<f32> {
        if let Value::Num(x) = v { Some(*x) } else { None }
    };
    let op_sym = op.symbol();
    match op {
        BinOp::Add | BinOp::Sub => {
            if let (Some(x), Some(y)) = (num(&a), num(&b)) {
                let r = if matches!(op, BinOp::Add) { x + y } else { x - y };
                return finite_num(r, span, op_sym);
            }
            match (&a, &b) {
                (Value::S3(x), Value::S3(y)) => Ok(Value::S3(Arc::new(if matches!(op, BinOp::Add) {
                    Sdf::Union(vec![x.clone(), y.clone()])
                } else {
                    Sdf::Diff(x.clone(), y.clone())
                }))),
                (Value::S2(x), Value::S2(y)) => Ok(Value::S2(Arc::new(if matches!(op, BinOp::Add) {
                    Sdf2::Union(vec![x.clone(), y.clone()])
                } else {
                    Sdf2::Diff(x.clone(), y.clone())
                }))),
                _ => Err(EvalError::at(
                    span,
                    format!(
                        "运算符 `{op_sym}` 不能用于 {} 和 {}（数字与数字做算术，同类图形做集合运算）",
                        a.type_name(),
                        b.type_name()
                    ),
                )),
            }
        }
        BinOp::Mul | BinOp::Div | BinOp::Rem | BinOp::Pow => {
            let (Some(x), Some(y)) = (num(&a), num(&b)) else {
                return Err(EvalError::at(
                    span,
                    format!(
                        "运算符 `{op_sym}` 只能用于数字，不能用于 {} 和 {}",
                        a.type_name(),
                        b.type_name()
                    ),
                ));
            };
            let r = match op {
                BinOp::Mul => x * y,
                BinOp::Div => {
                    if y == 0.0 {
                        return Err(EvalError::at(span, "除数不能为 0"));
                    }
                    x / y
                }
                BinOp::Rem => {
                    if y == 0.0 {
                        return Err(EvalError::at(span, "取余运算的除数不能为 0"));
                    }
                    x % y
                }
                BinOp::Pow => x.powf(y),
                _ => unreachable!(),
            };
            finite_num(r, span, op_sym)
        }
        BinOp::Union | BinOp::Intersect | BinOp::Xor => match (&a, &b) {
            (Value::S3(x), Value::S3(y)) => Ok(Value::S3(Arc::new(match op {
                BinOp::Union => Sdf::Union(vec![x.clone(), y.clone()]),
                BinOp::Intersect => Sdf::Intersect(x.clone(), y.clone()),
                BinOp::Xor => Sdf::Xor(x.clone(), y.clone()),
                _ => unreachable!(),
            }))),
            (Value::S2(x), Value::S2(y)) => Ok(Value::S2(Arc::new(match op {
                BinOp::Union => Sdf2::Union(vec![x.clone(), y.clone()]),
                BinOp::Intersect => Sdf2::Intersect(x.clone(), y.clone()),
                BinOp::Xor => Sdf2::Xor(x.clone(), y.clone()),
                _ => unreachable!(),
            }))),
            _ => Err(EvalError::at(
                span,
                format!(
                    "运算符 `{op_sym}` 只能用于同类图形，不能用于 {} 和 {}",
                    a.type_name(),
                    b.type_name()
                ),
            )),
        },
    }
}

fn finite_num(v: f32, span: Span, what: &str) -> Result<Value, EvalError> {
    if v.is_finite() {
        Ok(Value::Num(v))
    } else {
        Err(EvalError::at(
            span,
            format!("运算 `{what}` 的结果不是有限数（可能除以 0 或超出范围）"),
        ))
    }
}

fn call_user_func(
    func: Rc<UserFunc>,
    args: &[Value],
    span: Span,
    depth: usize,
) -> Result<Value, EvalError> {
    if args.len() != func.params.len() {
        return Err(EvalError::at(
            span,
            format!(
                "函数 `{}` 需要 {} 个参数，实际给了 {} 个",
                func.name,
                func.params.len(),
                args.len()
            ),
        ));
    }
    let mut map = (*func.captured).clone();
    for (p, v) in func.params.iter().zip(args.iter()) {
        map.insert(p.clone(), v.clone());
    }
    eval_expr(&func.body, &Rc::new(map), depth)
}

fn call_method(
    name: &str,
    recv: Value,
    args: Vec<Value>,
    span: Span,
    name_span: Span,
) -> Result<Value, EvalError> {
    // 集合运算与 extrude / revolve 的接收者放在最前面，其余变换 / 修形把接收者放最后
    let mut final_args: Vec<Value>;
    match name {
        "union" | "diff" | "intersect" | "xor" | "smoothUnion" | "smoothDiff" | "smoothIntersect"
        | "extrude" | "revolve" => {
            final_args = Vec::with_capacity(args.len() + 1);
            final_args.push(recv);
            final_args.extend(args);
        }
        "move" | "rotX" | "rotY" | "rotZ" | "scale" | "mirrorX" | "mirrorY" | "mirrorZ"
        | "offset" | "shell" | "twist" | "noise" | "ring" | "array" => {
            final_args = args;
            final_args.push(recv);
        }
        _ => {
            let all = all_method_names();
            let hint = nearest(name, all.into_iter());
            let msg = match hint {
                Some(h) => format!("未知方法 `.{name}`，你是不是想用 `.{h}`？"),
                None => format!(
                    "未知方法 `.{name}`（可用方法：.move .rotX .rotY .rotZ .scale .mirrorX/Y/Z .union .diff .intersect .xor .smoothUnion .smoothDiff .smoothIntersect .offset .shell .twist .noise .ring .array .extrude .revolve）"
                ),
            };
            let _ = name_span;
            return Err(EvalError::at(span, msg));
        }
    }
    call_builtin(name, &final_args, span)
}

fn all_method_names() -> Vec<&'static str> {
    vec![
        "move",
        "rotX",
        "rotY",
        "rotZ",
        "scale",
        "mirrorX",
        "mirrorY",
        "mirrorZ",
        "union",
        "diff",
        "intersect",
        "xor",
        "smoothUnion",
        "smoothDiff",
        "smoothIntersect",
        "offset",
        "shell",
        "twist",
        "noise",
        "ring",
        "array",
        "extrude",
        "revolve",
    ]
}

// ── 参数辅助 ────────────────────────────────────────────────────────────

struct Args<'a> {
    vals: &'a [Value],
    span: Span,
    name: &'a str,
}

impl<'a> Args<'a> {
    fn err(&self, msg: impl Into<String>) -> EvalError {
        EvalError::at(self.span, msg)
    }

    fn count(&self, n: usize) -> Result<(), EvalError> {
        if self.vals.len() != n {
            return Err(self.err(format!(
                "`{}` 需要 {} 个参数，实际给了 {} 个",
                self.name,
                n,
                self.vals.len()
            )));
        }
        Ok(())
    }

    fn count_any(&self, allowed: &[usize]) -> Result<(), EvalError> {
        if !allowed.contains(&self.vals.len()) {
            let list = allowed
                .iter()
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(" 或 ");
            return Err(self.err(format!(
                "`{}` 需要 {list} 个参数，实际给了 {} 个",
                self.name,
                self.vals.len()
            )));
        }
        Ok(())
    }

    fn type_err(&self, i: usize, expected: &str, actual: &Value) -> EvalError {
        self.err(format!(
            "`{}` 的第 {} 个参数应为{expected}，实际是{}",
            self.name,
            i + 1,
            actual.type_name()
        ))
    }

    fn num(&self, i: usize) -> Result<f32, EvalError> {
        match &self.vals[i] {
            Value::Num(v) => Ok(*v),
            other => Err(self.type_err(i, "数字", other)),
        }
    }

    fn positive(&self, i: usize, label: &str) -> Result<f32, EvalError> {
        let v = self.num(i)?;
        if v > 0.0 && v.is_finite() {
            Ok(v)
        } else {
            Err(self.err(format!(
                "`{}` 的参数 {label} 必须大于 0（当前为 {v}）",
                self.name
            )))
        }
    }

    fn nonneg(&self, i: usize, label: &str) -> Result<f32, EvalError> {
        let v = self.num(i)?;
        if v >= 0.0 && v.is_finite() {
            Ok(v)
        } else {
            Err(self.err(format!(
                "`{}` 的参数 {label} 必须 ≥ 0（当前为 {v}）",
                self.name
            )))
        }
    }

    fn count_int(&self, i: usize, label: &str) -> Result<u32, EvalError> {
        let v = self.num(i)?;
        if !v.is_finite() || v < 1.0 || (v - v.round()).abs() > 1e-4 {
            return Err(self.err(format!(
                "`{}` 的参数 {label} 应为正整数（当前为 {v}）",
                self.name
            )));
        }
        let r = v.round();
        if r > 1_000_000.0 {
            return Err(self.err(format!(
                "`{}` 的参数 {label} 过大（当前为 {v}，上限 1000000）",
                self.name
            )));
        }
        Ok(r as u32)
    }

    fn shape2(&self, i: usize) -> Result<&Sdf2Ref, EvalError> {
        match &self.vals[i] {
            Value::S2(s) => Ok(s),
            other => Err(self.type_err(i, "二维轮廓", other)),
        }
    }

    fn list(&self, i: usize) -> Result<&Rc<Vec<Value>>, EvalError> {
        match &self.vals[i] {
            Value::List(l) => Ok(l),
            other => Err(self.type_err(i, "列表", other)),
        }
    }

    fn finite(&self, v: f32, label: &str) -> Result<f32, EvalError> {
        if v.is_finite() {
            Ok(v)
        } else {
            Err(self.err(format!("`{}` 的计算结果 {label} 不是有限数", self.name)))
        }
    }
}

// ── 内置函数分派 ────────────────────────────────────────────────────────

fn call_builtin(name: &str, vals: &[Value], span: Span) -> Result<Value, EvalError> {
    let a = Args { vals, span, name };
    match name {
        // ───── 数学 ─────
        "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sqrt" | "abs" | "floor" | "ceil"
        | "round" | "sign" | "exp" | "log" | "radians" | "degrees" => {
            a.count(1)?;
            let x = a.num(0)?;
            let y = match name {
                "sin" => x.sin(),
                "cos" => x.cos(),
                "tan" => x.tan(),
                "asin" => x.asin(),
                "acos" => x.acos(),
                "atan" => x.atan(),
                "sqrt" => x.sqrt(),
                "abs" => x.abs(),
                "floor" => x.floor(),
                "ceil" => x.ceil(),
                "round" => x.round(),
                "sign" => {
                    if x > 0.0 {
                        1.0
                    } else if x < 0.0 {
                        -1.0
                    } else {
                        0.0
                    }
                }
                "exp" => x.exp(),
                "log" => x.ln(),
                "radians" => x.to_radians(),
                "degrees" => x.to_degrees(),
                _ => unreachable!(),
            };
            if !y.is_finite() {
                return Err(a.err(format!(
                    "`{name}` 的参数超出定义域（结果为 NaN 或无穷大）"
                )));
            }
            Ok(Value::Num(y))
        }
        "atan2" | "min" | "max" | "pow" => {
            a.count(2)?;
            let x = a.num(0)?;
            let y = a.num(1)?;
            let r = match name {
                "atan2" => x.atan2(y),
                "min" => x.min(y),
                "max" => x.max(y),
                "pow" => x.powf(y),
                _ => unreachable!(),
            };
            if !r.is_finite() {
                return Err(a.err(format!("`{name}` 的参数超出定义域（结果不是有限数）")));
            }
            Ok(Value::Num(r))
        }
        "clamp" | "lerp" => {
            a.count(3)?;
            let x = a.num(0)?;
            let y = a.num(1)?;
            let z = a.num(2)?;
            let r = if name == "clamp" {
                x.clamp(y.min(z), y.max(z))
            } else {
                x + (y - x) * z
            };
            Ok(Value::Num(r))
        }

        // ───── 三维图元 ─────
        "sphere" => {
            a.count(1)?;
            let r = a.positive(0, "r")?;
            Ok(Value::S3(Arc::new(Sdf::Sphere(r))))
        }
        "box" => {
            a.count(3)?;
            let x = a.positive(0, "x")?;
            let y = a.positive(1, "y")?;
            let z = a.positive(2, "z")?;
            Ok(Value::S3(Arc::new(Sdf::Box(Vec3::new(x * 0.5, y * 0.5, z * 0.5)))))
        }
        "cube" => {
            a.count(1)?;
            let s = a.positive(0, "s")?;
            Ok(Value::S3(Arc::new(Sdf::Box(Vec3::splat(s * 0.5)))))
        }
        "roundBox" => {
            a.count(4)?;
            let x = a.positive(0, "x")?;
            let y = a.positive(1, "y")?;
            let z = a.positive(2, "z")?;
            let r = a.nonneg(3, "r")?;
            let half = Vec3::new(x * 0.5, y * 0.5, z * 0.5);
            let max_r = half.x.min(half.y).min(half.z);
            if r > max_r + 1e-6 {
                return Err(a.err(format!(
                    "`roundBox` 的圆角半径 r={r} 不能大于最短边的一半（{max_r}）"
                )));
            }
            Ok(Value::S3(Arc::new(Sdf::RoundBox(half, r.min(max_r)))))
        }
        "cylinder" => {
            a.count(2)?;
            let r = a.positive(0, "r")?;
            let h = a.positive(1, "h")?;
            Ok(Value::S3(Arc::new(Sdf::Cylinder { r, hh: h * 0.5 })))
        }
        "cone" => {
            a.count(3)?;
            let r1 = a.nonneg(0, "r1")?;
            let r2 = a.nonneg(1, "r2")?;
            let h = a.positive(2, "h")?;
            if r1 == 0.0 && r2 == 0.0 {
                return Err(a.err("`cone` 的底面半径 r1 与顶面半径 r2 不能同时为 0"));
            }
            Ok(Value::S3(Arc::new(Sdf::Cone {
                r1,
                r2,
                hh: h * 0.5,
            })))
        }
        "torus" => {
            a.count(2)?;
            let big = a.positive(0, "R")?;
            let small = a.positive(1, "r")?;
            if small >= big {
                return Err(a.err(format!(
                    "`torus` 的管半径 r={small} 必须小于主半径 R={big}（否则圆环会自相交）"
                )));
            }
            Ok(Value::S3(Arc::new(Sdf::Torus { big, small })))
        }
        "capsule" => {
            a.count(2)?;
            let r = a.positive(0, "r")?;
            let h = a.nonneg(1, "h")?;
            Ok(Value::S3(Arc::new(Sdf::Capsule { r, hh: h * 0.5 })))
        }
        "ellipsoid" => {
            a.count(3)?;
            let rx = a.positive(0, "rx")?;
            let ry = a.positive(1, "ry")?;
            let rz = a.positive(2, "rz")?;
            Ok(Value::S3(Arc::new(Sdf::Ellipsoid(Vec3::new(rx, ry, rz)))))
        }

        // ───── 二维图元 ─────
        "circle" => {
            a.count(1)?;
            let r = a.positive(0, "r")?;
            Ok(Value::S2(Arc::new(Sdf2::Circle(r))))
        }
        "rect" => {
            a.count(2)?;
            let w = a.positive(0, "w")?;
            let h = a.positive(1, "h")?;
            Ok(Value::S2(Arc::new(Sdf2::Rect(Vec2::new(w * 0.5, h * 0.5)))))
        }
        "square" => {
            a.count(1)?;
            let s = a.positive(0, "s")?;
            Ok(Value::S2(Arc::new(Sdf2::Rect(Vec2::splat(s * 0.5)))))
        }
        "roundRect" => {
            a.count(3)?;
            let w = a.positive(0, "w")?;
            let h = a.positive(1, "h")?;
            let r = a.nonneg(2, "r")?;
            let half = Vec2::new(w * 0.5, h * 0.5);
            let max_r = half.x.min(half.y);
            if r > max_r + 1e-6 {
                return Err(a.err(format!(
                    "`roundRect` 的圆角半径 r={r} 不能大于最短边的一半（{max_r}）"
                )));
            }
            Ok(Value::S2(Arc::new(Sdf2::RoundRect(half, r.min(max_r)))))
        }
        "poly" => {
            a.count(1)?;
            let list = a.list(0)?;
            if list.len() < 3 {
                return Err(a.err("`poly` 至少需要 3 个顶点，例如 poly([[-1,-1], [1,-1], [0,1]])"));
            }
            let mut pts = Vec::with_capacity(list.len());
            for (i, item) in list.iter().enumerate() {
                match item {
                    Value::List(pair) if pair.len() == 2 => {
                        let x = match &pair[0] {
                            Value::Num(v) => *v,
                            other => {
                                return Err(a.err(format!(
                                    "`poly` 第 {} 个顶点的 x 坐标应为数字，实际是{}",
                                    i + 1,
                                    other.type_name()
                                )));
                            }
                        };
                        let y = match &pair[1] {
                            Value::Num(v) => *v,
                            other => {
                                return Err(a.err(format!(
                                    "`poly` 第 {} 个顶点的 y 坐标应为数字，实际是{}",
                                    i + 1,
                                    other.type_name()
                                )));
                            }
                        };
                        pts.push(Vec2::new(x, y));
                    }
                    _ => {
                        return Err(a.err(format!(
                            "`poly` 的第 {} 个顶点应为 [x, y] 形式的坐标",
                            i + 1
                        )));
                    }
                }
            }
            // 用鞋带公式检查面积，避免退化多边形
            let mut area2 = 0.0f64;
            for i in 0..pts.len() {
                let p = pts[i];
                let q = pts[(i + 1) % pts.len()];
                area2 += p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64;
            }
            if area2.abs() < 1e-9 {
                return Err(a.err("多边形 `poly` 的面积为 0（顶点共线或重复）"));
            }
            Ok(Value::S2(Arc::new(Sdf2::Polygon(pts))))
        }
        "extrude" => {
            a.count(2)?;
            let profile = a.shape2(0)?;
            let h = a.positive(1, "h")?;
            Ok(Value::S3(Arc::new(Sdf::Extrude {
                profile: profile.clone(),
                hh: h * 0.5,
            })))
        }
        "revolve" => {
            a.count(1)?;
            let profile = a.shape2(0)?;
            let bb = profile.bbox();
            if !bb.is_valid() || bb.max.x <= 1e-6 {
                return Err(a.err(
                    "`revolve` 的二维轮廓必须位于 x > 0 的一侧（二维轮廓的 x 表示旋转半径）",
                ));
            }
            Ok(Value::S3(Arc::new(Sdf::Revolve {
                profile: profile.clone(),
            })))
        }

        // ───── 集合运算 ─────
        "union" | "intersect" | "xor" | "diff" => {
            if vals.is_empty() {
                return Err(a.err(format!("`{name}` 至少需要 1 个图形参数")));
            }
            if matches!(name, "diff" | "intersect" | "xor") && vals.len() < 2 {
                return Err(a.err(format!("`{name}` 至少需要 2 个图形参数")));
            }
            if matches!(name, "xor") && vals.len() != 2 {
                return Err(a.err("`xor` 需要恰好 2 个参数"));
            }
            let all3 = vals.iter().all(|v| matches!(v, Value::S3(_)));
            let all2 = vals.iter().all(|v| matches!(v, Value::S2(_)));
            if all3 {
                let children: Vec<SdfRef> = vals
                    .iter()
                    .map(|v| match v {
                        Value::S3(s) => s.clone(),
                        _ => unreachable!(),
                    })
                    .collect();
                let node = match name {
                    "union" => Sdf::Union(children),
                    "xor" => Sdf::Xor(children[0].clone(), children[1].clone()),
                    "intersect" => fold_sdf(children, |x, y| Sdf::Intersect(x, y)),
                    "diff" => fold_sdf(children, |x, y| Sdf::Diff(x, y)),
                    _ => unreachable!(),
                };
                Ok(Value::S3(Arc::new(node)))
            } else if all2 {
                let children: Vec<Sdf2Ref> = vals
                    .iter()
                    .map(|v| match v {
                        Value::S2(s) => s.clone(),
                        _ => unreachable!(),
                    })
                    .collect();
                let node = match name {
                    "union" => Sdf2::Union(children),
                    "xor" => Sdf2::Xor(children[0].clone(), children[1].clone()),
                    "intersect" => fold_sdf2(children, |x, y| Sdf2::Intersect(x, y)),
                    "diff" => fold_sdf2(children, |x, y| Sdf2::Diff(x, y)),
                    _ => unreachable!(),
                };
                Ok(Value::S2(Arc::new(node)))
            } else {
                Err(a.err(format!(
                    "`{name}` 的参数必须是同一类图形（全部三维模型或全部二维轮廓），当前是：{}",
                    vals.iter().map(|v| v.type_name()).collect::<Vec<_>>().join("、")
                )))
            }
        }
        "smoothUnion" | "smoothDiff" | "smoothIntersect" => {
            a.count(3)?;
            let k = a.num(2)?;
            if k <= 0.0 || !k.is_finite() {
                return Err(a.err(format!("`{name}` 的平滑半径 k 必须大于 0（当前为 {k}）")));
            }
            match (&vals[0], &vals[1]) {
                (Value::S3(x), Value::S3(y)) => {
                    let node = match name {
                        "smoothUnion" => Sdf::SmoothUnion(x.clone(), y.clone(), k),
                        "smoothDiff" => Sdf::SmoothDiff(x.clone(), y.clone(), k),
                        "smoothIntersect" => Sdf::SmoothIntersect(x.clone(), y.clone(), k),
                        _ => unreachable!(),
                    };
                    Ok(Value::S3(Arc::new(node)))
                }
                (Value::S2(x), Value::S2(y)) => {
                    let node = match name {
                        "smoothUnion" => Sdf2::SmoothUnion(x.clone(), y.clone(), k),
                        "smoothDiff" => Sdf2::SmoothDiff(x.clone(), y.clone(), k),
                        "smoothIntersect" => Sdf2::SmoothIntersect(x.clone(), y.clone(), k),
                        _ => unreachable!(),
                    };
                    Ok(Value::S2(Arc::new(node)))
                }
                _ => Err(a.err(format!(
                    "`{name}` 的第 1、2 个参数必须是同一类图形，当前是 {} 和 {}",
                    vals[0].type_name(),
                    vals[1].type_name()
                ))),
            }
        }

        // ───── 变换 ─────
        "move" => {
            a.count_any(&[3, 4])?;
            match vals.last().unwrap() {
                Value::S3(child) => {
                    a.count(4)?;
                    let x = a.num(0)?;
                    let y = a.num(1)?;
                    let z = a.num(2)?;
                    Ok(Value::S3(Arc::new(Sdf::Move(
                        child.clone(),
                        Vec3::new(x, y, z),
                    ))))
                }
                Value::S2(child) => {
                    a.count(3)?;
                    let x = a.num(0)?;
                    let y = a.num(1)?;
                    Ok(Value::S2(Arc::new(Sdf2::Move(child.clone(), Vec2::new(x, y)))))
                }
                other => Err(a.err(format!(
                    "`move` 的最后一个参数应为三维模型或二维轮廓，实际是{}",
                    other.type_name()
                ))),
            }
        }
        "rotX" | "rotY" => {
            a.count(2)?;
            let deg = a.num(0)?;
            let axis = if name == "rotX" { Axis::X } else { Axis::Y };
            match &vals[1] {
                Value::S3(child) => Ok(Value::S3(Arc::new(Sdf::Rotate(child.clone(), axis, deg)))),
                Value::S2(_) => Err(a.err(format!(
                    "`{name}` 只能用于三维模型；二维轮廓请使用 `rotZ`"
                ))),
                other => Err(a.type_err(1, "三维模型", other)),
            }
        }
        "rotZ" => {
            a.count(2)?;
            let deg = a.num(0)?;
            match &vals[1] {
                Value::S3(child) => Ok(Value::S3(Arc::new(Sdf::Rotate(
                    child.clone(),
                    Axis::Z,
                    deg,
                )))),
                Value::S2(child) => Ok(Value::S2(Arc::new(Sdf2::Rotate(child.clone(), deg)))),
                other => Err(a.type_err(1, "三维模型或二维轮廓", other)),
            }
        }
        "scale" => {
            a.count_any(&[2, 3, 4])?;
            match vals.last().unwrap() {
                Value::S3(child) => {
                    let s = if vals.len() == 2 {
                        let v = a.num(0)?;
                        Vec3::splat(v)
                    } else if vals.len() == 4 {
                        Vec3::new(a.num(0)?, a.num(1)?, a.num(2)?)
                    } else {
                        return Err(a.err(
                            "`scale` 的三维用法：scale(倍数, 模型) 或 scale(sx, sy, sz, 模型)",
                        ));
                    };
                    if s.x.abs() < 1e-6 || s.y.abs() < 1e-6 || s.z.abs() < 1e-6 {
                        return Err(a.err("`scale` 的缩放系数不能为 0"));
                    }
                    Ok(Value::S3(Arc::new(Sdf::Scale(child.clone(), s))))
                }
                Value::S2(child) => {
                    let s = if vals.len() == 2 {
                        let v = a.num(0)?;
                        Vec2::splat(v)
                    } else if vals.len() == 3 {
                        Vec2::new(a.num(0)?, a.num(1)?)
                    } else {
                        return Err(a.err(
                            "`scale` 的二维用法：scale(倍数, 轮廓) 或 scale(sx, sy, 轮廓)",
                        ));
                    };
                    if s.x.abs() < 1e-6 || s.y.abs() < 1e-6 {
                        return Err(a.err("`scale` 的缩放系数不能为 0"));
                    }
                    Ok(Value::S2(Arc::new(Sdf2::Scale(child.clone(), s))))
                }
                other => Err(a.err(format!(
                    "`scale` 的最后一个参数应为三维模型或二维轮廓，实际是{}",
                    other.type_name()
                ))),
            }
        }
        "mirrorX" | "mirrorY" | "mirrorZ" => {
            a.count(1)?;
            let axis = match name {
                "mirrorX" => Axis::X,
                "mirrorY" => Axis::Y,
                _ => Axis::Z,
            };
            match &vals[0] {
                Value::S3(child) => Ok(Value::S3(Arc::new(Sdf::Mirror(child.clone(), axis)))),
                Value::S2(child) => {
                    if matches!(axis, Axis::Z) {
                        Err(a.err("`mirrorZ` 不能用于二维轮廓（二维轮廓只有 X、Y 方向）"))
                    } else {
                        Ok(Value::S2(Arc::new(Sdf2::Mirror(child.clone(), axis))))
                    }
                }
                other => Err(a.type_err(0, "三维模型或二维轮廓", other)),
            }
        }

        // ───── 重复与阵列 ─────
        "array" => {
            a.count_any(&[4, 5])?;
            match vals.last().unwrap() {
                Value::S3(child) => {
                    a.count(5)?;
                    let n = a.count_int(0, "n")?;
                    let dx = a.num(1)?;
                    let dy = a.num(2)?;
                    let dz = a.num(3)?;
                    Ok(Value::S3(Arc::new(Sdf::Array {
                        child: child.clone(),
                        n,
                        step: Vec3::new(dx, dy, dz),
                    })))
                }
                Value::S2(child) => {
                    a.count(4)?;
                    let n = a.count_int(0, "n")?;
                    let dx = a.num(1)?;
                    let dy = a.num(2)?;
                    Ok(Value::S2(Arc::new(Sdf2::Array {
                        child: child.clone(),
                        n,
                        step: Vec2::new(dx, dy),
                    })))
                }
                other => Err(a.err(format!(
                    "`array` 的最后一个参数应为图形，实际是{}",
                    other.type_name()
                ))),
            }
        }
        "grid" => {
            a.count(7)?;
            let nx = a.count_int(0, "nx")?;
            let ny = a.count_int(1, "ny")?;
            let nz = a.count_int(2, "nz")?;
            let dx = a.num(3)?;
            let dy = a.num(4)?;
            let dz = a.num(5)?;
            match &vals[6] {
                Value::S3(child) => Ok(Value::S3(Arc::new(Sdf::Grid {
                    child: child.clone(),
                    n: [nx, ny, nz],
                    step: Vec3::new(dx, dy, dz),
                }))),
                Value::S2(_) => Err(a.err("`grid` 只能用于三维模型；二维轮廓可以使用 `ring` 或 `array`")),
                other => Err(a.type_err(6, "三维模型", other)),
            }
        }
        "ring" => {
            a.count(2)?;
            let n = a.count_int(0, "n")?;
            match &vals[1] {
                Value::S3(child) => Ok(Value::S3(Arc::new(Sdf::Ring {
                    child: child.clone(),
                    n,
                }))),
                Value::S2(child) => Ok(Value::S2(Arc::new(Sdf2::Ring(child.clone(), n)))),
                other => Err(a.type_err(1, "三维模型或二维轮廓", other)),
            }
        }

        // ───── 修形 ─────
        "offset" => {
            a.count(2)?;
            let d = a.finite(a.num(0)?, "d")?;
            match &vals[1] {
                Value::S3(child) => Ok(Value::S3(Arc::new(Sdf::Offset(child.clone(), d)))),
                Value::S2(child) => Ok(Value::S2(Arc::new(Sdf2::Offset(child.clone(), d)))),
                other => Err(a.type_err(1, "三维模型或二维轮廓", other)),
            }
        }
        "shell" => {
            a.count(2)?;
            let t = a.positive(0, "t（壁厚）")?;
            match &vals[1] {
                Value::S3(child) => Ok(Value::S3(Arc::new(Sdf::Shell(child.clone(), t)))),
                Value::S2(_) => Err(a.err("`shell` 只能用于三维模型")),
                other => Err(a.type_err(1, "三维模型", other)),
            }
        }
        "twist" => {
            a.count(2)?;
            let k = a.finite(a.num(0)?, "k")?;
            match &vals[1] {
                Value::S3(child) => Ok(Value::S3(Arc::new(Sdf::Twist(child.clone(), k)))),
                Value::S2(_) => Err(a.err("`twist` 只能用于三维模型")),
                other => Err(a.type_err(1, "三维模型", other)),
            }
        }
        "noise" => {
            a.count(3)?;
            let amp = a.nonneg(0, "amp")?;
            let freq = a.positive(1, "freq")?;
            match &vals[2] {
                Value::S3(child) => Ok(Value::S3(Arc::new(Sdf::Noise {
                    child: child.clone(),
                    amp,
                    freq,
                }))),
                Value::S2(_) => Err(a.err("`noise` 只能用于三维模型")),
                other => Err(a.type_err(2, "三维模型", other)),
            }
        }

        _ => Err(EvalError::at(span, format!("内部错误：未实现的内置函数 `{name}`"))),
    }
}

fn fold_sdf(children: Vec<SdfRef>, f: impl Fn(SdfRef, SdfRef) -> Sdf) -> Sdf {
    let mut it = children.into_iter();
    let first = it.next().expect("至少一个");
    let mut acc = first;
    for c in it {
        acc = Arc::new(f(acc, c));
    }
    acc.as_ref().clone()
}

fn fold_sdf2(children: Vec<Sdf2Ref>, f: impl Fn(Sdf2Ref, Sdf2Ref) -> Sdf2) -> Sdf2 {
    let mut it = children.into_iter();
    let first = it.next().expect("至少一个");
    let mut acc = first;
    for c in it {
        acc = Arc::new(f(acc, c));
    }
    acc.as_ref().clone()
}

// ── 内置函数清单 ────────────────────────────────────────────────────────

pub fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "atan2"
            | "sqrt"
            | "abs"
            | "floor"
            | "ceil"
            | "round"
            | "sign"
            | "exp"
            | "log"
            | "min"
            | "max"
            | "pow"
            | "clamp"
            | "lerp"
            | "radians"
            | "degrees"
            | "sphere"
            | "box"
            | "cube"
            | "roundBox"
            | "cylinder"
            | "cone"
            | "torus"
            | "capsule"
            | "ellipsoid"
            | "circle"
            | "rect"
            | "square"
            | "roundRect"
            | "poly"
            | "extrude"
            | "revolve"
            | "union"
            | "diff"
            | "intersect"
            | "xor"
            | "smoothUnion"
            | "smoothDiff"
            | "smoothIntersect"
            | "move"
            | "rotX"
            | "rotY"
            | "rotZ"
            | "scale"
            | "mirrorX"
            | "mirrorY"
            | "mirrorZ"
            | "array"
            | "grid"
            | "ring"
            | "offset"
            | "shell"
            | "twist"
            | "noise"
    )
}

pub struct BuiltinDoc {
    /// 函数名；运算符 / 常量的说明行留空。
    pub name: &'static str,
    pub category: &'static str,
    pub signature: &'static str,
    pub summary: &'static str,
    pub example: &'static str,
}

/// 内置函数速查表：GUI 语言速查、CLI `list` 与 README 共用同一份数据。
pub const BUILTIN_DOCS: &[BuiltinDoc] = &[
    // 运算符
    BuiltinDoc { name: "", category: "运算符", signature: "a | b    a + b", summary: "并集（保留两者）", example: "sphere(1) | box(2, 2, 2)" },
    BuiltinDoc { name: "", category: "运算符", signature: "a - b", summary: "差集（从 a 中挖去 b）", example: "box(3, 3, 3) - sphere(2)" },
    BuiltinDoc { name: "", category: "运算符", signature: "a & b", summary: "交集（只保留公共部分）", example: "sphere(1.5) & box(2, 2, 2)" },
    BuiltinDoc { name: "", category: "运算符", signature: "a ^ b", summary: "对称差（只保留不重叠的部分）", example: "sphere(1.5) ^ box(2, 2, 2)" },
    BuiltinDoc { name: "", category: "运算符", signature: "+ - * / % **", summary: "数字算术；一元 - 取负。优先级：| → ^ → & → + - → * / % → **", example: "let r = 2 * (1 + 0.5);" },
    BuiltinDoc { name: "", category: "运算符", signature: "常量 pi, tau", summary: "圆周率 π 与 2π（弧度制）", example: "let a = pi / 2;" },
    BuiltinDoc { name: "", category: "运算符", signature: "语法", summary: "let 名字 = 表达式; 定义值；def 名字(参数...) = 表达式; 定义函数；最后一条语句的值就是模型；支持 // 与 /* */ 注释", example: "def ring2(r) = ring(2, circle(r));" },

    // 数学
    BuiltinDoc { name: "sin", category: "数学", signature: "sin(x)", summary: "正弦（x 为弧度）", example: "sin(pi / 6)" },
    BuiltinDoc { name: "cos", category: "数学", signature: "cos(x)", summary: "余弦（x 为弧度）", example: "cos(0)" },
    BuiltinDoc { name: "tan", category: "数学", signature: "tan(x)", summary: "正切（x 为弧度）", example: "tan(pi / 4)" },
    BuiltinDoc { name: "asin", category: "数学", signature: "asin(x)", summary: "反正弦，返回弧度", example: "asin(0.5)" },
    BuiltinDoc { name: "acos", category: "数学", signature: "acos(x)", summary: "反余弦，返回弧度", example: "acos(0.5)" },
    BuiltinDoc { name: "atan", category: "数学", signature: "atan(x)", summary: "反正切，返回弧度", example: "atan(1)" },
    BuiltinDoc { name: "atan2", category: "数学", signature: "atan2(y, x)", summary: "两参数反正切（返回弧度，范围 -π..π）", example: "atan2(1, 1)" },
    BuiltinDoc { name: "sqrt", category: "数学", signature: "sqrt(x)", summary: "平方根（x ≥ 0）", example: "sqrt(2)" },
    BuiltinDoc { name: "abs", category: "数学", signature: "abs(x)", summary: "绝对值", example: "abs(-3)" },
    BuiltinDoc { name: "floor", category: "数学", signature: "floor(x)", summary: "向下取整", example: "floor(2.7)" },
    BuiltinDoc { name: "ceil", category: "数学", signature: "ceil(x)", summary: "向上取整", example: "ceil(2.1)" },
    BuiltinDoc { name: "round", category: "数学", signature: "round(x)", summary: "四舍五入取整", example: "round(2.5)" },
    BuiltinDoc { name: "sign", category: "数学", signature: "sign(x)", summary: "符号函数：正数 1、负数 -1、0 为 0", example: "sign(-2)" },
    BuiltinDoc { name: "exp", category: "数学", signature: "exp(x)", summary: "自然指数 e^x", example: "exp(1)" },
    BuiltinDoc { name: "log", category: "数学", signature: "log(x)", summary: "自然对数（x > 0）", example: "log(2.718)" },
    BuiltinDoc { name: "min", category: "数学", signature: "min(a, b)", summary: "较小值", example: "min(2, 5)" },
    BuiltinDoc { name: "max", category: "数学", signature: "max(a, b)", summary: "较大值", example: "max(2, 5)" },
    BuiltinDoc { name: "pow", category: "数学", signature: "pow(a, b)", summary: "幂运算 a^b（也可写作 a ** b）", example: "pow(2, 10)" },
    BuiltinDoc { name: "clamp", category: "数学", signature: "clamp(x, a, b)", summary: "把 x 限制在 [a, b] 区间内", example: "clamp(5, 0, 3)" },
    BuiltinDoc { name: "lerp", category: "数学", signature: "lerp(a, b, t)", summary: "线性插值：a + (b - a) * t", example: "lerp(0, 10, 0.25)" },
    BuiltinDoc { name: "radians", category: "数学", signature: "radians(deg)", summary: "角度转弧度", example: "radians(90)" },
    BuiltinDoc { name: "degrees", category: "数学", signature: "degrees(rad)", summary: "弧度转角度", example: "degrees(pi)" },

    // 三维图元
    BuiltinDoc { name: "sphere", category: "三维图元", signature: "sphere(r)", summary: "球体，半径 r，球心在原点", example: "sphere(1.5)" },
    BuiltinDoc { name: "box", category: "三维图元", signature: "box(x, y, z)", summary: "长方体，边长 x / y / z，中心在原点", example: "box(3, 2, 1)" },
    BuiltinDoc { name: "cube", category: "三维图元", signature: "cube(s)", summary: "立方体，边长 s，中心在原点", example: "cube(2)" },
    BuiltinDoc { name: "roundBox", category: "三维图元", signature: "roundBox(x, y, z, r)", summary: "圆角长方体，圆角半径 r（r ≤ 最短边的一半）", example: "roundBox(3, 3, 1, 0.25)" },
    BuiltinDoc { name: "cylinder", category: "三维图元", signature: "cylinder(r, h)", summary: "圆柱，沿 Z 轴，半径 r、高 h，中心在原点", example: "cylinder(1, 2.5)" },
    BuiltinDoc { name: "cone", category: "三维图元", signature: "cone(r1, r2, h)", summary: "圆台，沿 Z 轴：底面(-h/2)半径 r1，顶面(+h/2)半径 r2；r2 = 0 即圆锥", example: "cone(1, 0, 2)" },
    BuiltinDoc { name: "torus", category: "三维图元", signature: "torus(R, r)", summary: "圆环，主半径 R、管半径 r（r < R），绕 Z 轴", example: "torus(1.2, 0.3)" },
    BuiltinDoc { name: "capsule", category: "三维图元", signature: "capsule(r, h)", summary: "胶囊，沿 Z 轴：半径 r，中间圆柱段高 h，两端半球（总高 h + 2r）", example: "capsule(0.4, 1.6)" },
    BuiltinDoc { name: "ellipsoid", category: "三维图元", signature: "ellipsoid(rx, ry, rz)", summary: "椭球，三个半轴半径（距离为近似值，适合做有机造型）", example: "ellipsoid(1.5, 1, 0.8)" },

    // 二维轮廓
    BuiltinDoc { name: "circle", category: "二维轮廓", signature: "circle(r)", summary: "圆（二维图形，需配合 extrude / revolve 变三维）", example: "extrude(circle(1.5), 0.6)" },
    BuiltinDoc { name: "rect", category: "二维轮廓", signature: "rect(w, h)", summary: "矩形，宽 w、高 h，中心在原点", example: "extrude(rect(3, 2), 1)" },
    BuiltinDoc { name: "square", category: "二维轮廓", signature: "square(s)", summary: "正方形，边长 s", example: "extrude(square(2), 1)" },
    BuiltinDoc { name: "roundRect", category: "二维轮廓", signature: "roundRect(w, h, r)", summary: "圆角矩形，宽 w、高 h、圆角 r", example: "extrude(roundRect(3, 2, 0.4), 1)" },
    BuiltinDoc { name: "poly", category: "二维轮廓", signature: "poly([[x, y], ...])", summary: "任意多边形（至少 3 个顶点，按顺序连接，面积不能为 0）", example: "extrude(poly([[0,0],[2,0],[0,1.5]]), 0.5)" },
    BuiltinDoc { name: "extrude", category: "二维轮廓", signature: "extrude(profile, h)", summary: "把二维轮廓沿 Z 轴拉伸为高 h 的柱体（z 范围 -h/2 .. +h/2）", example: "extrude(roundRect(2, 2, 0.3), 1.2)" },
    BuiltinDoc { name: "revolve", category: "二维轮廓", signature: "revolve(profile)", summary: "把二维轮廓绕 Z 轴旋转一周：轮廓 x 表示旋转半径、y 表示高度（成为 Z）", example: "revolve(circle(1))  // 得到球" },

    // 集合运算
    BuiltinDoc { name: "union", category: "集合运算", signature: "union(a, b, ...)", summary: "并集：合并多个同类图形（等价于 a | b 或 a + b）", example: "union(sphere(1), box(1.5, 1.5, 1.5))" },
    BuiltinDoc { name: "diff", category: "集合运算", signature: "diff(a, b, ...)", summary: "差集：从 a 中依次挖去 b、c…（等价于 a - b）", example: "diff(cube(2), sphere(1.4))" },
    BuiltinDoc { name: "intersect", category: "集合运算", signature: "intersect(a, b)", summary: "交集：只保留公共部分（等价于 a & b）", example: "intersect(sphere(1.3), cube(2))" },
    BuiltinDoc { name: "xor", category: "集合运算", signature: "xor(a, b)", summary: "对称差：属于其一但不属于两者的部分（等价于 a ^ b）", example: "xor(cube(2), sphere(1.4))" },
    BuiltinDoc { name: "smoothUnion", category: "集合运算", signature: "smoothUnion(a, b, k)", summary: "平滑并集：用半径 k 的圆角把两者熔接在一起", example: "smoothUnion(sphere(1), sphere(1).move(1.4, 0, 0), 0.5)" },
    BuiltinDoc { name: "smoothDiff", category: "集合运算", signature: "smoothDiff(a, b, k)", summary: "平滑差集：挖去的边缘带半径 k 的过渡圆角", example: "smoothDiff(cube(2), sphere(1.4), 0.3)" },
    BuiltinDoc { name: "smoothIntersect", category: "集合运算", signature: "smoothIntersect(a, b, k)", summary: "平滑交集：相交棱边带半径 k 的过渡圆角", example: "smoothIntersect(sphere(1.3), cube(2), 0.3)" },

    // 变换
    BuiltinDoc { name: "move", category: "变换", signature: "move(x, y, z, shape)", summary: "平移；二维轮廓用 move(x, y, profile)。链式写法：shape.move(x, y, z)", example: "sphere(1).move(2, 0, 1)" },
    BuiltinDoc { name: "rotX", category: "变换", signature: "rotX(deg, shape)", summary: "绕 X 轴旋转 deg 度（右手定则，角度制），仅三维", example: "box(2, 0.5, 1).rotX(45)" },
    BuiltinDoc { name: "rotY", category: "变换", signature: "rotY(deg, shape)", summary: "绕 Y 轴旋转 deg 度，仅三维", example: "cylinder(0.3, 2).rotY(90)" },
    BuiltinDoc { name: "rotZ", category: "变换", signature: "rotZ(deg, shape)", summary: "绕 Z 轴旋转 deg 度（三维、二维轮廓均可）", example: "rect(2, 0.4).rotZ(30).extrude(1)" },
    BuiltinDoc { name: "scale", category: "变换", signature: "scale(s, shape) / scale(sx, sy, sz, shape)", summary: "缩放：一个数是等比缩放，三个数是非等比；二维轮廓为 scale(s, profile) 或 scale(sx, sy, profile)", example: "sphere(1).scale(1, 2, 1)" },
    BuiltinDoc { name: "mirrorX", category: "变换", signature: "mirrorX(shape)", summary: "关于 X = 0 平面镜像合并，得到左右对称的实体（二维轮廓同样可用）", example: "sphere(0.4).move(1, 0, 0).mirrorX()" },
    BuiltinDoc { name: "mirrorY", category: "变换", signature: "mirrorY(shape)", summary: "关于 Y = 0 平面镜像合并（二维轮廓同样可用）", example: "box(1, 2, 1).move(0, 1, 0).mirrorY()" },
    BuiltinDoc { name: "mirrorZ", category: "变换", signature: "mirrorZ(shape)", summary: "关于 Z = 0 平面镜像合并，仅三维", example: "cone(0.6, 0, 1).move(0, 0, 0.5).mirrorZ()" },

    // 重复与阵列
    BuiltinDoc { name: "array", category: "重复与阵列", signature: "array(n, dx, dy, dz, shape)", summary: "沿向量 (dx, dy, dz) 等距排布 n 个（以原点为中心）。二维：array(n, dx, dy, profile)", example: "array(4, 1.2, 0, 0, cylinder(0.2, 1))" },
    BuiltinDoc { name: "grid", category: "重复与阵列", signature: "grid(nx, ny, nz, dx, dy, dz, shape)", summary: "三维网格阵列：nx × ny × nz 个，沿各轴间距 dx / dy / dz（居中），仅三维", example: "grid(3, 2, 1, 1, 1, 0, sphere(0.25))" },
    BuiltinDoc { name: "ring", category: "重复与阵列", signature: "ring(n, shape)", summary: "绕 Z 轴环形均布 n 个：把种子图形放到某个半径上即可排成一圈（二维轮廓同样可用）", example: "ring(8, sphere(0.3).move(1.5, 0, 0))" },

    // 修形
    BuiltinDoc { name: "offset", category: "修形", signature: "offset(d, shape)", summary: "等距膨胀：d > 0 向外长胖（加圆角），d < 0 向内收缩（二维轮廓同样可用）", example: "offset(0.2, cube(2))" },
    BuiltinDoc { name: "shell", category: "修形", signature: "shell(t, shape)", summary: "掏空为壁厚 t 的薄壳（仅三维，t > 0），适合做杯子、花瓶、外壳", example: "shell(0.15, sphere(1.2))" },
    BuiltinDoc { name: "twist", category: "修形", signature: "twist(deg_per_unit, shape)", summary: "绕 Z 轴扭转：每上升 1 个单位旋转 deg_per_unit 度（仅三维），适合麻花柱、涡轮", example: "twist(25, box(1.6, 0.4, 4))" },
    BuiltinDoc { name: "noise", category: "修形", signature: "noise(amp, freq, shape)", summary: "噪声扰动表面：amp 为起伏振幅、freq 为频率（仅三维），让几何带有岩石 / 珊瑚般的有机起伏", example: "noise(0.08, 2.5, sphere(1.5))" },
];

// ── 拼写建议 ────────────────────────────────────────────────────────────

fn nearest<'a>(name: &str, candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut best: Option<(usize, &'a str)> = None;
    for c in candidates {
        if c == name {
            continue;
        }
        let d = levenshtein(name, c);
        let limit = if name.len().max(c.len()) <= 4 { 1 } else { 2 };
        if d <= limit && best.map_or(true, |(bd, _)| d < bd) {
            best = Some((d, c));
        }
    }
    best.map(|(_, c)| c)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_program;

    fn build(src: &str) -> Result<CompiledSdf, EvalError> {
        let program = parse_program(src).map_err(|e| EvalError {
            message: e.message,
            span: Some(e.span),
        })?;
        evaluate_program(&program)
    }

    #[test]
    fn basic_expression() {
        let c = build("let r = 1.5; sphere(r)").unwrap();
        assert!(c.eval(Vec3::new(1.6, 0.0, 0.0)) > 0.0);
        assert!(c.eval(Vec3::new(1.4, 0.0, 0.0)) < 0.0);
    }

    #[test]
    fn infix_set_ops() {
        let c = build("box(2, 2, 2) - sphere(1.2)").unwrap();
        assert!(c.eval(Vec3::new(0.95, 0.0, 0.0)) > 0.0); // 被球挖掉
        assert!(c.eval(Vec3::new(0.95, 0.95, 0.0)) < 0.0); // 仍在立方体内
        let c = build("box(2, 2, 2) | sphere(1.5)").unwrap();
        assert!(c.eval(Vec3::new(1.4, 0.0, 0.0)) < 0.0);
        let c = build("box(2, 2, 2) & sphere(1.2)").unwrap();
        assert!(c.eval(Vec3::new(1.05, 0.0, 0.0)) > 0.0);
        assert!(c.eval(Vec3::new(0.5, 0.5, 0.5)) < 0.0);
    }

    #[test]
    fn methods_and_chains() {
        let c = build("box(2, 0.4, 0.4).rotZ(90).move(0, 2, 0)").unwrap();
        assert!(c.eval(Vec3::new(0.0, 2.5, 0.0)) < 0.0);
        let c = build("circle(1).extrude(2)").unwrap();
        assert!(c.eval(Vec3::new(0.5, 0.0, 0.8)) < 0.0);
    }

    #[test]
    fn user_functions() {
        let src = r#"
            def double(x) = x * 2;
            def arm(r) = capsule(r, 1.2);
            let a = double(0.25);
            smoothUnion(arm(a), arm(a).rotY(90), 0.2)
        "#;
        let c = build(src).unwrap();
        assert!(c.bbox.is_valid());
    }

    #[test]
    fn user_function_arity_error() {
        let err = build("def f(x) = x; f(1, 2)").unwrap_err();
        assert!(err.message.contains("需要 1 个参数"));
    }

    #[test]
    fn type_errors_are_clear() {
        let err = build("sphere(1) + 2").unwrap_err();
        assert!(err.message.contains("不能用于"));
        let err = build("circle(1)").unwrap_err();
        assert!(err.message.contains("二维轮廓"));
        let err = build("box(2, 2, 2) - 1").unwrap_err();
        assert!(err.message.contains("`-`"));
    }

    #[test]
    fn unknown_function_suggestion() {
        let err = build("spher(1)").unwrap_err();
        assert!(err.message.contains("sphere"), "{}", err.message);
    }

    #[test]
    fn builtin_docs_are_complete() {
        for doc in BUILTIN_DOCS {
            if !doc.name.is_empty() {
                assert!(is_builtin(doc.name), "文档中的 `{}` 不是内置函数", doc.name);
            }
        }
        let documented = BUILTIN_DOCS.iter().filter(|d| !d.name.is_empty()).count();
        assert!(documented >= 60, "内置函数文档数量不足：{documented}");
    }

    #[test]
    fn math_function() {
        let c = build("sphere(sqrt(4) + sin(pi / 2))").unwrap(); // r = 3
        assert!(c.eval(Vec3::new(2.9, 0.0, 0.0)) < 0.0);
        assert!(c.eval(Vec3::new(3.1, 0.0, 0.0)) > 0.0);
    }

    #[test]
    fn grid_and_ring() {
        let c = build("grid(3, 2, 1, 1, 1, 0, sphere(0.2))").unwrap();
        assert!(c.eval(Vec3::new(-1.0, -0.5, 0.0)) < 0.0);
        assert!(c.eval(Vec3::new(1.0, 0.5, 0.0)) < 0.0);
        assert!(c.eval(Vec3::ZERO) > 0.0);
    }

    #[test]
    fn poly_and_revolve() {
        let c = build("revolve(poly([[0,0],[1,0],[1,1]]))").unwrap();
        assert!(c.bbox.is_valid());
    }

    #[test]
    fn let_last_value_is_model() {
        let c = build("let model = sphere(1);").unwrap();
        assert!(c.eval(Vec3::ZERO) < 0.0);
    }

    #[test]
    fn number_result_is_rejected() {
        let err = build("let a = 1 + 2;").unwrap_err();
        assert!(err.message.contains("数字"));
    }

    #[test]
    fn zero_scale_rejected() {
        let err = build("scale(0, sphere(1))").unwrap_err();
        assert!(err.message.contains("缩放系数不能为 0"));
    }
}