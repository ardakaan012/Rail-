//! Rail Script v2: a small GDScript-like language in safe Rust.
//!
//! Pipeline: [`lexer`] -> [`parser`] (AST in [`ast`]) -> [`compile`]
//! (type checker + bytecode) -> [`vm`]. See docs/RAIL_SCRIPT_V2.md.

pub mod api;
pub mod ast;
pub mod compile;
pub mod error;
pub mod lexer;
pub mod parser;
pub mod value;
pub mod vm;

#[cfg(test)]
mod tests;

pub use compile::{Program, VarInfo};
pub use error::{Pos, ScriptError};
pub use value::{Ty, Val};
pub use vm::{Api, Fiber, Outcome, Wait};

use std::rc::Rc;

/// Parse, check and compile a script.
pub fn compile_source(src: &str) -> Result<Program, ScriptError> {
    let script = parser::parse(src)?;
    compile::compile(&script)
}

/// Is `src` written in this language (and not the older brace syntax)?
pub fn is_v2(src: &str) -> bool {
    let mut saw_fn = false;
    for line in src.lines() {
        let t = line.trim_start();
        if t.starts_with("func ") || t.starts_with("extends ") || t.starts_with('@') || t.starts_with("signal ") {
            return true;
        }
        if t.starts_with("fn ") {
            saw_fn = true;
        }
    }
    !saw_fn
}

/// `#RRGGBB` / `#RRGGBBAA` -> color channels 0..=1.
pub fn parse_hex_color(s: &str) -> Option<[f32; 4]> {
    let h = s.trim().trim_start_matches('#');
    let b = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok().map(|v| v as f32 / 255.0);
    match h.len() {
        6 => Some([b(0)?, b(2)?, b(4)?, 1.0]),
        8 => Some([b(0)?, b(2)?, b(4)?, b(6)?]),
        _ => None,
    }
}

/// An exported variable, as the Inspector shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportInfo {
    pub name: String,
    pub ty: Ty,
    /// The value in the script (shown when the scene does not override it).
    pub default: rail_assets::Value,
    /// `@export_range(min, max, step)`.
    pub range: Option<(f64, f64, f64)>,
}

/// What the editor needs to know about a script without running it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptInfo {
    pub extends: Option<String>,
    pub exports: Vec<ExportInfo>,
    pub signals: Vec<(String, Vec<(String, Ty)>)>,
    pub functions: Vec<String>,
    pub vars: Vec<(String, Ty)>,
}

pub fn inspect(src: &str) -> Result<ScriptInfo, ScriptError> {
    let p = compile_source(src)?;
    Ok(info_of(&p))
}

pub fn info_of(p: &Program) -> ScriptInfo {
    ScriptInfo {
        extends: p.extends.clone(),
        exports: p
            .exports()
            .map(|v| ExportInfo {
                name: v.name.clone(),
                ty: v.ty,
                default: v.default.to_asset(),
                range: match v.export {
                    Some(ast::Export::Range { min, max, step }) => Some((min, max, step)),
                    _ => None,
                },
            })
            .collect(),
        signals: p.signals.iter().map(|s| (s.name.clone(), s.params.clone())).collect(),
        functions: p.funcs.iter().filter(|f| !f.name.starts_with('<')).map(|f| f.name.clone()).collect(),
        vars: p.vars.iter().map(|v| (v.name.clone(), v.ty)).collect(),
    }
}

/// A script running on one node: its variables and parked coroutines.
pub struct Instance {
    pub program: Rc<Program>,
    pub vars: Vec<Val>,
    fiber: Fiber,
    waiting: Vec<(Fiber, Wait)>,
}

impl Instance {
    /// Create the instance and run the variables' initial values.
    pub fn new(program: Rc<Program>, me: rail_scene::NodeId, api: &mut dyn Api) -> Result<Instance, ScriptError> {
        let vars = program.vars.iter().map(|v| v.default.clone()).collect();
        let mut i = Instance { program, vars, fiber: Fiber::with_capacity(), waiting: Vec::new() };
        let init = i.program.init;
        i.fiber.start(&i.program, init, &[])?;
        match i.fiber.run(&i.program.clone(), &mut i.vars, me, api)? {
            Outcome::Done(_) => Ok(i),
            Outcome::Suspended(_) => Err(ScriptError::new(Pos::default(), "'await' cannot be used in a variable's initial value")),
        }
    }

    /// Set exported values saved in the scene (unknown names and values of
    /// the wrong type are skipped and reported).
    pub fn apply_exports(&mut self, values: &[(String, rail_assets::Value)]) -> Vec<String> {
        let mut problems = Vec::new();
        for (name, v) in values {
            match self.program.var(name) {
                Some(i) if self.program.vars[i].export.is_some() => match Val::from_asset(v, self.program.vars[i].ty) {
                    Some(val) => self.vars[i] = val,
                    None => problems.push(format!("the saved value of '{name}' does not fit its type {}", self.program.vars[i].ty.name())),
                },
                _ => problems.push(format!("the scene sets '{name}', but the script has no exported variable with that name")),
            }
        }
        problems
    }

    pub fn has(&self, func: &str) -> bool {
        self.program.func(func).is_some()
    }

    /// Call a function by name (missing functions are a no-op). A call that
    /// awaits is parked and continues in later frames.
    pub fn call(&mut self, func: &str, args: &[Val], me: rail_scene::NodeId, api: &mut dyn Api) -> Result<Val, ScriptError> {
        let Some(fi) = self.program.func(func) else { return Ok(Val::Null) };
        let prog = self.program.clone();
        self.fiber.start(&prog, fi, args)?;
        match self.fiber.run(&prog, &mut self.vars, me, api)? {
            Outcome::Done(v) => Ok(v),
            Outcome::Suspended(w) => {
                let parked = std::mem::replace(&mut self.fiber, Fiber::with_capacity());
                self.waiting.push((parked, w));
                Ok(Val::Null)
            }
        }
    }

    /// Count down timers and resume coroutines whose wait is over.
    pub fn tick(&mut self, dt: f64, me: rail_scene::NodeId, api: &mut dyn Api) -> Result<(), ScriptError> {
        let mut ready = Vec::new();
        let mut i = 0;
        while i < self.waiting.len() {
            if let Wait::Seconds(s) = &mut self.waiting[i].1 {
                *s -= dt;
                if *s <= 0.0 {
                    ready.push(self.waiting.remove(i).0);
                    continue;
                }
            }
            i += 1;
        }
        for f in ready {
            self.resume(f, Val::Null, me, api)?;
        }
        Ok(())
    }

    /// A signal was emitted: resume coroutines waiting for it.
    pub fn signal(&mut self, from: rail_scene::NodeId, name: &str, args: &[Val], me: rail_scene::NodeId, api: &mut dyn Api) -> Result<(), ScriptError> {
        let mut ready = Vec::new();
        let mut i = 0;
        while i < self.waiting.len() {
            if matches!(&self.waiting[i].1, Wait::Signal(n, s) if *n == from && &**s == name) {
                ready.push(self.waiting.remove(i).0);
                continue;
            }
            i += 1;
        }
        for f in ready {
            self.resume(f, args.first().cloned().unwrap_or_default(), me, api)?;
        }
        Ok(())
    }

    fn resume(&mut self, mut f: Fiber, v: Val, me: rail_scene::NodeId, api: &mut dyn Api) -> Result<(), ScriptError> {
        f.resume_with(v);
        let prog = self.program.clone();
        if let Outcome::Suspended(w) = f.run(&prog, &mut self.vars, me, api)? {
            self.waiting.push((f, w));
        }
        Ok(())
    }

    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// Move the values of variables that still exist (same name and type)
    /// into `next`, for hot reload.
    pub fn carry_vars_into(&self, next: &mut Instance) {
        for (i, v) in self.program.vars.iter().enumerate() {
            if let Some(j) = next.program.var(&v.name) {
                if next.program.vars[j].ty == v.ty {
                    next.vars[j] = self.vars[i].clone();
                }
            }
        }
    }

    pub fn fiber_capacity(&self) -> usize {
        self.fiber.stack_capacity()
    }
}
