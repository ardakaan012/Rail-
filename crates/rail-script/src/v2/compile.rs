//! Type checker + code generator: [`Script`] -> [`Program`] (bytecode).
//!
//! Types are checked while the code is generated: every expression gets a
//! static type ([`Ty`]), declared types are enforced, and unknown names,
//! properties and functions are reported with suggestions. Values whose type
//! is not known (`Variant`) are checked by the VM when the script runs.

use super::ast::*;
use super::error::{suggest, Pos, ScriptError};
use super::value::{Ty, Val};
use rail_math::{Vec2, Vec3};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Const(u32),
    Pop,
    Dup,
    Swap,
    LoadLocal(u16),
    StoreLocal(u16),
    LoadVar(u16),
    StoreVar(u16),
    SelfNode,
    /// Push a property of this script's node.
    GetSelfProp(u32),
    /// Pop a value and store it in a property of this script's node.
    SetSelfProp(u32),
    /// Pop an object, push its field.
    GetField(u32),
    /// Pop value, pop object; set the field; push the (updated) object.
    SetField(u32),
    GetIndex,
    /// Pop value, index, object; push the updated object.
    SetIndex,
    Bin(BinOp),
    Neg,
    Not,
    Jump(u32),
    JumpIfFalse(u32),
    /// Peek: jump if falsy, else pop (for `and`).
    JumpIfFalseKeep(u32),
    /// Peek: jump if truthy, else pop (for `or`).
    JumpIfTrueKeep(u32),
    CallFunc(u16, u8),
    CallBuiltin(u16, u8),
    /// Pop args, pop receiver, call a method on it.
    CallMethod(u32, u8),
    MakeArray(u16),
    MakeDict(u16),
    /// Node at a path (constant string), relative to this node.
    GetNode(u32),
    /// A signal of this node.
    SelfSignal(u32),
    /// Start iterating: pops the collection into `coll`, sets `idx` to 0.
    IterStart { coll: u16, idx: u16 },
    /// Next element into `var`, or jump to `end`.
    IterNext { coll: u16, idx: u16, var: u16, end: u32 },
    /// Counted loop step for `for i in range(..)`: if idx < to (or > for a
    /// negative step) then var = idx, idx += step, else jump.
    RangeNext { idx: u16, to: u16, step: u16, var: u16, end: u32 },
    Await,
    Return,
    ReturnNull,
}

#[derive(Clone, Debug)]
pub struct Func {
    pub name: String,
    pub arity: usize,
    /// Parameters with a default value, as constant indices (from the end).
    pub defaults: Vec<u32>,
    pub locals: usize,
    pub code: Vec<Op>,
    /// Source position of each op, for runtime errors.
    pub pos: Vec<Pos>,
    pub params: Vec<(String, Ty)>,
    pub ret: Ty,
}

#[derive(Clone, Debug)]
pub struct VarInfo {
    pub name: String,
    pub ty: Ty,
    pub export: Option<Export>,
    /// Constant initial value, when the compiler could fold it.
    pub default: Val,
    pub pos: Pos,
}

#[derive(Clone, Debug)]
pub struct SignalInfo {
    pub name: String,
    pub params: Vec<(String, Ty)>,
}

/// A compiled script.
#[derive(Clone, Debug, Default)]
pub struct Program {
    pub extends: Option<String>,
    pub funcs: Vec<Func>,
    pub consts: Vec<Val>,
    pub names: Vec<Rc<str>>,
    pub vars: Vec<VarInfo>,
    pub signals: Vec<SignalInfo>,
    /// Index of the function that sets the variables' initial values.
    pub init: usize,
}

impl Program {
    pub fn func(&self, name: &str) -> Option<usize> {
        self.funcs.iter().position(|f| f.name == name)
    }
    pub fn var(&self, name: &str) -> Option<usize> {
        self.vars.iter().position(|v| v.name == name)
    }
    pub fn exports(&self) -> impl Iterator<Item = &VarInfo> {
        self.vars.iter().filter(|v| v.export.is_some())
    }
}

// ------------------------------------------------------------------ tables

/// Global functions: (name, min args, max args, result type).
pub const BUILTINS: &[(&str, u8, u8, Ty)] = &[
    ("print", 0, 16, Ty::Void),
    ("range", 1, 3, Ty::Array),
    ("len", 1, 1, Ty::Int),
    ("str", 0, 16, Ty::Str),
    ("int", 1, 1, Ty::Int),
    ("float", 1, 1, Ty::Float),
    ("bool", 1, 1, Ty::Bool),
    ("abs", 1, 1, Ty::Any),
    ("sin", 1, 1, Ty::Float),
    ("cos", 1, 1, Ty::Float),
    ("tan", 1, 1, Ty::Float),
    ("atan2", 2, 2, Ty::Float),
    ("sqrt", 1, 1, Ty::Float),
    ("min", 2, 2, Ty::Any),
    ("max", 2, 2, Ty::Any),
    ("clamp", 3, 3, Ty::Any),
    ("lerp", 3, 3, Ty::Any),
    ("floor", 1, 1, Ty::Float),
    ("ceil", 1, 1, Ty::Float),
    ("round", 1, 1, Ty::Float),
    ("sign", 1, 1, Ty::Any),
    ("pow", 2, 2, Ty::Float),
    ("randf", 0, 0, Ty::Float),
    ("randi", 0, 0, Ty::Int),
    ("randf_range", 2, 2, Ty::Float),
    ("deg_to_rad", 1, 1, Ty::Float),
    ("rad_to_deg", 1, 1, Ty::Float),
    ("Vec2", 0, 2, Ty::Vec2),
    ("Vec3", 0, 3, Ty::Vec3),
    ("Color", 0, 4, Ty::Color),
    ("wait", 1, 1, Ty::Float),
    ("Input.is_action_pressed", 1, 1, Ty::Bool),
    ("Input.is_action_just_pressed", 1, 1, Ty::Bool),
    ("Input.is_action_just_released", 1, 1, Ty::Bool),
    ("Time.now", 0, 0, Ty::Float),
    ("typeof", 1, 1, Ty::Str),
];

/// Node methods: callable on this node directly (`queue_free()`) or on a
/// node value (`$Door.queue_free()`): (name, min, max, result).
pub const NODE_METHODS: &[(&str, u8, u8, Ty)] = &[
    ("get_node", 1, 1, Ty::Node),
    ("get_parent", 0, 0, Ty::Node),
    ("get_children", 0, 0, Ty::Array),
    ("queue_free", 0, 0, Ty::Void),
    ("emit", 1, 9, Ty::Void),
    ("connect", 3, 3, Ty::Void),
    ("add_to_group", 1, 1, Ty::Void),
    ("remove_from_group", 1, 1, Ty::Void),
    ("is_in_group", 1, 1, Ty::Bool),
    ("get_tree_group", 1, 1, Ty::Array),
    ("move_and_collide", 1, 1, Ty::Bool),
    ("raycast", 2, 2, Ty::Dict),
    ("spawn_scene", 1, 1, Ty::Void),
    ("change_scene", 1, 1, Ty::Void),
    ("play_sound", 1, 1, Ty::Void),
    ("play_animation", 1, 1, Ty::Void),
    ("look_at", 1, 1, Ty::Void),
];

/// Properties of a node: (name, type in 3D, type in 2D).
pub const NODE_PROPS: &[(&str, Ty, Ty)] = &[
    ("position", Ty::Vec3, Ty::Vec2),
    ("rotation", Ty::Vec3, Ty::Float),
    ("rotation_degrees", Ty::Vec3, Ty::Float),
    ("scale", Ty::Vec3, Ty::Vec2),
    ("global_position", Ty::Vec3, Ty::Vec2),
    ("visible", Ty::Bool, Ty::Bool),
    ("name", Ty::Str, Ty::Str),
    ("color", Ty::Color, Ty::Color),
];

/// Methods of built-in value types, for checks and autocomplete.
pub fn value_methods(t: Ty) -> &'static [(&'static str, Ty)] {
    match t {
        Ty::Vec2 | Ty::Vec3 => &[("length", Ty::Float), ("normalized", Ty::Any), ("dot", Ty::Float), ("cross", Ty::Vec3), ("lerp", Ty::Any), ("distance_to", Ty::Float), ("abs", Ty::Any)],
        Ty::Color => &[("lerp", Ty::Color), ("to_html", Ty::Str)],
        Ty::Array => &[("size", Ty::Int), ("append", Ty::Void), ("push_back", Ty::Void), ("pop_back", Ty::Any), ("has", Ty::Bool), ("clear", Ty::Void), ("erase", Ty::Void), ("insert", Ty::Void), ("is_empty", Ty::Bool), ("pick_random", Ty::Any)],
        Ty::Dict => &[("size", Ty::Int), ("has", Ty::Bool), ("keys", Ty::Array), ("values", Ty::Array), ("get", Ty::Any), ("erase", Ty::Void), ("is_empty", Ty::Bool), ("clear", Ty::Void)],
        Ty::Str => &[("length", Ty::Int), ("to_upper", Ty::Str), ("to_lower", Ty::Str), ("contains", Ty::Bool), ("split", Ty::Array), ("strip_edges", Ty::Str), ("begins_with", Ty::Bool), ("ends_with", Ty::Bool)],
        Ty::Signal => &[("emit", Ty::Void), ("connect", Ty::Void)],
        _ => &[],
    }
}

fn fields_of(t: Ty) -> &'static [(&'static str, Ty)] {
    match t {
        Ty::Vec2 => &[("x", Ty::Float), ("y", Ty::Float)],
        Ty::Vec3 => &[("x", Ty::Float), ("y", Ty::Float), ("z", Ty::Float)],
        Ty::Color => &[("r", Ty::Float), ("g", Ty::Float), ("b", Ty::Float), ("a", Ty::Float)],
        _ => &[],
    }
}

pub const LIFECYCLE: &[&str] = &["ready", "update", "physics_update", "input", "exit"];

// ------------------------------------------------------------------ compiler

struct Local {
    name: String,
    slot: u16,
    ty: Ty,
    depth: usize,
}

struct Loop {
    breaks: Vec<usize>,
    continues: Vec<usize>,
}

struct FnState {
    code: Vec<Op>,
    pos: Vec<Pos>,
    locals: Vec<Local>,
    max_locals: usize,
    depth: usize,
    loops: Vec<Loop>,
    ret: Ty,
}

pub struct Compiler<'s> {
    script: &'s Script,
    prog: Program,
    is_2d: bool,
    f: FnState,
}

type R<T> = Result<T, ScriptError>;

pub fn compile(script: &Script) -> R<Program> {
    let is_2d = matches!(script.extends.as_deref(), Some("Node2D" | "Sprite2D"));
    let mut c = Compiler { script, prog: Program { extends: script.extends.clone(), ..Default::default() }, is_2d, f: FnState::new(Ty::Void) };
    c.declare()?;
    c.compile_init()?;
    for (i, f) in script.funcs.iter().enumerate() {
        c.compile_func(i, f)?;
    }
    Ok(c.prog)
}

impl FnState {
    fn new(ret: Ty) -> FnState {
        FnState { code: Vec::new(), pos: Vec::new(), locals: Vec::new(), max_locals: 0, depth: 0, loops: Vec::new(), ret }
    }
}

fn err<T>(pos: Pos, msg: impl Into<String>) -> R<T> {
    Err(ScriptError::new(pos, msg))
}

fn type_of(t: &Option<TypeName>) -> R<Ty> {
    match t {
        None => Ok(Ty::Any),
        Some(t) => Ty::from_name(&t.name).ok_or_else(|| {
            let e = ScriptError::new(t.pos, format!("unknown type '{}'", t.name));
            match suggest(&t.name, Ty::NAMES.iter().copied()) {
                Some(h) => e.with_hint(h),
                None => e.with_hint(format!("known types: {}", Ty::NAMES.join(", "))),
            }
        }),
    }
}

impl<'s> Compiler<'s> {
    fn emit(&mut self, op: Op, pos: Pos) -> usize {
        self.f.code.push(op);
        self.f.pos.push(pos);
        self.f.code.len() - 1
    }
    fn here(&self) -> u32 {
        self.f.code.len() as u32
    }
    fn patch(&mut self, at: usize, target: u32) {
        self.f.code[at] = match self.f.code[at] {
            Op::Jump(_) => Op::Jump(target),
            Op::JumpIfFalse(_) => Op::JumpIfFalse(target),
            Op::JumpIfFalseKeep(_) => Op::JumpIfFalseKeep(target),
            Op::JumpIfTrueKeep(_) => Op::JumpIfTrueKeep(target),
            Op::IterNext { coll, idx, var, .. } => Op::IterNext { coll, idx, var, end: target },
            Op::RangeNext { idx, to, step, var, .. } => Op::RangeNext { idx, to, step, var, end: target },
            other => other,
        };
    }
    fn konst(&mut self, v: Val) -> u32 {
        // Reuse simple constants.
        if let Some(i) = self.prog.consts.iter().position(|c| match (c, &v) {
            (Val::Int(a), Val::Int(b)) => a == b,
            (Val::Float(a), Val::Float(b)) => a.to_bits() == b.to_bits(),
            (Val::Str(a), Val::Str(b)) => a == b,
            (Val::Bool(a), Val::Bool(b)) => a == b,
            (Val::Null, Val::Null) => true,
            _ => false,
        }) {
            return i as u32;
        }
        self.prog.consts.push(v);
        (self.prog.consts.len() - 1) as u32
    }
    fn name(&mut self, n: &str) -> u32 {
        if let Some(i) = self.prog.names.iter().position(|x| &**x == n) {
            return i as u32;
        }
        self.prog.names.push(n.into());
        (self.prog.names.len() - 1) as u32
    }

    // ---------------------------------------------------------- declarations

    fn declare(&mut self) -> R<()> {
        let mut seen: Vec<(&str, Pos)> = Vec::new();
        let check = |name: &'s str, pos: Pos, seen: &mut Vec<(&'s str, Pos)>| -> R<()> {
            if let Some((_, p)) = seen.iter().find(|(n, _)| *n == name) {
                return err(pos, format!("'{name}' is already declared on line {}", p.line));
            }
            if NODE_PROPS.iter().any(|(n, ..)| *n == name) {
                return err(pos, format!("'{name}' is a property of the node; choose another name"));
            }
            seen.push((name, pos));
            Ok(())
        };
        for s in &self.script.signals {
            check(&s.name, s.pos, &mut seen)?;
            let params = s.params.iter().map(|p| Ok((p.name.clone(), type_of(&p.ty)?))).collect::<R<Vec<_>>>()?;
            self.prog.signals.push(SignalInfo { name: s.name.clone(), params });
        }
        for v in &self.script.vars {
            check(&v.name, v.pos, &mut seen)?;
            let declared = type_of(&v.ty)?;
            let (default, init_ty) = match &v.init {
                Some(e) => match self.fold(e) {
                    Some(val) => {
                        let t = val.ty();
                        (val, t)
                    }
                    None => (Val::Null, Ty::Any),
                },
                None => (default_for(declared), declared),
            };
            let ty = if declared != Ty::Any { declared } else { init_ty };
            if declared != Ty::Any && init_ty != Ty::Any && !declared.accepts(init_ty) {
                return err(v.init.as_ref().map(|e| e.pos).unwrap_or(v.pos), format!("'{}' is declared as {} but its value is {}", v.name, declared.name(), init_ty.name()));
            }
            if v.export.is_some() {
                if v.is_const {
                    return err(v.pos, "a constant cannot be exported; use 'var'");
                }
                if ty == Ty::Any {
                    return Err(ScriptError::new(v.pos, format!("the exported variable '{}' needs a type", v.name)).with_hint(format!("write '@export var {}: float = ...' or give it a constant value", v.name)));
                }
                if let Some(Export::Range { .. }) = v.export {
                    if !ty.is_number() {
                        return err(v.pos, "@export_range only works for int or float variables");
                    }
                }
            }
            if v.is_const && v.init.as_ref().and_then(|e| self.fold(e)).is_none() {
                return err(v.pos, format!("the value of the constant '{}' must be known before the game runs (numbers, text, Vec3(..), ...)", v.name));
            }
            let default = match (ty, default) {
                (Ty::Float, Val::Int(i)) => Val::Float(i as f64),
                (_, d) => d,
            };
            self.prog.vars.push(VarInfo { name: v.name.clone(), ty, export: v.export.clone(), default, pos: v.pos });
        }
        for f in &self.script.funcs {
            check(&f.name, f.pos, &mut seen)?;
            let params = f.params.iter().map(|p| Ok((p.name.clone(), type_of(&p.ty)?))).collect::<R<Vec<_>>>()?;
            let ret = match &f.ret {
                None => Ty::Any,
                Some(t) => type_of(&Some(t.clone()))?,
            };
            self.prog.funcs.push(Func { name: f.name.clone(), arity: params.len(), defaults: Vec::new(), locals: 0, code: Vec::new(), pos: Vec::new(), params, ret });
        }
        Ok(())
    }

    fn compile_init(&mut self) -> R<()> {
        self.f = FnState::new(Ty::Void);
        for (i, v) in self.script.vars.iter().enumerate() {
            if v.is_const {
                continue;
            }
            match &v.init {
                Some(e) => {
                    let t = self.expr(e)?;
                    if self.prog.vars[i].ty == Ty::Float && t == Ty::Int {
                        let k = self.konst(Val::Float(0.0));
                        self.emit(Op::Const(k), e.pos);
                        self.emit(Op::Bin(BinOp::Add), e.pos);
                    }
                }
                None => {
                    let k = self.konst(self.prog.vars[i].default.clone());
                    self.emit(Op::Const(k), v.pos);
                }
            }
            self.emit(Op::StoreVar(i as u16), v.pos);
        }
        self.emit(Op::ReturnNull, Pos::default());
        let f = std::mem::replace(&mut self.f, FnState::new(Ty::Void));
        self.prog.init = self.prog.funcs.len();
        self.prog.funcs.push(Func { name: "<init>".into(), arity: 0, defaults: Vec::new(), locals: f.max_locals, code: f.code, pos: f.pos, params: Vec::new(), ret: Ty::Void });
        Ok(())
    }

    fn compile_func(&mut self, index: usize, f: &FuncDecl) -> R<()> {
        let ret = self.prog.funcs[index].ret;
        self.f = FnState::new(ret);
        let mut defaults = Vec::new();
        for (i, p) in f.params.iter().enumerate() {
            let ty = self.prog.funcs[index].params[i].1;
            if f.params[..i].iter().any(|q| q.name == p.name) {
                return err(p.pos, format!("the parameter '{}' appears twice", p.name));
            }
            self.add_local(&p.name, ty);
            if let Some(d) = &p.default {
                let v = self.fold(d).ok_or_else(|| ScriptError::new(d.pos, "a default value must be a constant"))?;
                defaults.push(self.konst(v));
            } else if !defaults.is_empty() {
                return err(p.pos, format!("'{}' needs a default value because the parameter before it has one", p.name));
            }
        }
        if f.name == "update" || f.name == "physics_update" {
            if f.params.len() != 1 {
                return Err(ScriptError::new(f.pos, format!("{}() takes one parameter, the time since the last frame", f.name)).with_hint(format!("write: func {}(delta):", f.name)));
            }
        } else if (f.name == "ready" || f.name == "exit") && !f.params.is_empty() {
            return err(f.pos, format!("{}() takes no parameters", f.name));
        }
        self.block(&f.body)?;
        self.emit(Op::ReturnNull, f.pos);
        let st = std::mem::replace(&mut self.f, FnState::new(Ty::Void));
        let func = &mut self.prog.funcs[index];
        func.locals = st.max_locals;
        func.code = st.code;
        func.pos = st.pos;
        func.defaults = defaults;
        Ok(())
    }

    fn add_local(&mut self, name: &str, ty: Ty) -> u16 {
        let slot = self.f.locals.len() as u16;
        self.f.locals.push(Local { name: name.to_string(), slot, ty, depth: self.f.depth });
        self.f.max_locals = self.f.max_locals.max(self.f.locals.len());
        slot
    }

    fn temp(&mut self) -> u16 {
        self.add_local("", Ty::Any)
    }

    fn scope<T>(&mut self, body: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        self.f.depth += 1;
        let r = body(self);
        let d = self.f.depth;
        self.f.locals.retain(|l| l.depth < d);
        self.f.depth -= 1;
        r
    }

    fn block(&mut self, body: &[Stmt]) -> R<()> {
        self.scope(|c| {
            for s in body {
                c.stmt(s)?;
            }
            Ok(())
        })
    }

    // ---------------------------------------------------------- constants

    /// Value of an expression that only uses constants (constant folding).
    fn fold(&self, e: &Expr) -> Option<Val> {
        Some(match &e.kind {
            ExprKind::Int(i) => Val::Int(*i),
            ExprKind::Float(f) => Val::Float(*f),
            ExprKind::Str(s) => Val::Str(s.clone()),
            ExprKind::Bool(b) => Val::Bool(*b),
            ExprKind::Null => Val::Null,
            ExprKind::Name(n) => {
                let v = self.script.vars.iter().find(|v| v.is_const && v.name == *n)?;
                return self.fold(v.init.as_ref()?);
            }
            ExprKind::Unary(UnOp::Neg, x) => match self.fold(x)? {
                Val::Int(i) => Val::Int(-i),
                Val::Float(f) => Val::Float(-f),
                Val::Vec3(v) => Val::Vec3(-v),
                _ => return None,
            },
            ExprKind::Unary(UnOp::Not, x) => Val::Bool(!self.fold(x)?.truthy()),
            ExprKind::Binary(op, a, b) => {
                let (a, b) = (self.fold(a)?, self.fold(b)?);
                super::vm::binary(*op, &a, &b).ok()?
            }
            ExprKind::Call(callee, args) => {
                let ExprKind::Name(n) = &callee.kind else { return None };
                let nums: Option<Vec<f32>> = args.iter().map(|a| self.fold(a).and_then(|v| v.as_f64()).map(|x| x as f32)).collect();
                let n2 = nums?;
                match (n.as_str(), n2.as_slice()) {
                    ("Vec2", []) => Val::Vec2(Vec2::ZERO),
                    ("Vec2", [x, y]) => Val::Vec2(Vec2::new(*x, *y)),
                    ("Vec3", []) => Val::Vec3(Vec3::ZERO),
                    ("Vec3", [x, y, z]) => Val::Vec3(Vec3::new(*x, *y, *z)),
                    ("Color", [r, g, b]) => Val::Color([*r, *g, *b, 1.0]),
                    ("Color", [r, g, b, a]) => Val::Color([*r, *g, *b, *a]),
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    // ---------------------------------------------------------- statements

    fn stmt(&mut self, s: &Stmt) -> R<()> {
        match s {
            Stmt::Pass => {}
            Stmt::Var(v) => {
                if self.f.locals.iter().any(|l| l.name == v.name && l.depth == self.f.depth) {
                    return err(v.pos, format!("'{}' is already declared in this block", v.name));
                }
                let declared = type_of(&v.ty)?;
                let t = match &v.init {
                    Some(e) => {
                        let t = self.expr(e)?;
                        if t == Ty::Void {
                            return err(e.pos, "this call returns nothing, so it cannot be stored");
                        }
                        if !declared.accepts(t) {
                            return err(e.pos, format!("'{}' is declared as {} but the value is {}", v.name, declared.name(), t.name()));
                        }
                        t
                    }
                    None => {
                        let k = self.konst(default_for(declared));
                        self.emit(Op::Const(k), v.pos);
                        declared
                    }
                };
                let ty = if declared != Ty::Any { declared } else { t };
                let slot = self.add_local(&v.name, ty);
                self.emit(Op::StoreLocal(slot), v.pos);
            }
            Stmt::Expr(e) => {
                let t = self.expr(e)?;
                let _ = t;
                self.emit(Op::Pop, e.pos);
            }
            Stmt::Assign { target, op, value, pos } => {
                let rhs = match op {
                    Some(op) => Expr { kind: ExprKind::Binary(*op, Box::new(target.clone()), Box::new(value.clone())), pos: *pos },
                    None => value.clone(),
                };
                self.assign(target, &rhs)?;
            }
            Stmt::If { branches, otherwise } => {
                let mut ends = Vec::new();
                for (cond, body) in branches {
                    self.expr(cond)?;
                    let j = self.emit(Op::JumpIfFalse(0), cond.pos);
                    self.block(body)?;
                    ends.push(self.emit(Op::Jump(0), cond.pos));
                    let h = self.here();
                    self.patch(j, h);
                }
                if let Some(b) = otherwise {
                    self.block(b)?;
                }
                let h = self.here();
                for e in ends {
                    self.patch(e, h);
                }
            }
            Stmt::While { cond, body } => {
                let start = self.here();
                self.expr(cond)?;
                let j = self.emit(Op::JumpIfFalse(0), cond.pos);
                self.f.loops.push(Loop { breaks: Vec::new(), continues: Vec::new() });
                self.block(body)?;
                self.emit(Op::Jump(start), cond.pos);
                let end = self.here();
                self.patch(j, end);
                self.close_loop(start, end);
            }
            Stmt::For { var, iter, body, pos } => self.for_loop(var, iter, body, *pos)?,
            Stmt::Match { value, arms, pos } => {
                self.scope(|c| {
                    c.expr(value)?;
                    let subject = c.temp();
                    c.emit(Op::StoreLocal(subject), *pos);
                    let mut ends = Vec::new();
                    for (pats, body) in arms {
                        let mut to_body = Vec::new();
                        let mut wildcard = false;
                        for p in pats {
                            match p {
                                Pattern::Wildcard => wildcard = true,
                                Pattern::Value(e) => {
                                    c.emit(Op::LoadLocal(subject), e.pos);
                                    c.expr(e)?;
                                    c.emit(Op::Bin(BinOp::Eq), e.pos);
                                    to_body.push(c.emit(Op::JumpIfTrueKeep(0), e.pos));
                                    // JumpIfTrueKeep pops when false.
                                }
                            }
                        }
                        let next = if wildcard { None } else { Some(c.emit(Op::Jump(0), *pos)) };
                        let body_at = c.here();
                        for j in &to_body {
                            c.patch(*j, body_at);
                        }
                        if !to_body.is_empty() {
                            // Arrived here through JumpIfTrueKeep: drop the `true`.
                            // Arrivals from a wildcard have nothing to drop, so
                            // patterns with a wildcard skip the jumps above.
                            if wildcard {
                                return err(*pos, "a match case cannot mix '_' with other patterns");
                            }
                            c.emit(Op::Pop, *pos);
                        }
                        c.block(body)?;
                        ends.push(c.emit(Op::Jump(0), *pos));
                        if let Some(n) = next {
                            let h = c.here();
                            c.patch(n, h);
                        }
                    }
                    let h = c.here();
                    for e in ends {
                        c.patch(e, h);
                    }
                    Ok(())
                })?;
            }
            Stmt::Return(v, pos) => {
                match v {
                    Some(e) => {
                        let t = self.expr(e)?;
                        if self.f.ret == Ty::Void {
                            return err(e.pos, "this function is declared '-> void' and cannot return a value");
                        }
                        if !self.f.ret.accepts(t) {
                            return err(e.pos, format!("this function returns {} but the value is {}", self.f.ret.name(), t.name()));
                        }
                        self.emit(Op::Return, *pos);
                    }
                    None => {
                        self.emit(Op::ReturnNull, *pos);
                    }
                };
            }
            Stmt::Break(pos) => {
                let j = self.emit(Op::Jump(0), *pos);
                match self.f.loops.last_mut() {
                    Some(l) => l.breaks.push(j),
                    None => return err(*pos, "'break' can only be used inside a loop"),
                }
            }
            Stmt::Continue(pos) => {
                let j = self.emit(Op::Jump(0), *pos);
                match self.f.loops.last_mut() {
                    Some(l) => l.continues.push(j),
                    None => return err(*pos, "'continue' can only be used inside a loop"),
                }
            }
        }
        Ok(())
    }

    fn close_loop(&mut self, cont: u32, end: u32) {
        let l = self.f.loops.pop().expect("loop pushed");
        for b in l.breaks {
            self.patch(b, end);
        }
        for c in l.continues {
            self.patch(c, cont);
        }
    }

    fn for_loop(&mut self, var: &str, iter: &Expr, body: &[Stmt], pos: Pos) -> R<()> {
        self.scope(|c| {
            // `for i in range(..)`: a counted loop, no array is made.
            if let ExprKind::Call(callee, args) = &iter.kind {
                if matches!(&callee.kind, ExprKind::Name(n) if n == "range") && (1..=3).contains(&args.len()) {
                    let (idx, to, step) = (c.temp(), c.temp(), c.temp());
                    let zero = c.konst(Val::Int(0));
                    let one = c.konst(Val::Int(1));
                    let (from_e, to_e, step_e) = match args.len() {
                        1 => (None, &args[0], None),
                        2 => (Some(&args[0]), &args[1], None),
                        _ => (Some(&args[0]), &args[1], Some(&args[2])),
                    };
                    match from_e {
                        Some(e) => {
                            c.num_expr(e)?;
                        }
                        None => {
                            c.emit(Op::Const(zero), pos);
                        }
                    }
                    c.emit(Op::StoreLocal(idx), pos);
                    c.num_expr(to_e)?;
                    c.emit(Op::StoreLocal(to), pos);
                    match step_e {
                        Some(e) => {
                            if c.fold(e).and_then(|v| v.as_f64()) == Some(0.0) {
                                return err(e.pos, "the step of range() cannot be 0");
                            }
                            c.num_expr(e)?;
                        }
                        None => {
                            c.emit(Op::Const(one), pos);
                        }
                    }
                    c.emit(Op::StoreLocal(step), pos);
                    let v = c.add_local(var, Ty::Int);
                    let start = c.here();
                    let next = c.emit(Op::RangeNext { idx, to, step, var: v, end: 0 }, pos);
                    c.f.loops.push(Loop { breaks: Vec::new(), continues: Vec::new() });
                    c.block(body)?;
                    c.emit(Op::Jump(start), pos);
                    let end = c.here();
                    c.patch(next, end);
                    c.close_loop(start, end);
                    return Ok(());
                }
            }
            let t = c.expr(iter)?;
            if !matches!(t, Ty::Array | Ty::Dict | Ty::Str | Ty::Int | Ty::Any) {
                return err(iter.pos, format!("cannot loop over a {}", t.name()));
            }
            let (coll, idx) = (c.temp(), c.temp());
            c.emit(Op::IterStart { coll, idx }, pos);
            let elem_ty = match t {
                Ty::Str => Ty::Str,
                Ty::Int => Ty::Int,
                _ => Ty::Any,
            };
            let v = c.add_local(var, elem_ty);
            let start = c.here();
            let next = c.emit(Op::IterNext { coll, idx, var: v, end: 0 }, pos);
            c.f.loops.push(Loop { breaks: Vec::new(), continues: Vec::new() });
            c.block(body)?;
            c.emit(Op::Jump(start), pos);
            let end = c.here();
            c.patch(next, end);
            c.close_loop(start, end);
            Ok(())
        })
    }

    fn num_expr(&mut self, e: &Expr) -> R<()> {
        let t = self.expr(e)?;
        if !matches!(t, Ty::Int | Ty::Float | Ty::Any) {
            return err(e.pos, format!("expected a number, but this is {}", t.name()));
        }
        Ok(())
    }

    // ---------------------------------------------------------- assignment

    fn assign(&mut self, target: &Expr, value: &Expr) -> R<()> {
        match &target.kind {
            ExprKind::Name(n) => {
                let t = self.expr(value)?;
                self.store_name(n, t, target.pos, value.pos)
            }
            ExprKind::Member(obj, field) => {
                let ot = self.expr(obj)?;
                let ft = self.field_type(ot, field, target.pos)?;
                let vt = self.expr(value)?;
                if !ft.accepts(vt) {
                    return err(value.pos, format!("'{field}' is {} but the value is {}", ft.name(), vt.name()));
                }
                let k = self.name(field);
                self.emit(Op::SetField(k), target.pos);
                self.write_back(obj, ot)
            }
            ExprKind::Index(obj, i) => {
                let ot = self.expr(obj)?;
                if !matches!(ot, Ty::Array | Ty::Dict | Ty::Any) {
                    return err(obj.pos, format!("a {} cannot be indexed with [ ]", ot.name()));
                }
                self.expr(i)?;
                self.expr(value)?;
                self.emit(Op::SetIndex, target.pos);
                self.write_back(obj, ot)
            }
            _ => err(target.pos, "this cannot be assigned to"),
        }
    }

    /// The updated object is on the stack: store it back where it came from
    /// (values like Vec3 are copies), or drop it (nodes are changed in place).
    fn write_back(&mut self, obj: &Expr, ot: Ty) -> R<()> {
        match &obj.kind {
            ExprKind::Name(n) if !matches!(ot, Ty::Node | Ty::Array | Ty::Dict) => {
                if self.lookup_local(n).is_some() || self.prog.var(n).is_some() || NODE_PROPS.iter().any(|(p, ..)| p == n) {
                    return self.store_name(n, ot, obj.pos, obj.pos);
                }
                self.emit(Op::Pop, obj.pos);
                Ok(())
            }
            ExprKind::Member(o2, f2) if !matches!(ot, Ty::Node | Ty::Array | Ty::Dict) => {
                let t2 = self.expr(o2)?;
                self.emit(Op::Swap, obj.pos);
                let k = self.name(f2);
                self.emit(Op::SetField(k), obj.pos);
                self.write_back(o2, t2)
            }
            _ => {
                self.emit(Op::Pop, obj.pos);
                Ok(())
            }
        }
    }

    fn lookup_local(&self, n: &str) -> Option<(u16, Ty)> {
        self.f.locals.iter().rev().find(|l| l.name == n).map(|l| (l.slot, l.ty))
    }

    fn store_name(&mut self, n: &str, t: Ty, pos: Pos, vpos: Pos) -> R<()> {
        if t == Ty::Void {
            return err(vpos, "this call returns nothing, so it cannot be stored");
        }
        if let Some((slot, lt)) = self.lookup_local(n) {
            if !lt.accepts(t) {
                return err(vpos, format!("'{n}' is {} but the value is {}", lt.name(), t.name()));
            }
            self.emit(Op::StoreLocal(slot), pos);
            return Ok(());
        }
        if let Some(i) = self.prog.var(n) {
            let vt = self.prog.vars[i].ty;
            if self.script.vars.iter().any(|v| v.name == n && v.is_const) {
                return err(pos, format!("'{n}' is a constant and cannot change"));
            }
            if !vt.accepts(t) {
                return err(vpos, format!("'{n}' is {} but the value is {}", vt.name(), t.name()));
            }
            self.emit(Op::StoreVar(i as u16), pos);
            return Ok(());
        }
        if let Some((_, t3, t2)) = NODE_PROPS.iter().find(|(p, ..)| *p == n) {
            let pt = if self.is_2d { *t2 } else { *t3 };
            if self.script.extends.is_some() && !pt.accepts(t) && !(pt.is_number() && t.is_number()) {
                return err(vpos, format!("'{n}' is {} but the value is {}", pt.name(), t.name()));
            }
            if n == "global_position" {
                return err(pos, "'global_position' can only be read; set 'position' instead");
            }
            let k = self.name(n);
            self.emit(Op::SetSelfProp(k), pos);
            return Ok(());
        }
        Err(self.unknown(n, pos))
    }

    fn unknown(&self, n: &str, pos: Pos) -> ScriptError {
        let mut cands: Vec<&str> = self.f.locals.iter().map(|l| l.name.as_str()).collect();
        cands.extend(self.prog.vars.iter().map(|v| v.name.as_str()));
        cands.extend(self.prog.funcs.iter().map(|f| f.name.as_str()));
        cands.extend(self.prog.signals.iter().map(|s| s.name.as_str()));
        cands.extend(NODE_PROPS.iter().map(|p| p.0));
        cands.extend(BUILTINS.iter().map(|b| b.0).filter(|b| !b.contains('.')));
        cands.extend(NODE_METHODS.iter().map(|b| b.0));
        cands.extend(["Input", "Time", "delta"]);
        let e = ScriptError::new(pos, format!("unknown name '{n}'"));
        match suggest(n, cands) {
            Some(h) => e.with_hint(h),
            None => e,
        }
    }

    fn field_type(&self, ot: Ty, field: &str, pos: Pos) -> R<Ty> {
        match ot {
            Ty::Any | Ty::Dict => Ok(Ty::Any),
            Ty::Node => Ok(NODE_PROPS.iter().find(|(p, ..)| *p == field).map(|(_, t, _)| *t).map(|_| Ty::Any).unwrap_or(Ty::Any)),
            Ty::Vec2 | Ty::Vec3 | Ty::Color => match fields_of(ot).iter().find(|(f, _)| *f == field) {
                Some((_, t)) => Ok(*t),
                None => {
                    let e = ScriptError::new(pos, format!("{} has no property '{field}'", ot.name()));
                    Err(match suggest(field, fields_of(ot).iter().map(|f| f.0)) {
                        Some(h) => e.with_hint(h),
                        None => e.with_hint(format!("its properties are: {}", fields_of(ot).iter().map(|f| f.0).collect::<Vec<_>>().join(", "))),
                    })
                }
            },
            other => err(pos, format!("a {} has no property '{field}'", other.name())),
        }
    }

    // ---------------------------------------------------------- expressions

    fn expr(&mut self, e: &Expr) -> R<Ty> {
        if let Some(v) = self.fold(e) {
            if !matches!(e.kind, ExprKind::Name(_)) || matches!(v, Val::Int(_) | Val::Float(_) | Val::Str(_) | Val::Bool(_) | Val::Vec2(_) | Val::Vec3(_) | Val::Color(_)) {
                let t = v.ty();
                let k = self.konst(v);
                self.emit(Op::Const(k), e.pos);
                return Ok(t);
            }
        }
        Ok(match &e.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bool(_) | ExprKind::Null => unreachable!("folded above"),
            ExprKind::SelfRef => {
                self.emit(Op::SelfNode, e.pos);
                Ty::Node
            }
            ExprKind::NodePath(p) => {
                let k = self.konst(Val::str(p));
                self.emit(Op::GetNode(k), e.pos);
                Ty::Node
            }
            ExprKind::Name(n) => self.load_name(n, e.pos)?,
            ExprKind::Array(items) => {
                for i in items {
                    self.expr(i)?;
                }
                self.emit(Op::MakeArray(items.len() as u16), e.pos);
                Ty::Array
            }
            ExprKind::Dict(items) => {
                for (k, v) in items {
                    self.expr(k)?;
                    self.expr(v)?;
                }
                self.emit(Op::MakeDict(items.len() as u16), e.pos);
                Ty::Dict
            }
            ExprKind::Unary(op, x) => {
                let t = self.expr(x)?;
                match op {
                    UnOp::Neg => {
                        if !matches!(t, Ty::Int | Ty::Float | Ty::Vec2 | Ty::Vec3 | Ty::Any) {
                            return err(e.pos, format!("cannot negate a {}", t.name()));
                        }
                        self.emit(Op::Neg, e.pos);
                        t
                    }
                    UnOp::Not => {
                        self.emit(Op::Not, e.pos);
                        Ty::Bool
                    }
                }
            }
            ExprKind::Binary(op, a, b) => {
                let ta = self.expr(a)?;
                let tb = self.expr(b)?;
                let t = binary_type(*op, ta, tb).ok_or_else(|| {
                    let mut er = ScriptError::new(e.pos, format!("cannot use '{}' with {} and {}", op.symbol(), ta.name(), tb.name()));
                    if *op == BinOp::Add && (ta == Ty::Str || tb == Ty::Str) {
                        er = er.with_hint("turn the other value into text with str(...)");
                    }
                    er
                })?;
                self.emit(Op::Bin(*op), e.pos);
                t
            }
            ExprKind::And(a, b) | ExprKind::Or(a, b) => {
                self.expr(a)?;
                let j = if matches!(e.kind, ExprKind::And(..)) { self.emit(Op::JumpIfFalseKeep(0), e.pos) } else { self.emit(Op::JumpIfTrueKeep(0), e.pos) };
                self.expr(b)?;
                let h = self.here();
                self.patch(j, h);
                Ty::Any
            }
            ExprKind::Member(obj, field) => {
                // Static "classes".
                if let ExprKind::Name(c) = &obj.kind {
                    if (c == "Input" || c == "Time") && self.lookup_local(c).is_none() {
                        return err(e.pos, format!("{c}.{field} must be called, like {c}.{field}(...)"));
                    }
                    if self.lookup_local(c).is_none() && self.prog.var(c).is_none() && !NODE_PROPS.iter().any(|p| p.0 == c) && self.prog.signals.iter().any(|s| s.name == *c) {
                        return err(e.pos, format!("'{c}' is a signal; use {c}.emit(...) or await {c}"));
                    }
                }
                let ot = self.expr(obj)?;
                let ft = self.field_type(ot, field, e.pos)?;
                let k = self.name(field);
                self.emit(Op::GetField(k), e.pos);
                ft
            }
            ExprKind::Index(obj, i) => {
                let ot = self.expr(obj)?;
                if !matches!(ot, Ty::Array | Ty::Dict | Ty::Str | Ty::Any) {
                    return err(obj.pos, format!("a {} cannot be indexed with [ ]", ot.name()));
                }
                let it = self.expr(i)?;
                if matches!(ot, Ty::Array | Ty::Str) && !matches!(it, Ty::Int | Ty::Any) {
                    return err(i.pos, format!("the index must be an int, not {}", it.name()));
                }
                self.emit(Op::GetIndex, e.pos);
                if ot == Ty::Str {
                    Ty::Str
                } else {
                    Ty::Any
                }
            }
            ExprKind::Await(x) => {
                let t = self.expr(x)?;
                if !matches!(t, Ty::Float | Ty::Int | Ty::Signal | Ty::Any) {
                    return Err(ScriptError::new(x.pos, format!("cannot await a {}", t.name())).with_hint("await wait(seconds) or await a signal"));
                }
                self.emit(Op::Await, e.pos);
                Ty::Any
            }
            ExprKind::Call(callee, args) => self.call(callee, args, e.pos)?,
        })
    }

    fn load_name(&mut self, n: &str, pos: Pos) -> R<Ty> {
        if let Some((slot, t)) = self.lookup_local(n) {
            self.emit(Op::LoadLocal(slot), pos);
            return Ok(t);
        }
        if let Some(i) = self.prog.var(n) {
            let t = self.prog.vars[i].ty;
            self.emit(Op::LoadVar(i as u16), pos);
            return Ok(t);
        }
        if let Some((_, t3, t2)) = NODE_PROPS.iter().find(|(p, ..)| *p == n) {
            let k = self.name(n);
            self.emit(Op::GetSelfProp(k), pos);
            return Ok(if self.script.extends.is_none() && n != "visible" && n != "name" {
                Ty::Any
            } else if self.is_2d {
                *t2
            } else {
                *t3
            });
        }
        if self.prog.signals.iter().any(|s| s.name == n) {
            let k = self.name(n);
            self.emit(Op::SelfSignal(k), pos);
            return Ok(Ty::Signal);
        }
        if self.prog.func(n).is_some() || BUILTINS.iter().any(|b| b.0 == n) || NODE_METHODS.iter().any(|b| b.0 == n) {
            return Err(ScriptError::new(pos, format!("'{n}' is a function; call it with ( )")).with_hint(format!("write {n}(...)")));
        }
        Err(self.unknown(n, pos))
    }

    fn args(&mut self, args: &[Expr]) -> R<Vec<Ty>> {
        args.iter().map(|a| self.expr(a)).collect()
    }

    fn call(&mut self, callee: &Expr, args: &[Expr], pos: Pos) -> R<Ty> {
        match &callee.kind {
            ExprKind::Name(n) => {
                if let Some(fi) = self.prog.func(n) {
                    let f = &self.prog.funcs[fi];
                    let (arity, ret) = (f.arity, f.ret);
                    let optional = self.script.funcs.iter().find(|f| f.name == *n).map(|f| f.params.iter().filter(|p| p.default.is_some()).count()).unwrap_or(0);
                    if args.len() > arity || args.len() + optional < arity {
                        return err(pos, format!("{n}() takes {} argument{}, but {} were given", arity, if arity == 1 { "" } else { "s" }, args.len()));
                    }
                    let tys = self.args(args)?;
                    let params = self.prog.funcs[fi].params.clone();
                    for (i, t) in tys.iter().enumerate() {
                        if !params[i].1.accepts(*t) {
                            return err(args[i].pos, format!("argument '{}' of {n}() is {} but the value is {}", params[i].0, params[i].1.name(), t.name()));
                        }
                    }
                    self.emit(Op::CallFunc(fi as u16, args.len() as u8), pos);
                    return Ok(if ret == Ty::Any { Ty::Any } else { ret });
                }
                if let Some(bi) = BUILTINS.iter().position(|b| b.0 == n) {
                    let (_, lo, hi, ret) = BUILTINS[bi];
                    check_count(n, args.len(), lo, hi, pos)?;
                    let tys = self.args(args)?;
                    if n == "Vec3" || n == "Vec2" || n == "Color" {
                        for (i, t) in tys.iter().enumerate() {
                            if !matches!(t, Ty::Int | Ty::Float | Ty::Any) {
                                return err(args[i].pos, format!("{n}() takes numbers, but this is {}", tys[i].name()));
                            }
                        }
                    }
                    self.emit(Op::CallBuiltin(bi as u16, args.len() as u8), pos);
                    return Ok(match (n.as_str(), tys.first()) {
                        ("abs" | "sign" | "min" | "max" | "clamp" | "lerp", Some(t)) if *t != Ty::Any => *t,
                        _ => ret,
                    });
                }
                if let Some((_, lo, hi, ret)) = NODE_METHODS.iter().find(|m| m.0 == n) {
                    check_count(n, args.len(), *lo, *hi, pos)?;
                    self.emit(Op::SelfNode, pos);
                    self.args(args)?;
                    let k = self.name(n);
                    self.emit(Op::CallMethod(k, args.len() as u8), pos);
                    return Ok(*ret);
                }
                if self.lookup_local(n).is_some() || self.prog.var(n).is_some() {
                    return err(pos, format!("'{n}' is a variable, not a function"));
                }
                let mut e = self.unknown(n, callee.pos);
                if e.hint.is_none() {
                    e.message = format!("unknown function '{n}'");
                }
                Err(e)
            }
            ExprKind::Member(obj, m) => {
                if let ExprKind::Name(c) = &obj.kind {
                    if (c == "Input" || c == "Time") && self.lookup_local(c).is_none() {
                        let full = format!("{c}.{m}");
                        let Some(bi) = BUILTINS.iter().position(|b| b.0 == full) else {
                            let opts = BUILTINS.iter().filter_map(|b| b.0.strip_prefix(&format!("{c}.")).map(|s| s.to_string())).collect::<Vec<_>>();
                            let e = ScriptError::new(callee.pos, format!("{c} has no function '{m}'"));
                            return Err(match suggest(m, opts.iter().map(|s| s.as_str())) {
                                Some(h) => e.with_hint(h),
                                None => e.with_hint(format!("{c} has: {}", opts.join(", "))),
                            });
                        };
                        let (_, lo, hi, ret) = BUILTINS[bi];
                        check_count(&full, args.len(), lo, hi, pos)?;
                        let tys = self.args(args)?;
                        if c == "Input" && !matches!(tys[0], Ty::Str | Ty::Any) {
                            return err(args[0].pos, "the action name must be text, like \"jump\"");
                        }
                        self.emit(Op::CallBuiltin(bi as u16, args.len() as u8), pos);
                        return Ok(ret);
                    }
                }
                let ot = self.expr(obj)?;
                let ret = match ot {
                    Ty::Node => match NODE_METHODS.iter().find(|x| x.0 == m) {
                        Some((_, lo, hi, r)) => {
                            check_count(m, args.len(), *lo, *hi, pos)?;
                            *r
                        }
                        None => {
                            let e = ScriptError::new(callee.pos, format!("a node has no function '{m}'"));
                            return Err(match suggest(m, NODE_METHODS.iter().map(|x| x.0)) {
                                Some(h) => e.with_hint(h),
                                None => e,
                            });
                        }
                    },
                    Ty::Any => Ty::Any,
                    t => match value_methods(t).iter().find(|x| x.0 == m) {
                        Some((_, r)) => {
                            if *r == Ty::Any && matches!(t, Ty::Vec2 | Ty::Vec3) && (m == "normalized" || m == "lerp" || m == "abs") {
                                t
                            } else {
                                *r
                            }
                        }
                        None => {
                            let e = ScriptError::new(callee.pos, format!("{} has no function '{m}'", t.name()));
                            return Err(match suggest(m, value_methods(t).iter().map(|x| x.0)) {
                                Some(h) => e.with_hint(h),
                                None => e,
                            });
                        }
                    },
                };
                self.args(args)?;
                let k = self.name(m);
                self.emit(Op::CallMethod(k, args.len() as u8), pos);
                Ok(ret)
            }
            _ => err(pos, "this cannot be called"),
        }
    }
}

fn check_count(n: &str, got: usize, lo: u8, hi: u8, pos: Pos) -> R<()> {
    if got < lo as usize || got > hi as usize {
        let want = if lo == hi { format!("{lo}") } else if hi >= 9 { format!("at least {lo}") } else { format!("{lo} to {hi}") };
        return err(pos, format!("{n}() takes {want} argument{}, but {got} were given", if hi == 1 && lo == 1 { "" } else { "s" }));
    }
    Ok(())
}

pub fn default_for(t: Ty) -> Val {
    match t {
        Ty::Int => Val::Int(0),
        Ty::Float => Val::Float(0.0),
        Ty::Bool => Val::Bool(false),
        Ty::Str | Ty::NodePath => Val::str(""),
        Ty::Vec2 => Val::Vec2(Vec2::ZERO),
        Ty::Vec3 => Val::Vec3(Vec3::ZERO),
        Ty::Color => Val::Color([1.0, 1.0, 1.0, 1.0]),
        _ => Val::Null,
    }
}

/// Result type of `a op b`, or None when the types do not fit.
pub fn binary_type(op: BinOp, a: Ty, b: Ty) -> Option<Ty> {
    use Ty::*;
    if matches!(op, BinOp::Eq | BinOp::Ne) {
        return Some(Bool);
    }
    if matches!(op, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) {
        return match (a, b) {
            (Any, _) | (_, Any) => Some(Bool),
            (x, y) if x.is_number() && y.is_number() => Some(Bool),
            (Str, Str) => Some(Bool),
            _ => None,
        };
    }
    match (a, b) {
        (Any, _) | (_, Any) => Some(Any),
        (Int, Int) => Some(Int),
        (x, y) if x.is_number() && y.is_number() => Some(Float),
        (Str, Str) if op == BinOp::Add => Some(Str),
        (Str, _) if op == BinOp::Rem => Some(Str),
        (Array, Array) if op == BinOp::Add => Some(Array),
        (v @ (Vec2 | Vec3 | Color), w) if v == w && op != BinOp::Rem => Some(v),
        (v @ (Vec2 | Vec3 | Color), n) if n.is_number() && matches!(op, BinOp::Mul | BinOp::Div) => Some(v),
        (n, v @ (Vec2 | Vec3 | Color)) if n.is_number() && op == BinOp::Mul => Some(v),
        _ => None,
    }
}
