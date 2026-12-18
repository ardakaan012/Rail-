//! Rail Script: a small, safe scripting language that looks like Rust but is
//! easier: no borrow checker, no lifetimes, types are optional and `mut` is
//! accepted but not required. Files use the `.rail` extension.
//!
//! ```text
//! // state that lives as long as the script instance
//! let mut speed: f32 = 2.0;
//! let mut hits = 0;
//!
//! fn ready() {
//!     println!("ready, speed = {speed}");
//! }
//!
//! fn process(dt: f32) {
//!     let mut p = pos();
//!     if action("jump") && p.y < 0.01 {
//!         p.y += 1.0;
//!         set_pos(p);
//!     }
//!     set_rot_y(rot_y() + speed * dt);
//!     for i in 0..3 { hits += i; }
//! }
//!
//! fn on_hit(damage: f32) -> f32 {
//!     hits += 1;
//!     hits as f32 * damage        // last expression is returned
//! }
//! ```
//!
//! Values: `nil`, booleans, numbers (f64), strings, `Vec3` (with `.x .y .z`).
//! Statements: top-level `let`/`let mut`/`const`/`static` (instance state),
//! `let`, assignment (`= += -= *= /=`, also `v.x += 1.0`), `if / else if /
//! else`, `while`, `loop`, `for i in a..b` / `a..=b`, `break`, `continue`,
//! `return`, and a final expression without `;` as the return value.
//! Operators: `+ - * / %`, comparisons, `== !=`, `&& || !`, unary `-`, `as T`.
//! Macros: `println!`, `print!`, `format!` with `{}`, `{name}`, `{:.2}`.
//! Built-ins (also as methods, `x.sin()`, `v.length()`, `a.dot(b)`):
//! `vec3`/`Vec3::new len/length normalize dot sin cos tan atan2 sqrt abs min
//! max floor ceil round clamp lerp str print`, constants `PI`, `TAU`,
//! `Vec3::ZERO`, `Vec3::ONE`, `Vec3::X/Y/Z`. Hosts add their own functions
//! (resolved by name at compile time, so typos fail when loading).
//! The older spelling (`var`, `and`, `or`, `not`) still works.
//!
//! Safety: scripts cannot touch memory, files or the network; each call has
//! an instruction budget and a call-depth limit, so a runaway loop returns an
//! error instead of hanging the game.

use rail_math::Vec3;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Num(f64),
    Vec3(Vec3),
    Str(Rc<str>),
}

impl Value {
    pub fn truthy(&self) -> bool {
        !matches!(self, Value::Nil | Value::Bool(false))
    }
    pub fn as_num(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn as_vec3(&self) -> Option<Vec3> {
        match self {
            Value::Vec3(v) => Some(*v),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "bool",
            Value::Num(_) => "number",
            Value::Vec3(_) => "vec3",
            Value::Str(_) => "string",
        }
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Nil => write!(f, "nil"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Num(n) => write!(f, "{n}"),
            Value::Vec3(v) => write!(f, "({}, {}, {})", v.x, v.y, v.z),
            Value::Str(s) => write!(f, "{s}"),
        }
    }
}

// ------------------------------------------------------------------ lexer

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Kw(&'static str),
    Sym(&'static str),
    Eof,
}

const KEYWORDS: [&str; 22] = ["fn", "var", "let", "if", "else", "while", "return", "break", "continue", "true", "false", "nil", "and", "or", "not", "mut", "loop", "for", "in", "as", "const", "static"];
const SYMBOLS: [&str; 34] = [
    "..=", "..", "::", "->", "&&", "||", "+=", "-=", "*=", "/=", "==", "!=", "<=", ">=", "(", ")", "{", "}", ",", ".", "+", "-", "*", "/", "%", "<", ">", "=", ";", "!", ":", "&", "[", "]",
];

fn lex(src: &str) -> Result<Vec<(Tok, u32)>, String> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut line = 1u32;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
        } else if c.is_ascii_whitespace() {
            i += 1;
        } else if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if c.is_ascii_digit() {
            let st = i;
            let mut dot = false;
            while i < b.len() {
                let d = b[i];
                if d.is_ascii_digit() || d == b'_' {
                    i += 1;
                } else if d == b'.' && !dot {
                    // `1.5` and `2.` are numbers; `0..10` is a range and
                    // `2.0.sqrt()` a method call on a number.
                    let n = b.get(i + 1).copied().unwrap_or(b' ');
                    if n == b'.' || n.is_ascii_alphabetic() || n == b'_' {
                        break;
                    }
                    dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            let t: String = src[st..i].replace('_', "");
            // Rust type suffixes like `1.0f32` or `3_i32` are accepted and ignored.
            for suf in ["f32", "f64", "i32", "i64", "u32", "u64", "usize"] {
                let rest = &src[i..];
                if rest.starts_with(suf) && !rest[suf.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
                    i += suf.len();
                    break;
                }
            }
            out.push((Tok::Num(t.parse().map_err(|_| format!("line {line}: bad number '{t}'"))?), line));
        } else if c == b'"' {
            i += 1;
            let mut s = String::new();
            loop {
                let Some(&ch) = b.get(i) else { return Err(format!("line {line}: unterminated string")) };
                i += 1;
                match ch {
                    b'"' => break,
                    b'\\' => {
                        let e = *b.get(i).ok_or(format!("line {line}: bad escape"))?;
                        i += 1;
                        s.push(match e {
                            b'n' => '\n',
                            b't' => '\t',
                            b'"' => '"',
                            b'\\' => '\\',
                            _ => return Err(format!("line {line}: unknown escape")),
                        });
                    }
                    b'\n' => return Err(format!("line {line}: newline in string")),
                    _ => {
                        // Copy the full UTF-8 sequence.
                        let st = i - 1;
                        let mut end = i;
                        while end < b.len() && (b[end] & 0xC0) == 0x80 {
                            end += 1;
                        }
                        s.push_str(&src[st..end]);
                        i = end;
                    }
                }
            }
            out.push((Tok::Str(s), line));
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let w = &src[st..i];
            match KEYWORDS.iter().find(|k| **k == w) {
                Some(k) => out.push((Tok::Kw(k), line)),
                None => out.push((Tok::Ident(w.to_string()), line)),
            }
        } else {
            let sym = SYMBOLS.iter().find(|s| b[i..].starts_with(s.as_bytes())).ok_or_else(|| format!("line {line}: unexpected character '{}'", c as char))?;
            i += sym.len();
            out.push((Tok::Sym(sym), line));
        }
    }
    out.push((Tok::Eof, line));
    Ok(out)
}

// ------------------------------------------------------------------ AST

#[derive(Clone, Copy, Debug, PartialEq)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Builtin {
    Vec3,
    Len,
    Normalize,
    Dot,
    Sin,
    Cos,
    Tan,
    Atan2,
    Sqrt,
    Abs,
    Min,
    Max,
    Floor,
    Ceil,
    Round,
    Clamp,
    Lerp,
    Str,
    Print,
}

const BUILTINS: [(&str, Builtin, usize); 19] = [
    ("vec3", Builtin::Vec3, 3),
    ("len", Builtin::Len, 1),
    ("normalize", Builtin::Normalize, 1),
    ("dot", Builtin::Dot, 2),
    ("sin", Builtin::Sin, 1),
    ("cos", Builtin::Cos, 1),
    ("tan", Builtin::Tan, 1),
    ("atan2", Builtin::Atan2, 2),
    ("sqrt", Builtin::Sqrt, 1),
    ("abs", Builtin::Abs, 1),
    ("min", Builtin::Min, 2),
    ("max", Builtin::Max, 2),
    ("floor", Builtin::Floor, 1),
    ("ceil", Builtin::Ceil, 1),
    ("round", Builtin::Round, 1),
    ("clamp", Builtin::Clamp, 3),
    ("lerp", Builtin::Lerp, 3),
    ("str", Builtin::Str, 1),
    ("print", Builtin::Print, usize::MAX),
];

#[derive(Clone, Debug)]
enum Callee {
    Script(u16),
    Builtin(Builtin),
    Native(u16),
}

#[derive(Clone, Debug)]
enum Expr {
    Const(Value),
    Local(u16),
    Global(u16),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Call(Callee, Vec<Expr>, u32),
    Field(Box<Expr>, u8, u32),
    /// `base` with component `idx` replaced (for `v.x = ..`).
    WithField(Box<Expr>, u8, Box<Expr>, u32),
    /// `format!` / `println!` pieces.
    Fmt(Vec<FmtPart>),
}

#[derive(Clone, Debug)]
enum FmtPart {
    Lit(Rc<str>),
    Val(Expr, Option<u8>),
}

#[derive(Clone, Debug)]
enum Stmt {
    SetLocal(u16, Expr),
    SetGlobal(u16, Expr),
    Expr(Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    While(Expr, Vec<Stmt>),
    /// `for slot in start..end` (`true` = inclusive `..=`).
    For(u16, Expr, Expr, bool, Vec<Stmt>),
    /// A block's last expression written without `;` (Rust's tail value).
    Tail(Expr),
    Return(Option<Expr>),
    Break,
    Continue,
}

#[derive(Clone, Debug)]
struct Function {
    name: String,
    params: u16,
    locals: u16,
    body: Vec<Stmt>,
}

/// A compiled script, shareable by many instances.
#[derive(Debug)]
pub struct Program {
    globals: Vec<(String, Expr)>,
    functions: Vec<Function>,
    natives: Vec<String>,
}

// ------------------------------------------------------------------ parser

struct Parser<'a> {
    toks: Vec<(Tok, u32)>,
    i: usize,
    natives: &'a [&'a str],
    used_natives: Vec<String>,
    globals: Vec<String>,
    fn_names: Vec<(String, u16)>,
    /// Lexical scopes of local names → slot.
    scopes: Vec<Vec<(String, u16)>>,
    next_slot: u16,
    max_slot: u16,
    loop_depth: u32,
}

type PResult<T> = Result<T, String>;

impl<'a> Parser<'a> {
    fn peek(&self) -> &Tok {
        &self.toks[self.i].0
    }
    fn line(&self) -> u32 {
        self.toks[self.i].1
    }
    fn err<T>(&self, m: impl Into<String>) -> PResult<T> {
        Err(format!("line {}: {}", self.line(), m.into()))
    }
    fn next(&mut self) -> Tok {
        let t = self.toks[self.i].0.clone();
        if self.i + 1 < self.toks.len() {
            self.i += 1;
        }
        t
    }
    fn is_sym(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Sym(x) if *x == s)
    }
    fn is_kw(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Kw(x) if *x == s)
    }
    fn eat_sym(&mut self, s: &str) -> bool {
        if self.is_sym(s) {
            self.next();
            true
        } else {
            false
        }
    }
    fn expect_sym(&mut self, s: &str) -> PResult<()> {
        if self.eat_sym(s) {
            Ok(())
        } else {
            self.err(format!("expected '{s}'"))
        }
    }
    fn ident(&mut self) -> PResult<String> {
        match self.next() {
            Tok::Ident(s) => Ok(s),
            _ => {
                self.i -= 1;
                self.err("expected a name")
            }
        }
    }

    /// Skip a type annotation: `f32`, `&mut Vec3`, `Option<f32>`, `()`.
    /// Types are only for readability; values are checked at run time.
    fn skip_type(&mut self) -> PResult<()> {
        while self.eat_sym("&") {}
        if self.is_kw("mut") {
            self.next();
        }
        if self.eat_sym("(") {
            let mut depth = 1;
            while depth > 0 {
                match self.next() {
                    Tok::Sym("(") => depth += 1,
                    Tok::Sym(")") => depth -= 1,
                    Tok::Eof => return self.err("unfinished type"),
                    _ => {}
                }
            }
            return Ok(());
        }
        self.ident()?;
        while self.eat_sym("::") {
            self.ident()?;
        }
        if self.eat_sym("<") {
            let mut depth = 1;
            while depth > 0 {
                match self.next() {
                    Tok::Sym("<") => depth += 1,
                    Tok::Sym(">") => depth -= 1,
                    Tok::Eof => return self.err("unfinished type"),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn resolve_call(&mut self, name: &str, args: Vec<Expr>, line: u32) -> PResult<Expr> {
        let name = match name {
            "length" => "len",
            "Vec3::new" => "vec3",
            "to_string" => "str",
            n => n,
        };
        let callee = if let Some((_, i)) = self.fn_names.iter().find(|(n, _)| *n == name) {
            Callee::Script(*i)
        } else if let Some((_, b, arity)) = BUILTINS.iter().find(|(n, _, _)| *n == name) {
            if *arity != usize::MAX && *arity != args.len() {
                return Err(format!("line {line}: {name}() takes {arity} argument(s), got {}", args.len()));
            }
            Callee::Builtin(*b)
        } else if self.natives.contains(&name) {
            let i = match self.used_natives.iter().position(|n| *n == name) {
                Some(i) => i,
                None => {
                    self.used_natives.push(name.to_string());
                    self.used_natives.len() - 1
                }
            };
            Callee::Native(i as u16)
        } else {
            return Err(format!("line {line}: unknown function '{name}'"));
        };
        Ok(Expr::Call(callee, args, line))
    }

    fn var_expr(&self, name: &str, line: u32) -> PResult<Expr> {
        if let Some(s) = self.find_local(name) {
            return Ok(Expr::Local(s));
        }
        if let Some(g) = self.globals.iter().position(|g| *g == name) {
            return Ok(Expr::Global(g as u16));
        }
        Err(format!("line {line}: unknown variable '{name}'"))
    }

    /// `println!("x = {} and {y:.2}", x)` → pieces.
    fn format_args(&mut self, line: u32) -> PResult<Vec<FmtPart>> {
        self.expect_sym("(")?;
        if self.eat_sym(")") {
            return Ok(Vec::new());
        }
        let Tok::Str(fmt) = self.next() else { return Err(format!("line {line}: the first argument must be a \"string\"")) };
        let mut args = Vec::new();
        while self.eat_sym(",") {
            if self.is_sym(")") {
                break;
            }
            args.push(Some(self.expr()?));
        }
        self.expect_sym(")")?;
        let mut parts = Vec::new();
        let mut lit = String::new();
        let mut next_arg = 0usize;
        let mut chars = fmt.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '{' && chars.peek() == Some(&'{') {
                chars.next();
                lit.push('{');
            } else if c == '}' && chars.peek() == Some(&'}') {
                chars.next();
                lit.push('}');
            } else if c == '{' {
                let mut inner = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(ch) => inner.push(ch),
                        None => return Err(format!("line {line}: missing '}}' in format string")),
                    }
                }
                let (what, spec) = inner.split_once(':').unwrap_or((inner.as_str(), ""));
                let prec = match spec.trim_end_matches('?').strip_prefix('.') {
                    Some(d) => Some(d.parse::<u8>().map_err(|_| format!("line {line}: bad precision '{{:{spec}}}'"))?),
                    None => None,
                };
                let what = what.trim();
                let e = if what.is_empty() || what.chars().all(|c| c.is_ascii_digit()) {
                    let idx = if what.is_empty() {
                        next_arg += 1;
                        next_arg - 1
                    } else {
                        what.parse().unwrap_or(0)
                    };
                    match args.get(idx) {
                        Some(Some(e)) => e.clone(),
                        _ => return Err(format!("line {line}: format string wants argument {}, but only {} given", idx + 1, args.len())),
                    }
                } else {
                    self.var_expr(what, line)?
                };
                if !lit.is_empty() {
                    parts.push(FmtPart::Lit(std::mem::take(&mut lit).into()));
                }
                parts.push(FmtPart::Val(e, prec));
            } else {
                lit.push(c);
            }
        }
        if next_arg < args.len() && !fmt.contains("{0") && !fmt.contains("{1") {
            return Err(format!("line {line}: {} argument(s) given but the format string uses {next_arg}", args.len()));
        }
        if !lit.is_empty() {
            parts.push(FmtPart::Lit(lit.into()));
        }
        Ok(parts)
    }

    fn find_local(&self, name: &str) -> Option<u16> {
        self.scopes.iter().rev().flat_map(|s| s.iter().rev()).find(|(n, _)| n == name).map(|(_, s)| *s)
    }

    fn declare_local(&mut self, name: String) -> PResult<u16> {
        if self.next_slot == u16::MAX {
            return self.err("too many locals");
        }
        let s = self.next_slot;
        self.next_slot += 1;
        self.max_slot = self.max_slot.max(self.next_slot);
        self.scopes.last_mut().expect("scope").push((name, s));
        Ok(s)
    }

    fn block(&mut self) -> PResult<Vec<Stmt>> {
        self.expect_sym("{")?;
        self.scopes.push(Vec::new());
        let mut out = Vec::new();
        while !self.is_sym("}") {
            if matches!(self.peek(), Tok::Eof) {
                return self.err("missing '}'");
            }
            let st = self.stmt()?;
            let semi = self.eat_sym(";");
            // `x * 2.0` as the last line of a block (no `;`) is its value.
            out.push(match st {
                Stmt::Expr(e) if !semi && self.is_sym("}") => Stmt::Tail(e),
                st => st,
            });
        }
        self.next();
        // Slots are not reused across sibling blocks: simpler and still tiny.
        self.scopes.pop();
        Ok(out)
    }

    fn stmt(&mut self) -> PResult<Stmt> {
        if self.is_kw("let") || self.is_kw("var") {
            self.next();
            if self.is_kw("mut") {
                self.next();
            }
            let name = self.ident()?;
            if self.eat_sym(":") {
                self.skip_type()?;
            }
            let e = if self.eat_sym("=") { self.expr()? } else { Expr::Const(Value::Nil) };
            let slot = self.declare_local(name)?;
            return Ok(Stmt::SetLocal(slot, e));
        }
        if self.is_kw("loop") {
            self.next();
            self.loop_depth += 1;
            let body = self.block()?;
            self.loop_depth -= 1;
            return Ok(Stmt::While(Expr::Const(Value::Bool(true)), body));
        }
        if self.is_kw("for") {
            self.next();
            let name = self.ident()?;
            if !self.is_kw("in") {
                return self.err("expected 'in' (for i in 0..10)");
            }
            self.next();
            let start = self.expr()?;
            let inclusive = if self.eat_sym("..=") {
                true
            } else if self.eat_sym("..") {
                false
            } else {
                return self.err("expected a range like 0..10 or 1..=5");
            };
            let end = self.expr()?;
            self.scopes.push(Vec::new());
            let slot = self.declare_local(name)?;
            self.loop_depth += 1;
            let body = self.block()?;
            self.loop_depth -= 1;
            self.scopes.pop();
            return Ok(Stmt::For(slot, start, end, inclusive, body));
        }
        if self.is_kw("if") {
            self.next();
            let c = self.expr()?;
            let then = self.block()?;
            let els = if self.is_kw("else") {
                self.next();
                if self.is_kw("if") {
                    vec![self.stmt()?]
                } else {
                    self.block()?
                }
            } else {
                Vec::new()
            };
            return Ok(Stmt::If(c, then, els));
        }
        if self.is_kw("while") {
            self.next();
            let c = self.expr()?;
            self.loop_depth += 1;
            let body = self.block()?;
            self.loop_depth -= 1;
            return Ok(Stmt::While(c, body));
        }
        if self.is_kw("return") {
            self.next();
            if self.is_sym("}") || self.is_sym(";") {
                return Ok(Stmt::Return(None));
            }
            return Ok(Stmt::Return(Some(self.expr()?)));
        }
        if self.is_kw("break") || self.is_kw("continue") {
            let brk = self.is_kw("break");
            if self.loop_depth == 0 {
                return self.err("break/continue outside a loop");
            }
            self.next();
            return Ok(if brk { Stmt::Break } else { Stmt::Continue });
        }
        // Assignment (`x = e`, `x += e`, `v.y -= e`) or expression statement.
        if let Tok::Ident(name) = self.peek().clone() {
            let field = match (&self.toks[self.i + 1].0, self.toks.get(self.i + 2).map(|t| &t.0)) {
                (Tok::Sym("."), Some(Tok::Ident(f))) => match f.as_str() {
                    "x" => Some(0u8),
                    "y" => Some(1),
                    "z" => Some(2),
                    _ => None,
                },
                _ => None,
            };
            let op_at = if field.is_some() { self.i + 3 } else { self.i + 1 };
            let op = match self.toks.get(op_at).map(|t| &t.0) {
                Some(Tok::Sym("=")) => Some(None),
                Some(Tok::Sym("+=")) => Some(Some(BinOp::Add)),
                Some(Tok::Sym("-=")) => Some(Some(BinOp::Sub)),
                Some(Tok::Sym("*=")) => Some(Some(BinOp::Mul)),
                Some(Tok::Sym("/=")) => Some(Some(BinOp::Div)),
                _ => None,
            };
            if let Some(op) = op {
                let line = self.line();
                self.i = op_at + 1;
                let rhs = self.expr()?;
                let target = match self.var_expr(&name, line) {
                    Ok(t) => t,
                    Err(_) => return Err(format!("line {line}: assignment to undeclared '{name}' (declare it first with let)")),
                };
                let cur = match field {
                    Some(f) => Expr::Field(Box::new(target.clone()), f, line),
                    None => target.clone(),
                };
                let mut val = match op {
                    Some(op) => Expr::Bin(op, Box::new(cur), Box::new(rhs)),
                    None => rhs,
                };
                if let Some(f) = field {
                    val = Expr::WithField(Box::new(target.clone()), f, Box::new(val), line);
                }
                return Ok(match target {
                    Expr::Local(s) => Stmt::SetLocal(s, val),
                    Expr::Global(g) => Stmt::SetGlobal(g, val),
                    _ => unreachable!("var_expr returns locals or globals"),
                });
            }
        }
        Ok(Stmt::Expr(self.expr()?))
    }

    fn expr(&mut self) -> PResult<Expr> {
        self.or()
    }
    fn or(&mut self) -> PResult<Expr> {
        let mut l = self.and()?;
        while self.is_kw("or") || self.is_sym("||") {
            self.next();
            l = Expr::Or(Box::new(l), Box::new(self.and()?));
        }
        Ok(l)
    }
    fn and(&mut self) -> PResult<Expr> {
        let mut l = self.cmp()?;
        while self.is_kw("and") || self.is_sym("&&") {
            self.next();
            l = Expr::And(Box::new(l), Box::new(self.cmp()?));
        }
        Ok(l)
    }
    fn cmp(&mut self) -> PResult<Expr> {
        let mut l = self.add()?;
        loop {
            let op = match self.peek() {
                Tok::Sym("==") => BinOp::Eq,
                Tok::Sym("!=") => BinOp::Ne,
                Tok::Sym("<") => BinOp::Lt,
                Tok::Sym("<=") => BinOp::Le,
                Tok::Sym(">") => BinOp::Gt,
                Tok::Sym(">=") => BinOp::Ge,
                _ => return Ok(l),
            };
            self.next();
            l = Expr::Bin(op, Box::new(l), Box::new(self.add()?));
        }
    }
    fn add(&mut self) -> PResult<Expr> {
        let mut l = self.mul()?;
        loop {
            let op = match self.peek() {
                Tok::Sym("+") => BinOp::Add,
                Tok::Sym("-") => BinOp::Sub,
                _ => return Ok(l),
            };
            self.next();
            l = Expr::Bin(op, Box::new(l), Box::new(self.mul()?));
        }
    }
    fn mul(&mut self) -> PResult<Expr> {
        let mut l = self.unary()?;
        loop {
            let op = match self.peek() {
                Tok::Sym("*") => BinOp::Mul,
                Tok::Sym("/") => BinOp::Div,
                Tok::Sym("%") => BinOp::Rem,
                _ => return Ok(l),
            };
            self.next();
            l = Expr::Bin(op, Box::new(l), Box::new(self.unary()?));
        }
    }
    fn unary(&mut self) -> PResult<Expr> {
        if self.eat_sym("-") {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.is_kw("not") || self.is_sym("!") {
            self.next();
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        self.postfix()
    }
    fn postfix(&mut self) -> PResult<Expr> {
        let mut e = self.primary()?;
        loop {
            if self.is_kw("as") {
                // Casts are no-ops: every number is an f64.
                self.next();
                self.skip_type()?;
                continue;
            }
            if !self.is_sym(".") {
                break;
            }
            let line = self.line();
            self.next();
            let f = self.ident()?;
            if self.eat_sym("(") {
                // Method call: `x.sin()`, `a.dot(b)` → `sin(x)`, `dot(a, b)`.
                let mut args = vec![e];
                if !self.eat_sym(")") {
                    loop {
                        args.push(self.expr()?);
                        if self.eat_sym(")") {
                            break;
                        }
                        self.expect_sym(",")?;
                    }
                }
                e = self.resolve_call(&f, args, line)?;
                continue;
            }
            let idx = match f.as_str() {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                _ => return self.err(format!("unknown field '{f}' (vec3 has x, y, z)")),
            };
            e = Expr::Field(Box::new(e), idx, line);
        }
        Ok(e)
    }
    fn primary(&mut self) -> PResult<Expr> {
        let line = self.line();
        match self.next() {
            Tok::Num(n) => Ok(Expr::Const(Value::Num(n))),
            Tok::Str(s) => Ok(Expr::Const(Value::Str(s.into()))),
            Tok::Kw("true") => Ok(Expr::Const(Value::Bool(true))),
            Tok::Kw("false") => Ok(Expr::Const(Value::Bool(false))),
            Tok::Kw("nil") => Ok(Expr::Const(Value::Nil)),
            Tok::Sym("(") => {
                let e = self.expr()?;
                self.expect_sym(")")?;
                Ok(e)
            }
            Tok::Ident(first) => {
                // Paths: `Vec3::new`, `std::f32::consts::PI`.
                let mut name = first;
                while self.eat_sym("::") {
                    let seg = self.ident()?;
                    name = format!("{name}::{seg}");
                }
                if self.is_sym("!") && matches!(self.toks[self.i + 1].0, Tok::Sym("(")) {
                    self.next();
                    let parts = self.format_args(line)?;
                    return match name.as_str() {
                        "println" | "print" | "dbg" => Ok(Expr::Call(Callee::Builtin(Builtin::Print), vec![Expr::Fmt(parts)], line)),
                        "format" => Ok(Expr::Fmt(parts)),
                        _ => Err(format!("line {line}: unknown macro '{name}!' (println!, print!, format!)")),
                    };
                }
                if self.eat_sym("(") {
                    let mut args = Vec::new();
                    if !self.eat_sym(")") {
                        loop {
                            args.push(self.expr()?);
                            if self.eat_sym(")") {
                                break;
                            }
                            self.expect_sym(",")?;
                        }
                    }
                    return self.resolve_call(&name, args, line);
                }
                let last = name.rsplit("::").next().unwrap_or("");
                let v = |x: f32, y: f32, z: f32| Ok(Expr::Const(Value::Vec3(Vec3::new(x, y, z))));
                match (name.as_str(), last) {
                    (_, "PI") if !name.starts_with("Vec3") => return Ok(Expr::Const(Value::Num(std::f64::consts::PI))),
                    (_, "TAU") if !name.starts_with("Vec3") => return Ok(Expr::Const(Value::Num(std::f64::consts::TAU))),
                    ("Vec3::ZERO", _) => return v(0.0, 0.0, 0.0),
                    ("Vec3::ONE", _) => return v(1.0, 1.0, 1.0),
                    ("Vec3::X", _) => return v(1.0, 0.0, 0.0),
                    ("Vec3::Y", _) => return v(0.0, 1.0, 0.0),
                    ("Vec3::Z", _) => return v(0.0, 0.0, 1.0),
                    _ => {}
                }
                if let Some(e) = self.find_local(&name).map(Expr::Local) {
                    return Ok(e);
                }
                self.var_expr(&name, line)
            }
            t => Err(format!("line {line}: unexpected {t:?}")),
        }
    }
}

/// Compile source. `natives` lists the host function names scripts may call.
pub fn compile(src: &str, natives: &[&str]) -> Result<Program, String> {
    let toks = lex(src)?;
    // Pass 1: collect function and global names (functions may be called
    // before they are defined).
    let mut fn_names = Vec::new();
    let mut globals = Vec::new();
    let mut depth = 0i32;
    for w in toks.windows(2) {
        match (&w[0].0, &w[1].0) {
            (Tok::Sym("{"), _) => depth += 1,
            (Tok::Sym("}"), _) => depth -= 1,
            (Tok::Kw("fn"), Tok::Ident(n)) if depth == 0 => {
                if fn_names.iter().any(|(x, _): &(String, u16)| x == n) {
                    return Err(format!("line {}: function '{n}' defined twice", w[1].1));
                }
                fn_names.push((n.clone(), fn_names.len() as u16));
            }
            _ => {}
        }
    }
    // Top-level state: `var x`, `let x`, `let mut x`, `const X`, `static mut X`.
    depth = 0;
    for (i, (t, _)) in toks.iter().enumerate() {
        match t {
            Tok::Sym("{") => depth += 1,
            Tok::Sym("}") => depth -= 1,
            Tok::Kw("var" | "let" | "const" | "static") if depth == 0 => {
                let mut j = i + 1;
                if matches!(toks.get(j), Some((Tok::Kw("mut"), _))) {
                    j += 1;
                }
                if let Some((Tok::Ident(n), l)) = toks.get(j) {
                    if globals.contains(n) {
                        return Err(format!("line {l}: '{n}' declared twice"));
                    }
                    globals.push(n.clone());
                }
            }
            _ => {}
        }
    }
    let mut p = Parser { toks, i: 0, natives, used_natives: Vec::new(), globals, fn_names, scopes: Vec::new(), next_slot: 0, max_slot: 0, loop_depth: 0 };
    let mut functions: Vec<Function> = Vec::new();
    let mut global_init = Vec::new();
    loop {
        match p.peek().clone() {
            Tok::Eof => break,
            Tok::Kw("var" | "let" | "const" | "static") => {
                p.next();
                if p.is_kw("mut") {
                    p.next();
                }
                let name = p.ident()?;
                if p.eat_sym(":") {
                    p.skip_type()?;
                }
                p.scopes.push(Vec::new());
                let init = if p.eat_sym("=") { p.expr()? } else { Expr::Const(Value::Nil) };
                p.scopes.pop();
                global_init.push((name, init));
                p.eat_sym(";");
            }
            Tok::Kw("fn") => {
                p.next();
                let name = p.ident()?;
                p.expect_sym("(")?;
                p.scopes.push(Vec::new());
                p.next_slot = 0;
                p.max_slot = 0;
                let mut params = 0u16;
                if !p.eat_sym(")") {
                    loop {
                        if p.is_kw("mut") {
                            p.next();
                        }
                        let a = p.ident()?;
                        if p.eat_sym(":") {
                            p.skip_type()?;
                        }
                        p.declare_local(a)?;
                        params += 1;
                        if p.eat_sym(")") {
                            break;
                        }
                        p.expect_sym(",")?;
                    }
                }
                if p.eat_sym("->") {
                    p.skip_type()?;
                }
                let mut body = p.block()?;
                tail_return(&mut body);
                p.scopes.pop();
                functions.push(Function { name, params, locals: p.max_slot, body });
            }
            Tok::Sym(";") => {
                p.next();
            }
            _ => return p.err("expected 'fn' or 'let' at the top level"),
        }
    }
    Ok(Program { globals: global_init, functions, natives: p.used_natives })
}

/// A function's tail value becomes its return value, also through `if/else`.
fn tail_return(body: &mut [Stmt]) {
    match body.last_mut() {
        Some(Stmt::Tail(_)) => {
            if let Some(Stmt::Tail(e)) = body.last().cloned() {
                *body.last_mut().expect("last") = Stmt::Return(Some(e));
            }
        }
        Some(Stmt::If(_, t, f)) => {
            tail_return(t);
            tail_return(f);
        }
        _ => {}
    }
}

impl Program {
    pub fn has_function(&self, name: &str) -> bool {
        self.functions.iter().any(|f| f.name == name)
    }
    pub fn function_index(&self, name: &str) -> Option<usize> {
        self.functions.iter().position(|f| f.name == name)
    }
    /// Host functions this program calls, in native-index order.
    pub fn natives(&self) -> &[String] {
        &self.natives
    }
    pub fn global_names(&self) -> impl Iterator<Item = &str> {
        self.globals.iter().map(|g| g.0.as_str())
    }
}

// ------------------------------------------------------------------ VM

/// Host side of native calls: `index` is the position in `Program::natives()`.
pub trait Host {
    fn call(&mut self, name: &str, args: &[Value]) -> Result<Value, String>;
    fn print(&mut self, text: &str) {
        println!("{text}");
    }
}

enum Flow {
    Normal,
    Break,
    Continue,
    Return(Value),
}

/// One running script: its own `var` state over a shared `Program`.
pub struct Instance {
    pub program: Rc<Program>,
    pub globals: Vec<Value>,
    stack: Vec<Value>,
    args: Vec<Value>,
    budget: u64,
    depth: u32,
    /// Instructions allowed per top-level call.
    pub max_steps: u64,
}

const MAX_DEPTH: u32 = 64;

impl Instance {
    /// Create and run `var` initializers.
    pub fn new(program: Rc<Program>, host: &mut dyn Host) -> Result<Self, String> {
        let mut inst = Instance { globals: vec![Value::Nil; program.globals.len()], program, stack: Vec::with_capacity(256), args: Vec::with_capacity(16), budget: 0, depth: 0, max_steps: 1_000_000 };
        inst.budget = inst.max_steps;
        let p = inst.program.clone();
        for (i, (_, e)) in p.globals.iter().enumerate() {
            let v = inst.eval(e, 0, host)?;
            inst.globals[i] = v;
        }
        Ok(inst)
    }

    pub fn global(&self, name: &str) -> Option<&Value> {
        self.program.globals.iter().position(|g| g.0 == name).map(|i| &self.globals[i])
    }

    /// Call `name` if the script defines it (`Ok(None)` otherwise).
    pub fn call(&mut self, name: &str, args: &[Value], host: &mut dyn Host) -> Result<Option<Value>, String> {
        let Some(fi) = self.program.function_index(name) else { return Ok(None) };
        self.budget = self.max_steps;
        self.depth = 0;
        self.stack.clear();
        let p = self.program.clone();
        let f = &p.functions[fi];
        if args.len() != f.params as usize {
            return Err(format!("{name}() takes {} argument(s), got {}", f.params, args.len()));
        }
        self.stack.extend_from_slice(args);
        self.invoke(fi, 0, host).map(Some).map_err(|e| format!("in {name}(): {e}"))
    }

    fn invoke(&mut self, fi: usize, base: usize, host: &mut dyn Host) -> Result<Value, String> {
        let p = self.program.clone();
        let f = &p.functions[fi];
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("call depth limit reached (infinite recursion?)".into());
        }
        self.stack.resize(base + f.locals as usize, Value::Nil);
        let r = match self.exec_block(&f.body, base, host)? {
            Flow::Return(v) => v,
            _ => Value::Nil,
        };
        self.stack.truncate(base);
        self.depth -= 1;
        Ok(r)
    }

    fn tick(&mut self) -> Result<(), String> {
        if self.budget == 0 {
            return Err("instruction budget exceeded (endless loop?)".into());
        }
        self.budget -= 1;
        Ok(())
    }

    fn exec_block(&mut self, body: &[Stmt], base: usize, host: &mut dyn Host) -> Result<Flow, String> {
        for s in body {
            self.tick()?;
            match s {
                Stmt::SetLocal(slot, e) => {
                    let v = self.eval(e, base, host)?;
                    self.stack[base + *slot as usize] = v;
                }
                Stmt::SetGlobal(g, e) => {
                    let v = self.eval(e, base, host)?;
                    self.globals[*g as usize] = v;
                }
                Stmt::Expr(e) | Stmt::Tail(e) => {
                    self.eval(e, base, host)?;
                }
                Stmt::For(slot, a, b, inclusive, body) => {
                    let a = num(&self.eval(a, base, host)?, "for range start")?;
                    let b = num(&self.eval(b, base, host)?, "for range end")?;
                    let mut i = a;
                    while if *inclusive { i <= b } else { i < b } {
                        self.tick()?;
                        self.stack[base + *slot as usize] = Value::Num(i);
                        match self.exec_block(body, base, host)? {
                            Flow::Break => break,
                            Flow::Return(v) => return Ok(Flow::Return(v)),
                            _ => {}
                        }
                        i += 1.0;
                    }
                }
                Stmt::If(c, t, f) => {
                    let branch = if self.eval(c, base, host)?.truthy() { t } else { f };
                    match self.exec_block(branch, base, host)? {
                        Flow::Normal => {}
                        other => return Ok(other),
                    }
                }
                Stmt::While(c, b) => {
                    while self.eval(c, base, host)?.truthy() {
                        self.tick()?;
                        match self.exec_block(b, base, host)? {
                            Flow::Break => break,
                            Flow::Return(v) => return Ok(Flow::Return(v)),
                            _ => {}
                        }
                    }
                }
                Stmt::Return(e) => {
                    let v = match e {
                        Some(e) => self.eval(e, base, host)?,
                        None => Value::Nil,
                    };
                    return Ok(Flow::Return(v));
                }
                Stmt::Break => return Ok(Flow::Break),
                Stmt::Continue => return Ok(Flow::Continue),
            }
        }
        Ok(Flow::Normal)
    }

    fn eval(&mut self, e: &Expr, base: usize, host: &mut dyn Host) -> Result<Value, String> {
        Ok(match e {
            Expr::Const(v) => v.clone(),
            Expr::Local(s) => self.stack[base + *s as usize].clone(),
            Expr::Global(g) => self.globals[*g as usize].clone(),
            Expr::Neg(x) => match self.eval(x, base, host)? {
                Value::Num(n) => Value::Num(-n),
                Value::Vec3(v) => Value::Vec3(-v),
                v => return Err(format!("cannot negate a {}", v.type_name())),
            },
            Expr::Not(x) => Value::Bool(!self.eval(x, base, host)?.truthy()),
            Expr::And(a, b) => {
                let l = self.eval(a, base, host)?;
                if !l.truthy() {
                    l
                } else {
                    self.eval(b, base, host)?
                }
            }
            Expr::Or(a, b) => {
                let l = self.eval(a, base, host)?;
                if l.truthy() {
                    l
                } else {
                    self.eval(b, base, host)?
                }
            }
            Expr::Bin(op, a, b) => {
                let l = self.eval(a, base, host)?;
                let r = self.eval(b, base, host)?;
                binop(*op, l, r)?
            }
            Expr::WithField(x, i, val, line) => match (self.eval(x, base, host)?, self.eval(val, base, host)?) {
                (Value::Vec3(mut v), Value::Num(n)) => {
                    match i {
                        0 => v.x = n as f32,
                        1 => v.y = n as f32,
                        _ => v.z = n as f32,
                    }
                    Value::Vec3(v)
                }
                (Value::Vec3(_), n) => return Err(format!("line {line}: a vec3 component must be a number, got {}", n.type_name())),
                (v, _) => return Err(format!("line {line}: .{} on a {}", ["x", "y", "z"][*i as usize], v.type_name())),
            },
            Expr::Fmt(parts) => {
                use std::fmt::Write;
                let mut s = String::new();
                for p in parts {
                    match p {
                        FmtPart::Lit(l) => s.push_str(l),
                        FmtPart::Val(e, prec) => {
                            let v = self.eval(e, base, host)?;
                            let _ = match (prec, &v) {
                                (Some(p), Value::Num(n)) => write!(s, "{:.*}", *p as usize, n),
                                (Some(p), Value::Vec3(q)) => write!(s, "({:.p$}, {:.p$}, {:.p$})", q.x, q.y, q.z, p = *p as usize),
                                _ => write!(s, "{v}"),
                            };
                        }
                    }
                }
                Value::Str(s.into())
            }
            Expr::Field(x, i, line) => match self.eval(x, base, host)? {
                Value::Vec3(v) => Value::Num(v.get(*i as usize) as f64),
                v => return Err(format!("line {line}: .{} on a {}", ["x", "y", "z"][*i as usize], v.type_name())),
            },
            Expr::Call(callee, args, line) => {
                self.tick()?;
                match callee {
                    Callee::Script(fi) => {
                        let nb = self.stack.len();
                        for a in args {
                            let v = self.eval(a, base, host)?;
                            self.stack.push(v);
                        }
                        let f = &self.program.functions[*fi as usize];
                        if args.len() != f.params as usize {
                            return Err(format!("line {line}: {}() takes {} argument(s), got {}", f.name, f.params, args.len()));
                        }
                        self.invoke(*fi as usize, nb, host)?
                    }
                    Callee::Builtin(b) => {
                        let mark = self.args.len();
                        for a in args {
                            let v = self.eval(a, base, host)?;
                            self.args.push(v);
                        }
                        let r = builtin(*b, &self.args[mark..], host).map_err(|e| format!("line {line}: {e}"));
                        self.args.truncate(mark);
                        r?
                    }
                    Callee::Native(ni) => {
                        let mark = self.args.len();
                        for a in args {
                            let v = self.eval(a, base, host)?;
                            self.args.push(v);
                        }
                        let p = self.program.clone();
                        let name = &p.natives[*ni as usize];
                        let r = host.call(name, &self.args[mark..]).map_err(|e| format!("line {line}: {name}(): {e}"));
                        self.args.truncate(mark);
                        r?
                    }
                }
            }
        })
    }
}

fn num(v: &Value, what: &str) -> Result<f64, String> {
    v.as_num().ok_or_else(|| format!("{what} expects a number, got {}", v.type_name()))
}

fn binop(op: BinOp, l: Value, r: Value) -> Result<Value, String> {
    use BinOp::*;
    use Value::*;
    Ok(match (op, &l, &r) {
        (Eq, _, _) => Bool(l == r),
        (Ne, _, _) => Bool(l != r),
        (Add, Num(a), Num(b)) => Num(a + b),
        (Sub, Num(a), Num(b)) => Num(a - b),
        (Mul, Num(a), Num(b)) => Num(a * b),
        (Div, Num(a), Num(b)) => Num(a / b),
        (Rem, Num(a), Num(b)) => Num(a.rem_euclid(*b)),
        (Lt, Num(a), Num(b)) => Bool(a < b),
        (Le, Num(a), Num(b)) => Bool(a <= b),
        (Gt, Num(a), Num(b)) => Bool(a > b),
        (Ge, Num(a), Num(b)) => Bool(a >= b),
        (Add, Vec3(a), Vec3(b)) => Vec3(*a + *b),
        (Sub, Vec3(a), Vec3(b)) => Vec3(*a - *b),
        (Mul, Vec3(a), Num(b)) => Vec3(*a * *b as f32),
        (Mul, Num(a), Vec3(b)) => Vec3(*b * *a as f32),
        (Div, Vec3(a), Num(b)) => Vec3(*a * (1.0 / *b as f32)),
        (Add, Str(a), _) => Str(format!("{a}{r}").into()),
        (Lt, Str(a), Str(b)) => Bool(a < b),
        _ => return Err(format!("cannot apply {op:?} to {} and {}", l.type_name(), r.type_name())),
    })
}

fn builtin(b: Builtin, a: &[Value], host: &mut dyn Host) -> Result<Value, String> {
    use Builtin as B;
    let n = |i: usize, w: &str| num(&a[i], w);
    let v3 = |i: usize, w: &str| a[i].as_vec3().ok_or_else(|| format!("{w} expects a vec3, got {}", a[i].type_name()));
    Ok(match b {
        B::Vec3 => Value::Vec3(Vec3::new(n(0, "vec3")? as f32, n(1, "vec3")? as f32, n(2, "vec3")? as f32)),
        B::Len => Value::Num(v3(0, "len")?.length() as f64),
        B::Normalize => Value::Vec3(v3(0, "normalize")?.normalize_or_zero()),
        B::Dot => Value::Num(v3(0, "dot")?.dot(v3(1, "dot")?) as f64),
        B::Sin => Value::Num(n(0, "sin")?.sin()),
        B::Cos => Value::Num(n(0, "cos")?.cos()),
        B::Tan => Value::Num(n(0, "tan")?.tan()),
        B::Atan2 => Value::Num(n(0, "atan2")?.atan2(n(1, "atan2")?)),
        B::Sqrt => Value::Num(n(0, "sqrt")?.sqrt()),
        B::Abs => Value::Num(n(0, "abs")?.abs()),
        B::Min => Value::Num(n(0, "min")?.min(n(1, "min")?)),
        B::Max => Value::Num(n(0, "max")?.max(n(1, "max")?)),
        B::Floor => Value::Num(n(0, "floor")?.floor()),
        B::Ceil => Value::Num(n(0, "ceil")?.ceil()),
        B::Round => Value::Num(n(0, "round")?.round()),
        B::Clamp => Value::Num(n(0, "clamp")?.clamp(n(1, "clamp")?, n(2, "clamp")?.max(n(1, "clamp")?))),
        B::Lerp => match (&a[0], &a[1]) {
            (Value::Vec3(x), Value::Vec3(y)) => Value::Vec3(x.lerp(*y, n(2, "lerp")? as f32)),
            _ => {
                let (x, y, t) = (n(0, "lerp")?, n(1, "lerp")?, n(2, "lerp")?);
                Value::Num(x + (y - x) * t)
            }
        },
        B::Str => Value::Str(a[0].to_string().into()),
        B::Print => {
            let mut s = String::new();
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    s.push(' ');
                }
                s.push_str(&v.to_string());
            }
            host.print(&s);
            Value::Nil
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct TestHost {
        out: Vec<String>,
        pos: Vec3,
    }
    impl Host for TestHost {
        fn call(&mut self, name: &str, args: &[Value]) -> Result<Value, String> {
            match name {
                "pos" => Ok(Value::Vec3(self.pos)),
                "set_pos" => {
                    self.pos = args.first().and_then(|v| v.as_vec3()).ok_or("set_pos(vec3)")?;
                    Ok(Value::Nil)
                }
                _ => Err("unknown".into()),
            }
        }
        fn print(&mut self, t: &str) {
            self.out.push(t.to_string());
        }
    }

    fn run(src: &str, f: &str, args: &[Value]) -> (Result<Option<Value>, String>, TestHost) {
        let mut h = TestHost::default();
        let p = Rc::new(compile(src, &["pos", "set_pos"]).unwrap());
        let mut i = Instance::new(p, &mut h).unwrap();
        let r = i.call(f, args, &mut h);
        (r, h)
    }

    #[test]
    fn arithmetic_control_flow_recursion() {
        let src = r#"
            var base = 10
            fn fib(n) { if n < 2 { return n } return fib(n - 1) + fib(n - 2) }
            fn main(x) {
                let total = 0
                let i = 0
                while true {
                    i = i + 1
                    if i % 2 == 0 { continue }
                    if i > 9 { break }
                    total = total + i
                }
                return total + fib(10) + base * x
            }
        "#;
        let (r, _) = run(src, "main", &[Value::Num(2.0)]);
        assert_eq!(r.unwrap(), Some(Value::Num(25.0 + 55.0 + 20.0)));
    }

    #[test]
    fn vec3_strings_host_calls_and_state() {
        let src = r#"
            var n = 0
            fn step(dt) {
                n = n + 1
                let p = pos() + vec3(1, 0, 0) * dt
                set_pos(p)
                print("step", n, "x=" + str(p.x))
                return n >= 2 and len(p) > 0.5 or false
            }
        "#;
        let mut h = TestHost::default();
        let p = Rc::new(compile(src, &["pos", "set_pos"]).unwrap());
        let mut i = Instance::new(p, &mut h).unwrap();
        assert_eq!(i.call("step", &[Value::Num(0.5)], &mut h).unwrap(), Some(Value::Bool(false)));
        assert_eq!(i.call("step", &[Value::Num(0.5)], &mut h).unwrap(), Some(Value::Bool(true)));
        assert_eq!(h.pos, Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(h.out, vec!["step 1 x=0.5", "step 2 x=1"]);
        assert_eq!(i.global("n"), Some(&Value::Num(2.0)));
        assert_eq!(i.call("missing", &[], &mut h).unwrap(), None);
    }

    #[test]
    fn compile_errors_name_the_line() {
        let e = compile("fn a() {\n  foo(1)\n}", &[]).unwrap_err();
        assert!(e.contains("line 2") && e.contains("unknown function 'foo'"), "{e}");
        assert!(compile("fn a() { x = 1 }", &[]).unwrap_err().contains("undeclared 'x'"));
        assert!(compile("fn a() { break }", &[]).unwrap_err().contains("outside a loop"));
        assert!(compile("fn a() { sin(1, 2) }", &[]).unwrap_err().contains("takes 1"));
        assert!(compile("fn a() {} fn a() {}", &[]).unwrap_err().contains("twice"));
        assert!(compile("x = 1", &[]).is_err());
        assert!(compile("fn a() { let s = \"open }", &[]).is_err());
    }

    #[test]
    fn runtime_errors_and_safety_limits() {
        let (r, _) = run("fn a() { return 1 + \"x\" }", "a", &[]);
        assert!(r.unwrap_err().contains("cannot apply Add to number and string"));
        let (r, _) = run("fn a() { return \"n=\" + 1 }", "a", &[]);
        assert_eq!(r.unwrap(), Some(Value::Str("n=1".into())));
        let (r, _) = run("fn a() { return vec3(1,2,3) * vec3(1,1,1) }", "a", &[]);
        assert!(r.unwrap_err().contains("cannot apply Mul"));
        let (r, _) = run("fn a() { while true { } }", "a", &[]);
        assert!(r.unwrap_err().contains("budget"));
        let (r, _) = run("fn a() { return a() }", "a", &[]);
        assert!(r.unwrap_err().contains("depth"));
        let (r, _) = run("fn a() { return (1).x }", "a", &[]);
        assert!(r.unwrap_err().contains(".x on a number"));
    }

    #[test]
    fn rail_script_syntax() {
        let src = r#"
            // Rail Script: Rust-like, but easy
            let mut hits: i32 = 0;
            const SPEED: f32 = 2.0;

            fn twice(x: f32) -> f32 {
                x * 2.0
            }

            fn sign(x: f32) -> f32 {
                if x < 0.0 { -1.0 } else if x > 0.0 { 1.0 } else { 0.0 }
            }

            fn main(dt: f32) -> f32 {
                let mut total = 0.0;
                for i in 0..5 {
                    if i == 3 { continue; }
                    total += i;              // 0+1+2+4 = 7
                }
                for i in 1..=3 { total *= 1.0; total += i as f32; }   // +6 = 13
                let mut n = 0;
                loop {
                    n += 1;
                    if n >= 4 && true || false { break; }
                }
                let mut p = Vec3::new(1.0, 2.0, 3.0);
                p.y += 10.0;
                p.x = PI.floor();
                hits += 1;
                println!("p = {p:.1}, n = {}, total {:.2}", n, total);
                print!("{}", format!("{{ok}} {}", hits));
                total + twice(n as f32) + p.y + p.x + sign(-dt) + 0.5f32.sqrt() * 0.0 + SPEED
            }
        "#;
        let mut h = TestHost::default();
        let p = Rc::new(compile(src, &["pos", "set_pos"]).unwrap());
        let mut i = Instance::new(p, &mut h).unwrap();
        // 13 + 8 + 12 + 3 - 1 + 0 + 2
        assert_eq!(i.call("main", &[Value::Num(0.5)], &mut h).unwrap(), Some(Value::Num(37.0)));
        assert_eq!(h.out, vec!["p = (3.0, 12.0, 3.0), n = 4, total 13.00", "{ok} 1"]);
        assert_eq!(i.global("hits"), Some(&Value::Num(1.0)));
        assert_eq!(i.call("sign", &[Value::Num(0.0)], &mut h).unwrap(), Some(Value::Num(0.0)));
        // Methods map onto built-ins; old and new spellings mix.
        let (r, _) = run("fn a() -> f32 { let v = Vec3::X * 3.0; v.length() + v.dot(Vec3::ONE) + 2.0.max(1.0) }", "a", &[]);
        assert_eq!(r.unwrap(), Some(Value::Num(8.0)));
        // Errors stay readable.
        assert!(compile("fn a() { y += 1; }", &[]).unwrap_err().contains("undeclared 'y'"));
        assert!(compile("fn a() { println!(\"{} {}\", 1); }", &[]).unwrap_err().contains("argument 2"));
        assert!(compile("fn a() { panic!(\"x\"); }", &[]).unwrap_err().contains("unknown macro"));
        assert!(compile("fn a() { for i in 0 { } }", &[]).unwrap_err().contains("range"));
    }
}
