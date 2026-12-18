//! Syntax tree of a Rail Script file.

use super::error::Pos;
use std::rc::Rc;

#[derive(Clone, Debug, Default)]
pub struct Script {
    pub extends: Option<String>,
    pub signals: Vec<SignalDecl>,
    /// `const` and `var` declarations, in file order.
    pub vars: Vec<VarDecl>,
    pub funcs: Vec<FuncDecl>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeName {
    pub name: String,
    pub pos: Pos,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Export {
    Plain,
    Range { min: f64, max: f64, step: f64 },
}

#[derive(Clone, Debug)]
pub struct VarDecl {
    pub name: String,
    pub ty: Option<TypeName>,
    pub init: Option<Expr>,
    pub export: Option<Export>,
    pub is_const: bool,
    pub pos: Pos,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub ty: Option<TypeName>,
    pub default: Option<Expr>,
    pub pos: Pos,
}

#[derive(Clone, Debug)]
pub struct SignalDecl {
    pub name: String,
    pub params: Vec<Param>,
    pub pos: Pos,
}

#[derive(Clone, Debug)]
pub struct FuncDecl {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<TypeName>,
    pub body: Vec<Stmt>,
    pub pos: Pos,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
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

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub pos: Pos,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Str(Rc<str>),
    Bool(bool),
    Null,
    Name(String),
    SelfRef,
    NodePath(String),
    Array(Vec<Expr>),
    Dict(Vec<(Expr, Expr)>),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Await(Box<Expr>),
}

#[derive(Clone, Debug)]
pub enum Pattern {
    Wildcard,
    Value(Expr),
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Var(VarDecl),
    Expr(Expr),
    Assign { target: Expr, op: Option<BinOp>, value: Expr, pos: Pos },
    If { branches: Vec<(Expr, Vec<Stmt>)>, otherwise: Option<Vec<Stmt>> },
    While { cond: Expr, body: Vec<Stmt> },
    For { var: String, iter: Expr, body: Vec<Stmt>, pos: Pos },
    Match { value: Expr, arms: Vec<(Vec<Pattern>, Vec<Stmt>)>, pos: Pos },
    Return(Option<Expr>, Pos),
    Break(Pos),
    Continue(Pos),
    Pass,
}
