//! Recursive-descent parser: tokens -> [`Script`].

use super::ast::*;
use super::error::{Pos, ScriptError};
use super::lexer::{lex, Kw, Tok, Token};

pub fn parse(src: &str) -> Result<Script, ScriptError> {
    let toks = lex(src)?;
    let mut p = Parser { toks, i: 0 };
    p.script()
}

struct Parser {
    toks: Vec<Token>,
    i: usize,
}

type R<T> = Result<T, ScriptError>;

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.i].tok
    }
    fn peek_at(&self, n: usize) -> &Tok {
        &self.toks[(self.i + n).min(self.toks.len() - 1)].tok
    }
    fn pos(&self) -> Pos {
        self.toks[self.i].pos
    }
    fn bump(&mut self) -> Token {
        let t = self.toks[self.i].clone();
        if self.i < self.toks.len() - 1 {
            self.i += 1;
        }
        t
    }
    fn is_op(&self, op: &str) -> bool {
        matches!(self.peek(), Tok::Op(o) if *o == op)
    }
    fn is_kw(&self, kw: Kw) -> bool {
        matches!(self.peek(), Tok::Kw(k) if *k == kw)
    }
    fn eat_op(&mut self, op: &str) -> bool {
        if self.is_op(op) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn eat_kw(&mut self, kw: Kw) -> bool {
        if self.is_kw(kw) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn describe(t: &Tok) -> String {
        match t {
            Tok::Ident(s) => format!("'{s}'"),
            Tok::Int(v) => format!("'{v}'"),
            Tok::Float(v) => format!("'{v}'"),
            Tok::Str(_) => "a text".into(),
            Tok::Annotation(a) => format!("'@{a}'"),
            Tok::NodePath(p) => format!("'${p}'"),
            Tok::Kw(k) => format!("'{}'", format!("{k:?}").to_lowercase().replace("selfkw", "self")),
            Tok::Op(o) => format!("'{o}'"),
            Tok::Newline => "the end of the line".into(),
            Tok::Indent => "an indented block".into(),
            Tok::Dedent => "the end of the block".into(),
            Tok::Eof => "the end of the file".into(),
        }
    }
    fn err<T>(&self, msg: impl Into<String>) -> R<T> {
        Err(ScriptError::new(self.pos(), msg))
    }
    fn expect_op(&mut self, op: &str, what: &str) -> R<()> {
        if self.eat_op(op) {
            Ok(())
        } else {
            let mut e = ScriptError::new(self.pos(), format!("expected '{op}' {what}, found {}", Self::describe(self.peek())));
            if op == ":" {
                e = e.with_hint("lines that start a block (func, if, for, while, ...) end with ':'");
            }
            Err(e)
        }
    }
    fn ident(&mut self, what: &str) -> R<(String, Pos)> {
        let pos = self.pos();
        match self.peek().clone() {
            Tok::Ident(s) => {
                self.bump();
                Ok((s, pos))
            }
            t => self.err(format!("expected {what}, found {}", Self::describe(&t))),
        }
    }
    fn end_line(&mut self) -> R<()> {
        match self.peek() {
            Tok::Newline => {
                self.bump();
                Ok(())
            }
            Tok::Eof | Tok::Dedent => Ok(()),
            t => {
                let d = Self::describe(t);
                self.err(format!("expected the end of the line, found {d}"))
            }
        }
    }

    // ------------------------------------------------------------ top level

    fn script(&mut self) -> R<Script> {
        let mut s = Script::default();
        loop {
            match self.peek().clone() {
                Tok::Eof => break,
                Tok::Newline => {
                    self.bump();
                }
                Tok::Indent => return self.err("unexpected indentation at the top of the script"),
                Tok::Kw(Kw::Extends) => {
                    self.bump();
                    let (n, _) = self.ident("a node type after 'extends', like Node3D")?;
                    s.extends = Some(n);
                    self.end_line()?;
                }
                Tok::Kw(Kw::Signal) => {
                    let pos = self.pos();
                    self.bump();
                    let (name, _) = self.ident("a signal name")?;
                    let params = if self.is_op("(") { self.params()? } else { Vec::new() };
                    s.signals.push(SignalDecl { name, params, pos });
                    self.end_line()?;
                }
                Tok::Annotation(a) => {
                    let pos = self.pos();
                    self.bump();
                    let export = match a.as_str() {
                        "export" => Export::Plain,
                        "export_range" => {
                            self.expect_op("(", "after @export_range")?;
                            let mut nums = Vec::new();
                            loop {
                                nums.push(self.signed_number()?);
                                if !self.eat_op(",") {
                                    break;
                                }
                            }
                            self.expect_op(")", "to close @export_range(..)")?;
                            if nums.len() < 2 {
                                return Err(ScriptError::new(pos, "@export_range needs at least a minimum and a maximum: @export_range(0, 10)"));
                            }
                            Export::Range { min: nums[0], max: nums[1], step: nums.get(2).copied().unwrap_or(0.0) }
                        }
                        other => {
                            return Err(ScriptError::new(pos, format!("unknown annotation '@{other}'")).with_hint("use @export or @export_range(min, max, step)"));
                        }
                    };
                    while self.peek() == &Tok::Newline {
                        self.bump();
                    }
                    if !self.is_kw(Kw::Var) {
                        return self.err("@export goes in front of a 'var' declaration");
                    }
                    let mut v = self.var_decl()?;
                    v.export = Some(export);
                    v.pos = pos;
                    s.vars.push(v);
                    self.end_line()?;
                }
                Tok::Kw(Kw::Var) | Tok::Kw(Kw::Const) => {
                    let v = self.var_decl()?;
                    s.vars.push(v);
                    self.end_line()?;
                }
                Tok::Kw(Kw::Func) => {
                    let f = self.func()?;
                    s.funcs.push(f);
                }
                t => {
                    let d = Self::describe(&t);
                    return Err(ScriptError::new(self.pos(), format!("expected 'func', 'var', 'const', 'signal' or 'extends' at the top of the script, found {d}"))
                        .with_hint("code that runs must be inside a function, e.g. func ready():"));
                }
            }
        }
        Ok(s)
    }

    fn signed_number(&mut self) -> R<f64> {
        let neg = self.eat_op("-");
        let v = match self.bump().tok {
            Tok::Int(v) => v as f64,
            Tok::Float(v) => v,
            t => return self.err(format!("expected a number, found {}", Self::describe(&t))),
        };
        Ok(if neg { -v } else { v })
    }

    fn type_name(&mut self) -> R<TypeName> {
        let pos = self.pos();
        if self.eat_kw(Kw::Null) {
            return Ok(TypeName { name: "void".into(), pos });
        }
        let (name, pos) = self.ident("a type name, like float or Vec3")?;
        Ok(TypeName { name, pos })
    }

    fn var_decl(&mut self) -> R<VarDecl> {
        let pos = self.pos();
        let is_const = self.is_kw(Kw::Const);
        self.bump();
        let (name, _) = self.ident(if is_const { "a constant name" } else { "a variable name" })?;
        let mut ty = None;
        let mut init = None;
        if self.eat_op(":=") {
            init = Some(self.expr()?);
        } else {
            if self.eat_op(":") {
                ty = Some(self.type_name()?);
            }
            if self.eat_op("=") {
                init = Some(self.expr()?);
            }
        }
        if is_const && init.is_none() {
            return Err(ScriptError::new(pos, format!("the constant '{name}' needs a value: const {name} := ...")));
        }
        Ok(VarDecl { name, ty, init, export: None, is_const, pos })
    }

    fn params(&mut self) -> R<Vec<Param>> {
        self.expect_op("(", "to start the parameter list")?;
        let mut v = Vec::new();
        while !self.is_op(")") {
            let (name, pos) = self.ident("a parameter name")?;
            let ty = if self.eat_op(":") { Some(self.type_name()?) } else { None };
            let default = if self.eat_op("=") { Some(self.expr()?) } else { None };
            v.push(Param { name, ty, default, pos });
            if !self.eat_op(",") {
                break;
            }
        }
        self.expect_op(")", "to close the parameter list")?;
        Ok(v)
    }

    fn func(&mut self) -> R<FuncDecl> {
        let pos = self.pos();
        self.bump();
        let (name, _) = self.ident("a function name")?;
        let params = self.params()?;
        let ret = if self.eat_op("->") { Some(self.type_name()?) } else { None };
        self.expect_op(":", "after the function header")?;
        let body = self.block()?;
        Ok(FuncDecl { name, params, ret, body, pos })
    }

    /// `NEWLINE INDENT stmt* DEDENT`, or a single statement on the same line.
    fn block(&mut self) -> R<Vec<Stmt>> {
        if self.peek() != &Tok::Newline {
            let s = self.stmt()?;
            return Ok(vec![s]);
        }
        self.bump();
        if self.peek() != &Tok::Indent {
            return self.err("expected an indented block on the next line").map_err(|e: ScriptError| e.with_hint("indent the lines that belong to this block, or write 'pass' for an empty one"));
        }
        self.bump();
        let mut out = Vec::new();
        while !matches!(self.peek(), Tok::Dedent | Tok::Eof) {
            if self.peek() == &Tok::Newline {
                self.bump();
                continue;
            }
            out.push(self.stmt()?);
        }
        self.eat_dedent();
        Ok(out)
    }

    fn eat_dedent(&mut self) {
        if self.peek() == &Tok::Dedent {
            self.bump();
        }
    }

    // ------------------------------------------------------------ statements

    fn stmt(&mut self) -> R<Stmt> {
        let pos = self.pos();
        let s = match self.peek().clone() {
            Tok::Kw(Kw::Var) | Tok::Kw(Kw::Const) => {
                let v = self.var_decl()?;
                self.end_line()?;
                Stmt::Var(v)
            }
            Tok::Kw(Kw::If) => {
                self.bump();
                let mut branches = Vec::new();
                let cond = self.expr()?;
                self.expect_op(":", "after the 'if' condition")?;
                branches.push((cond, self.block()?));
                let mut otherwise = None;
                loop {
                    if self.eat_kw(Kw::Elif) {
                        let c = self.expr()?;
                        self.expect_op(":", "after the 'elif' condition")?;
                        branches.push((c, self.block()?));
                    } else if self.eat_kw(Kw::Else) {
                        self.expect_op(":", "after 'else'")?;
                        otherwise = Some(self.block()?);
                        break;
                    } else {
                        break;
                    }
                }
                Stmt::If { branches, otherwise }
            }
            Tok::Kw(Kw::While) => {
                self.bump();
                let cond = self.expr()?;
                self.expect_op(":", "after the 'while' condition")?;
                Stmt::While { cond, body: self.block()? }
            }
            Tok::Kw(Kw::For) => {
                self.bump();
                let (var, _) = self.ident("a loop variable name")?;
                if !self.eat_kw(Kw::In) {
                    return self.err("expected 'in' after the loop variable: for i in range(10):");
                }
                let iter = self.expr()?;
                self.expect_op(":", "after the 'for' header")?;
                Stmt::For { var, iter, body: self.block()?, pos }
            }
            Tok::Kw(Kw::Match) => {
                self.bump();
                let value = self.expr()?;
                self.expect_op(":", "after the 'match' value")?;
                if !(self.peek() == &Tok::Newline && self.peek_at(1) == &Tok::Indent) {
                    return self.err("expected the match cases in an indented block");
                }
                self.bump();
                self.bump();
                let mut arms = Vec::new();
                while !matches!(self.peek(), Tok::Dedent | Tok::Eof) {
                    if self.peek() == &Tok::Newline {
                        self.bump();
                        continue;
                    }
                    let mut pats = Vec::new();
                    loop {
                        if matches!(self.peek(), Tok::Ident(n) if n == "_") {
                            self.bump();
                            pats.push(Pattern::Wildcard);
                        } else {
                            pats.push(Pattern::Value(self.expr()?));
                        }
                        if !self.eat_op(",") {
                            break;
                        }
                    }
                    self.expect_op(":", "after the match pattern")?;
                    arms.push((pats, self.block()?));
                }
                self.eat_dedent();
                Stmt::Match { value, arms, pos }
            }
            Tok::Kw(Kw::Return) => {
                self.bump();
                let v = if matches!(self.peek(), Tok::Newline | Tok::Dedent | Tok::Eof) { None } else { Some(self.expr()?) };
                self.end_line()?;
                Stmt::Return(v, pos)
            }
            Tok::Kw(Kw::Break) => {
                self.bump();
                self.end_line()?;
                Stmt::Break(pos)
            }
            Tok::Kw(Kw::Continue) => {
                self.bump();
                self.end_line()?;
                Stmt::Continue(pos)
            }
            Tok::Kw(Kw::Pass) => {
                self.bump();
                self.end_line()?;
                Stmt::Pass
            }
            Tok::Kw(Kw::Func) => return self.err("functions cannot be declared inside other functions"),
            _ => {
                let e = self.expr()?;
                let op = match self.peek() {
                    Tok::Op("=") => Some(None),
                    Tok::Op("+=") => Some(Some(BinOp::Add)),
                    Tok::Op("-=") => Some(Some(BinOp::Sub)),
                    Tok::Op("*=") => Some(Some(BinOp::Mul)),
                    Tok::Op("/=") => Some(Some(BinOp::Div)),
                    Tok::Op("%=") => Some(Some(BinOp::Rem)),
                    Tok::Op(":=") => return self.err("':=' declares a variable; write 'var name := value'"),
                    _ => None,
                };
                if let Some(op) = op {
                    let apos = self.pos();
                    self.bump();
                    if !matches!(e.kind, ExprKind::Name(_) | ExprKind::Member(..) | ExprKind::Index(..)) {
                        return Err(ScriptError::new(e.pos, "this cannot be assigned to; the left side must be a variable, property or element"));
                    }
                    let value = self.expr()?;
                    self.end_line()?;
                    Stmt::Assign { target: e, op, value, pos: apos }
                } else {
                    if let ExprKind::Binary(BinOp::Eq, l, _) = &e.kind {
                        if matches!(l.kind, ExprKind::Name(_) | ExprKind::Member(..) | ExprKind::Index(..)) {
                            return Err(ScriptError::new(e.pos, "'==' compares values and the result is not used").with_hint("use '=' to assign"));
                        }
                    }
                    self.end_line()?;
                    Stmt::Expr(e)
                }
            }
        };
        Ok(s)
    }

    // ------------------------------------------------------------ expressions

    pub fn expr(&mut self) -> R<Expr> {
        self.or()
    }

    fn or(&mut self) -> R<Expr> {
        let mut l = self.and()?;
        while self.is_kw(Kw::Or) {
            let pos = self.pos();
            self.bump();
            let r = self.and()?;
            l = Expr { kind: ExprKind::Or(Box::new(l), Box::new(r)), pos };
        }
        Ok(l)
    }

    fn and(&mut self) -> R<Expr> {
        let mut l = self.not()?;
        while self.is_kw(Kw::And) {
            let pos = self.pos();
            self.bump();
            let r = self.not()?;
            l = Expr { kind: ExprKind::And(Box::new(l), Box::new(r)), pos };
        }
        Ok(l)
    }

    fn not(&mut self) -> R<Expr> {
        if self.is_kw(Kw::Not) {
            let pos = self.pos();
            self.bump();
            let e = self.not()?;
            return Ok(Expr { kind: ExprKind::Unary(UnOp::Not, Box::new(e)), pos });
        }
        self.compare()
    }

    fn compare(&mut self) -> R<Expr> {
        let mut l = self.sum()?;
        loop {
            let op = match self.peek() {
                Tok::Op("==") => BinOp::Eq,
                Tok::Op("!=") => BinOp::Ne,
                Tok::Op("<") => BinOp::Lt,
                Tok::Op("<=") => BinOp::Le,
                Tok::Op(">") => BinOp::Gt,
                Tok::Op(">=") => BinOp::Ge,
                _ => return Ok(l),
            };
            let pos = self.pos();
            self.bump();
            let r = self.sum()?;
            l = Expr { kind: ExprKind::Binary(op, Box::new(l), Box::new(r)), pos };
        }
    }

    fn sum(&mut self) -> R<Expr> {
        let mut l = self.product()?;
        loop {
            let op = match self.peek() {
                Tok::Op("+") => BinOp::Add,
                Tok::Op("-") => BinOp::Sub,
                _ => return Ok(l),
            };
            let pos = self.pos();
            self.bump();
            let r = self.product()?;
            l = Expr { kind: ExprKind::Binary(op, Box::new(l), Box::new(r)), pos };
        }
    }

    fn product(&mut self) -> R<Expr> {
        let mut l = self.unary()?;
        loop {
            let op = match self.peek() {
                Tok::Op("*") => BinOp::Mul,
                Tok::Op("/") => BinOp::Div,
                Tok::Op("%") => BinOp::Rem,
                _ => return Ok(l),
            };
            let pos = self.pos();
            self.bump();
            let r = self.unary()?;
            l = Expr { kind: ExprKind::Binary(op, Box::new(l), Box::new(r)), pos };
        }
    }

    fn unary(&mut self) -> R<Expr> {
        let pos = self.pos();
        if self.eat_op("-") {
            let e = self.unary()?;
            return Ok(Expr { kind: ExprKind::Unary(UnOp::Neg, Box::new(e)), pos });
        }
        if self.eat_op("+") {
            return self.unary();
        }
        if self.eat_kw(Kw::Await) {
            let e = self.unary()?;
            return Ok(Expr { kind: ExprKind::Await(Box::new(e)), pos });
        }
        self.postfix()
    }

    fn postfix(&mut self) -> R<Expr> {
        let mut e = self.primary()?;
        loop {
            let pos = self.pos();
            if self.eat_op("(") {
                let args = self.list(")")?;
                e = Expr { kind: ExprKind::Call(Box::new(e), args), pos };
            } else if self.eat_op(".") {
                let (name, _) = self.ident("a property or method name after '.'")?;
                e = Expr { kind: ExprKind::Member(Box::new(e), name), pos };
            } else if self.eat_op("[") {
                let i = self.expr()?;
                self.expect_op("]", "to close the index")?;
                e = Expr { kind: ExprKind::Index(Box::new(e), Box::new(i)), pos };
            } else {
                return Ok(e);
            }
        }
    }

    fn list(&mut self, close: &str) -> R<Vec<Expr>> {
        let mut v = Vec::new();
        while !self.is_op(close) {
            v.push(self.expr()?);
            if !self.eat_op(",") {
                break;
            }
        }
        self.expect_op(close, "to close the list")?;
        Ok(v)
    }

    fn primary(&mut self) -> R<Expr> {
        let pos = self.pos();
        let t = self.bump().tok;
        let kind = match t {
            Tok::Int(v) => ExprKind::Int(v),
            Tok::Float(v) => ExprKind::Float(v),
            Tok::Str(s) => ExprKind::Str(s.into()),
            Tok::Kw(Kw::True) => ExprKind::Bool(true),
            Tok::Kw(Kw::False) => ExprKind::Bool(false),
            Tok::Kw(Kw::Null) => ExprKind::Null,
            Tok::Kw(Kw::SelfKw) => ExprKind::SelfRef,
            Tok::Ident(n) => ExprKind::Name(n),
            Tok::NodePath(p) => ExprKind::NodePath(p),
            Tok::Op("(") => {
                let e = self.expr()?;
                self.expect_op(")", "to close the parenthesis")?;
                return Ok(e);
            }
            Tok::Op("[") => ExprKind::Array(self.list("]")?),
            Tok::Op("{") => {
                let mut items = Vec::new();
                while !self.is_op("}") {
                    let k = self.expr()?;
                    self.expect_op(":", "between a dictionary key and its value")?;
                    let v = self.expr()?;
                    items.push((k, v));
                    if !self.eat_op(",") {
                        break;
                    }
                }
                self.expect_op("}", "to close the dictionary")?;
                ExprKind::Dict(items)
            }
            other => {
                self.i -= 1;
                return Err(ScriptError::new(pos, format!("expected a value, found {}", Self::describe(&other))));
            }
        };
        Ok(Expr { kind, pos })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_full_script() {
        let src = r#"
extends Node3D
signal hit(damage: int)
@export var speed: float = 2.0
@export_range(0, 10, 0.5) var jump := 4.0
const MAX := 3
var items = [1, 2, {"a": 1}]

func ready():
    print("hi", $Child/Sub.name)

func update(delta: float) -> void:
    rotation.y += speed * delta
    if a and not b or c == 2:
        pass
    elif x < 1:
        return
    else:
        for i in range(3):
            continue
    while true: break
    match state:
        0, 1:
            print("low")
        "x":
            pass
        _:
            await wait(0.5)
"#;
        let s = parse(src).unwrap();
        assert_eq!(s.extends.as_deref(), Some("Node3D"));
        assert_eq!(s.signals.len(), 1);
        assert_eq!(s.vars.len(), 4);
        assert_eq!(s.vars[0].export, Some(Export::Plain));
        assert_eq!(s.vars[1].export, Some(Export::Range { min: 0.0, max: 10.0, step: 0.5 }));
        assert!(s.vars[2].is_const);
        assert_eq!(s.funcs.len(), 2);
        assert_eq!(s.funcs[1].body.len(), 4);
    }

    #[test]
    fn errors_point_at_the_problem() {
        let e = parse("func f()\n    pass\n").unwrap_err();
        assert_eq!((e.pos.line, e.pos.col), (1, 9));
        assert!(e.message.contains("':'") && e.hint.is_some());
        let e = parse("print(1)\n").unwrap_err();
        assert!(e.hint.as_deref().unwrap_or("").contains("inside a function"));
        let e = parse("func f():\n    x == 1\n").unwrap_err();
        assert!(e.hint.as_deref() == Some("use '=' to assign") && e.pos.col == 7, "{e}");
        let e = parse("func f():\n    1 = x\n").unwrap_err();
        assert!(e.message.contains("cannot be assigned"));
        let e = parse("func f():\nreturn\n").unwrap_err();
        assert!(e.message.contains("indented block"));
        assert!(parse("@export func f(): pass").is_err());
    }
}
