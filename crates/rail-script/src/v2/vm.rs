//! Bytecode VM. Each call runs in a [`Fiber`]; `await` parks the fiber until
//! its timer or signal, so coroutines need no threads. Every call has an
//! instruction budget, so an endless loop stops with an error instead of
//! hanging the editor or the game.

use super::ast::BinOp;
use super::compile::{Func, Op, Program, BUILTINS};
use super::error::{Pos, ScriptError};
use super::value::Val;
use rail_math::{Vec2, Vec3};
use rail_scene::NodeId;
use std::rc::Rc;

/// Instructions one call may run before it is stopped.
pub const BUDGET: u64 = 2_000_000;
/// Nested script calls allowed.
pub const MAX_DEPTH: usize = 128;

/// What the VM needs from the game: the node tree, input, output.
pub trait Api {
    fn get_prop(&mut self, node: NodeId, name: &str) -> Result<Val, String>;
    fn set_prop(&mut self, node: NodeId, name: &str, v: &Val) -> Result<(), String>;
    /// A node method (`get_node`, `queue_free`, `emit`, ...) on `node`.
    fn node_call(&mut self, node: NodeId, method: &str, args: &[Val]) -> Result<Val, String>;
    /// `Input.*` queries: kind is "pressed", "just_pressed" or "just_released".
    fn input(&mut self, kind: &str, action: &str) -> bool;
    fn time(&self) -> f64;
    fn print(&mut self, node: NodeId, text: &str);
    /// Uniform random number in [0, 1).
    fn random(&mut self) -> f64;
}

#[derive(Clone, Debug)]
struct Frame {
    func: usize,
    ip: usize,
    base: usize,
}

/// Why a fiber stopped.
#[derive(Clone, Debug, PartialEq)]
pub enum Wait {
    Seconds(f64),
    Signal(NodeId, Rc<str>),
}

/// One running call (and its callees).
#[derive(Clone, Debug, Default)]
pub struct Fiber {
    stack: Vec<Val>,
    frames: Vec<Frame>,
}

pub enum Outcome {
    Done(Val),
    Suspended(Wait),
}

impl Fiber {
    pub fn with_capacity() -> Fiber {
        Fiber { stack: Vec::with_capacity(256), frames: Vec::with_capacity(16) }
    }

    pub fn stack_capacity(&self) -> usize {
        self.stack.capacity()
    }

    /// Start `func` with `args` (missing arguments take their defaults).
    pub fn start(&mut self, prog: &Program, func: usize, args: &[Val]) -> Result<(), ScriptError> {
        self.stack.clear();
        self.frames.clear();
        let f = &prog.funcs[func];
        let args = &args[..args.len().min(f.arity)];
        self.stack.extend(args.iter().cloned());
        push_frame(prog, f, func, &mut self.stack, &mut self.frames, args.len(), Pos::default())
    }

    /// Resume after `await` with the value the await produced.
    pub fn resume_with(&mut self, v: Val) {
        self.stack.push(v);
    }

    pub fn run(&mut self, prog: &Program, vars: &mut [Val], me: NodeId, api: &mut dyn Api) -> Result<Outcome, ScriptError> {
        let mut budget = BUDGET;
        loop {
            let Some(fr) = self.frames.last_mut() else { return Ok(Outcome::Done(Val::Null)) };
            let f = &prog.funcs[fr.func];
            let op = f.code[fr.ip];
            let pos = f.pos[fr.ip];
            fr.ip += 1;
            let base = fr.base;
            budget -= 1;
            if budget == 0 {
                return Err(ScriptError::new(pos, format!("{}() ran too long and was stopped (is there a loop that never ends?)", f.name)));
            }
            let st = &mut self.stack;
            let fail = |m: String| ScriptError::new(pos, m);
            match op {
                Op::Const(k) => st.push(prog.consts[k as usize].clone()),
                Op::Pop => {
                    st.pop();
                }
                Op::Dup => {
                    let v = st.last().cloned().unwrap_or_default();
                    st.push(v);
                }
                Op::Swap => {
                    let n = st.len();
                    st.swap(n - 1, n - 2);
                }
                Op::LoadLocal(s) => st.push(st[base + s as usize].clone()),
                Op::StoreLocal(s) => {
                    let v = st.pop().unwrap_or_default();
                    st[base + s as usize] = v;
                }
                Op::LoadVar(i) => st.push(vars[i as usize].clone()),
                Op::StoreVar(i) => vars[i as usize] = st.pop().unwrap_or_default(),
                Op::SelfNode => st.push(Val::Node(me)),
                Op::GetSelfProp(k) => {
                    let v = api.get_prop(me, &prog.names[k as usize]).map_err(fail)?;
                    st.push(v);
                }
                Op::SetSelfProp(k) => {
                    let v = st.pop().unwrap_or_default();
                    api.set_prop(me, &prog.names[k as usize], &v).map_err(fail)?;
                }
                Op::GetField(k) => {
                    let o = st.pop().unwrap_or_default();
                    let v = get_field(&o, &prog.names[k as usize], api).map_err(fail)?;
                    st.push(v);
                }
                Op::SetField(k) => {
                    let v = st.pop().unwrap_or_default();
                    let o = st.pop().unwrap_or_default();
                    let o = set_field(o, &prog.names[k as usize], v, api).map_err(fail)?;
                    st.push(o);
                }
                Op::GetIndex => {
                    let i = st.pop().unwrap_or_default();
                    let o = st.pop().unwrap_or_default();
                    st.push(get_index(&o, &i).map_err(fail)?);
                }
                Op::SetIndex => {
                    let v = st.pop().unwrap_or_default();
                    let i = st.pop().unwrap_or_default();
                    let o = st.pop().unwrap_or_default();
                    set_index(&o, &i, v).map_err(fail)?;
                    st.push(o);
                }
                Op::Bin(b) => {
                    let r = st.pop().unwrap_or_default();
                    let l = st.pop().unwrap_or_default();
                    st.push(binary(b, &l, &r).map_err(fail)?);
                }
                Op::Neg => {
                    let v = st.pop().unwrap_or_default();
                    st.push(match v {
                        Val::Int(i) => Val::Int(-i),
                        Val::Float(f) => Val::Float(-f),
                        Val::Vec2(v) => Val::Vec2(-v),
                        Val::Vec3(v) => Val::Vec3(-v),
                        o => return Err(fail(format!("cannot negate a {}", o.ty().name()))),
                    });
                }
                Op::Not => {
                    let v = st.pop().unwrap_or_default();
                    st.push(Val::Bool(!v.truthy()));
                }
                Op::Jump(t) => self.frames.last_mut().expect("frame").ip = t as usize,
                Op::JumpIfFalse(t) => {
                    if !st.pop().unwrap_or_default().truthy() {
                        self.frames.last_mut().expect("frame").ip = t as usize;
                    }
                }
                Op::JumpIfFalseKeep(t) => {
                    if !st.last().is_some_and(|v| v.truthy()) {
                        self.frames.last_mut().expect("frame").ip = t as usize;
                    } else {
                        st.pop();
                    }
                }
                Op::JumpIfTrueKeep(t) => {
                    if st.last().is_some_and(|v| v.truthy()) {
                        self.frames.last_mut().expect("frame").ip = t as usize;
                    } else {
                        st.pop();
                    }
                }
                Op::CallFunc(fi, argc) => {
                    if self.frames.len() >= MAX_DEPTH {
                        return Err(fail("too many nested calls (a function that calls itself forever?)".into()));
                    }
                    let callee = &prog.funcs[fi as usize];
                    push_frame(prog, callee, fi as usize, st, &mut self.frames, argc as usize, pos)?;
                }
                Op::CallBuiltin(bi, argc) => {
                    let n = st.len() - argc as usize;
                    let v = builtin(bi as usize, &st[n..], me, api).map_err(fail)?;
                    st.truncate(n);
                    st.push(v);
                }
                Op::CallMethod(k, argc) => {
                    let n = st.len() - argc as usize;
                    let recv = st[n - 1].clone();
                    let v = method(&recv, &prog.names[k as usize], &st[n..], api).map_err(fail)?;
                    st.truncate(n - 1);
                    st.push(v);
                }
                Op::MakeArray(n) => {
                    let at = st.len() - n as usize;
                    let items: Vec<Val> = st.drain(at..).collect();
                    st.push(Val::array(items));
                }
                Op::MakeDict(n) => {
                    let at = st.len() - 2 * n as usize;
                    let flat: Vec<Val> = st.drain(at..).collect();
                    let mut items = Vec::with_capacity(n as usize);
                    for pair in flat.chunks(2) {
                        items.push((pair[0].clone(), pair[1].clone()));
                    }
                    st.push(Val::dict(items));
                }
                Op::GetNode(k) => {
                    let v = api.node_call(me, "get_node", std::slice::from_ref(&prog.consts[k as usize])).map_err(fail)?;
                    st.push(v);
                }
                Op::SelfSignal(k) => st.push(Val::Signal(me, prog.names[k as usize].clone())),
                Op::IterStart { coll, idx } => {
                    let c = st.pop().unwrap_or_default();
                    let c = match c {
                        Val::Int(n) => Val::array((0..n.max(0)).map(Val::Int).collect()),
                        Val::Array(_) | Val::Dict(_) | Val::Str(_) => c,
                        o => return Err(fail(format!("cannot loop over a {}", o.ty().name()))),
                    };
                    st[base + coll as usize] = c;
                    st[base + idx as usize] = Val::Int(0);
                }
                Op::IterNext { coll, idx, var, end } => {
                    let i = match st[base + idx as usize] {
                        Val::Int(i) => i as usize,
                        _ => 0,
                    };
                    let item = match &st[base + coll as usize] {
                        Val::Array(a) => a.borrow().get(i).cloned(),
                        Val::Dict(d) => d.borrow().get(i).map(|(k, _)| k.clone()),
                        Val::Str(s) => s.chars().nth(i).map(|c| Val::str(&c.to_string())),
                        _ => None,
                    };
                    match item {
                        Some(v) => {
                            st[base + var as usize] = v;
                            st[base + idx as usize] = Val::Int(i as i64 + 1);
                        }
                        None => self.frames.last_mut().expect("frame").ip = end as usize,
                    }
                }
                Op::RangeNext { idx, to, step, var, end } => {
                    let num = |v: &Val| v.as_f64().unwrap_or(0.0);
                    let (i, t, s) = (num(&st[base + idx as usize]), num(&st[base + to as usize]), num(&st[base + step as usize]));
                    if s == 0.0 {
                        return Err(fail("the step of range() cannot be 0".into()));
                    }
                    if (s > 0.0 && i < t) || (s < 0.0 && i > t) {
                        let as_int = matches!(st[base + idx as usize], Val::Int(_)) && matches!(st[base + step as usize], Val::Int(_));
                        st[base + var as usize] = if as_int { Val::Int(i as i64) } else { Val::Float(i) };
                        st[base + idx as usize] = if as_int { Val::Int((i + s) as i64) } else { Val::Float(i + s) };
                    } else {
                        self.frames.last_mut().expect("frame").ip = end as usize;
                    }
                }
                Op::Await => {
                    let v = st.pop().unwrap_or_default();
                    return Ok(Outcome::Suspended(match v {
                        Val::Float(s) => Wait::Seconds(s.max(0.0)),
                        Val::Int(s) => Wait::Seconds(s.max(0) as f64),
                        Val::Signal(n, name) => Wait::Signal(n, name),
                        o => return Err(fail(format!("cannot await a {} (use wait(seconds) or a signal)", o.ty().name()))),
                    }));
                }
                Op::Return | Op::ReturnNull => {
                    let v = if op == Op::Return { st.pop().unwrap_or_default() } else { Val::Null };
                    let fr = self.frames.pop().expect("frame");
                    st.truncate(fr.base);
                    if self.frames.is_empty() {
                        return Ok(Outcome::Done(v));
                    }
                    st.push(v);
                }
            }
        }
    }
}

fn push_frame(prog: &Program, f: &Func, fi: usize, st: &mut Vec<Val>, frames: &mut Vec<Frame>, argc: usize, pos: Pos) -> Result<(), ScriptError> {
    if argc > f.arity {
        return Err(ScriptError::new(pos, format!("{}() takes {} arguments, but {argc} were given", f.name, f.arity)));
    }
    let missing = f.arity - argc;
    if missing > f.defaults.len() {
        return Err(ScriptError::new(pos, format!("{}() needs {} arguments, but {argc} were given", f.name, f.arity - f.defaults.len())));
    }
    for d in &f.defaults[f.defaults.len() - missing..] {
        st.push(prog.consts[*d as usize].clone());
    }
    let base = st.len() - f.arity;
    for _ in f.arity..f.locals.max(f.arity) {
        st.push(Val::Null);
    }
    frames.push(Frame { func: fi, ip: 0, base });
    Ok(())
}

// ------------------------------------------------------------------ operators

pub fn binary(op: BinOp, a: &Val, b: &Val) -> Result<Val, String> {
    use Val::*;
    if op == BinOp::Eq {
        return Ok(Bool(a.eq_val(b)));
    }
    if op == BinOp::Ne {
        return Ok(Bool(!a.eq_val(b)));
    }
    let bad = || format!("cannot use '{}' with {} and {}", op.symbol(), a.ty().name(), b.ty().name());
    if matches!(op, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) {
        let ord = match (a, b) {
            (Str(x), Str(y)) => x.cmp(y),
            _ => {
                let (x, y) = (a.as_f64().ok_or_else(bad)?, b.as_f64().ok_or_else(bad)?);
                x.partial_cmp(&y).ok_or_else(bad)?
            }
        };
        use std::cmp::Ordering::*;
        return Ok(Bool(match op {
            BinOp::Lt => ord == Less,
            BinOp::Le => ord != Greater,
            BinOp::Gt => ord == Greater,
            _ => ord != Less,
        }));
    }
    Ok(match (a, b) {
        (Int(x), Int(y)) => match op {
            BinOp::Add => Int(x.wrapping_add(*y)),
            BinOp::Sub => Int(x.wrapping_sub(*y)),
            BinOp::Mul => Int(x.wrapping_mul(*y)),
            BinOp::Div => {
                if *y == 0 {
                    return Err("division by zero".into());
                }
                Int(x.wrapping_div(*y))
            }
            BinOp::Rem => {
                if *y == 0 {
                    return Err("division by zero (in %)".into());
                }
                Int(x.wrapping_rem(*y))
            }
            _ => return Err(bad()),
        },
        (Int(_) | Float(_), Int(_) | Float(_)) => {
            let (x, y) = (a.as_f64().unwrap_or(0.0), b.as_f64().unwrap_or(0.0));
            Float(match op {
                BinOp::Add => x + y,
                BinOp::Sub => x - y,
                BinOp::Mul => x * y,
                BinOp::Div => x / y,
                BinOp::Rem => x % y,
                _ => return Err(bad()),
            })
        }
        (Str(x), Str(y)) if op == BinOp::Add => {
            let mut s = String::with_capacity(x.len() + y.len());
            s.push_str(x);
            s.push_str(y);
            Str(s.into())
        }
        (Array(x), Array(y)) if op == BinOp::Add => {
            let mut v = x.borrow().clone();
            v.extend(y.borrow().iter().cloned());
            Val::array(v)
        }
        (Vec3(x), Vec3(y)) => Vec3(match op {
            BinOp::Add => *x + *y,
            BinOp::Sub => *x - *y,
            BinOp::Mul => rail_math::Vec3::new(x.x * y.x, x.y * y.y, x.z * y.z),
            BinOp::Div => rail_math::Vec3::new(x.x / y.x, x.y / y.y, x.z / y.z),
            _ => return Err(bad()),
        }),
        (Vec2(x), Vec2(y)) => Vec2(match op {
            BinOp::Add => *x + *y,
            BinOp::Sub => *x - *y,
            BinOp::Mul => rail_math::Vec2::new(x.x * y.x, x.y * y.y),
            BinOp::Div => rail_math::Vec2::new(x.x / y.x, x.y / y.y),
            _ => return Err(bad()),
        }),
        (Color(x), Color(y)) => {
            let f = |i: usize| match op {
                BinOp::Add => Ok(x[i] + y[i]),
                BinOp::Sub => Ok(x[i] - y[i]),
                BinOp::Mul => Ok(x[i] * y[i]),
                BinOp::Div => Ok(x[i] / y[i]),
                _ => Err(bad()),
            };
            Color([f(0)?, f(1)?, f(2)?, f(3)?])
        }
        (Vec3(v), n) | (n, Vec3(v)) if n.as_f64().is_some() => {
            let k = n.as_f64().unwrap_or(0.0) as f32;
            match op {
                BinOp::Mul => Vec3(*v * k),
                BinOp::Div if matches!(a, Vec3(_)) => Vec3(*v * (1.0 / k)),
                _ => return Err(bad()),
            }
        }
        (Vec2(v), n) | (n, Vec2(v)) if n.as_f64().is_some() => {
            let k = n.as_f64().unwrap_or(0.0) as f32;
            match op {
                BinOp::Mul => Vec2(*v * k),
                BinOp::Div if matches!(a, Vec2(_)) => Vec2(*v * (1.0 / k)),
                _ => return Err(bad()),
            }
        }
        (Color(c), n) | (n, Color(c)) if n.as_f64().is_some() => {
            let k = n.as_f64().unwrap_or(0.0) as f32;
            match op {
                BinOp::Mul => Color([c[0] * k, c[1] * k, c[2] * k, c[3]]),
                BinOp::Div if matches!(a, Color(_)) => Color([c[0] / k, c[1] / k, c[2] / k, c[3]]),
                _ => return Err(bad()),
            }
        }
        (Str(s), v) if op == BinOp::Rem => {
            // "%s and %s" % [a, b]
            let args: Vec<Val> = match v {
                Array(a) => a.borrow().clone(),
                v => vec![v.clone()],
            };
            let mut out = String::new();
            let mut it = args.iter();
            let mut chars = s.chars().peekable();
            while let Some(c) = chars.next() {
                if c == '%' && matches!(chars.peek(), Some('s') | Some('d') | Some('f')) {
                    chars.next();
                    out.push_str(&it.next().map(|v| v.to_text()).unwrap_or_default());
                } else {
                    out.push(c);
                }
            }
            Str(out.into())
        }
        _ => return Err(bad()),
    })
}

fn num(v: &Val, what: &str) -> Result<f64, String> {
    v.as_f64().ok_or_else(|| format!("{what} must be a number, not {}", v.ty().name()))
}

fn get_field(o: &Val, f: &str, api: &mut dyn Api) -> Result<Val, String> {
    Ok(match (o, f) {
        (Val::Vec3(v), "x") => Val::Float(v.x as f64),
        (Val::Vec3(v), "y") => Val::Float(v.y as f64),
        (Val::Vec3(v), "z") => Val::Float(v.z as f64),
        (Val::Vec2(v), "x") => Val::Float(v.x as f64),
        (Val::Vec2(v), "y") => Val::Float(v.y as f64),
        (Val::Color(c), "r") => Val::Float(c[0] as f64),
        (Val::Color(c), "g") => Val::Float(c[1] as f64),
        (Val::Color(c), "b") => Val::Float(c[2] as f64),
        (Val::Color(c), "a") => Val::Float(c[3] as f64),
        (Val::Node(n), f) => api.get_prop(*n, f)?,
        (Val::Dict(d), f) => d.borrow().iter().find(|(k, _)| k.as_str() == Some(f)).map(|(_, v)| v.clone()).unwrap_or_default(),
        (Val::Null, f) => return Err(format!("cannot read '{f}' of null (the node or value does not exist)")),
        (o, f) => return Err(format!("a {} has no property '{f}'", o.ty().name())),
    })
}

fn set_field(o: Val, f: &str, v: Val, api: &mut dyn Api) -> Result<Val, String> {
    let x = || num(&v, f).map(|x| x as f32);
    Ok(match (o, f) {
        (Val::Vec3(mut a), "x") => {
            a.x = x()?;
            Val::Vec3(a)
        }
        (Val::Vec3(mut a), "y") => {
            a.y = x()?;
            Val::Vec3(a)
        }
        (Val::Vec3(mut a), "z") => {
            a.z = x()?;
            Val::Vec3(a)
        }
        (Val::Vec2(mut a), "x") => {
            a.x = x()?;
            Val::Vec2(a)
        }
        (Val::Vec2(mut a), "y") => {
            a.y = x()?;
            Val::Vec2(a)
        }
        (Val::Color(mut c), ch @ ("r" | "g" | "b" | "a")) => {
            c[match ch {
                "r" => 0,
                "g" => 1,
                "b" => 2,
                _ => 3,
            }] = x()?;
            Val::Color(c)
        }
        (Val::Node(n), f) => {
            api.set_prop(n, f, &v)?;
            Val::Node(n)
        }
        (Val::Dict(d), f) => {
            {
                let mut m = d.borrow_mut();
                match m.iter_mut().find(|(k, _)| k.as_str() == Some(f)) {
                    Some(slot) => slot.1 = v,
                    None => m.push((Val::str(f), v)),
                }
            }
            Val::Dict(d)
        }
        (Val::Null, f) => return Err(format!("cannot set '{f}' on null (the node or value does not exist)")),
        (o, f) => return Err(format!("a {} has no property '{f}'", o.ty().name())),
    })
}

fn index_of(i: &Val, len: usize) -> Result<usize, String> {
    let Val::Int(i) = i else { return Err(format!("the index must be an int, not {}", i.ty().name())) };
    let j = if *i < 0 { len as i64 + i } else { *i };
    if j < 0 || j as usize >= len {
        return Err(format!("index {i} is out of range (size {len})"));
    }
    Ok(j as usize)
}

fn get_index(o: &Val, i: &Val) -> Result<Val, String> {
    match o {
        Val::Array(a) => {
            let a = a.borrow();
            Ok(a[index_of(i, a.len())?].clone())
        }
        Val::Dict(d) => Ok(d.borrow().iter().find(|(k, _)| k.eq_val(i)).map(|(_, v)| v.clone()).unwrap_or_default()),
        Val::Str(s) => {
            let n = s.chars().count();
            let j = index_of(i, n)?;
            Ok(Val::str(&s.chars().nth(j).map(|c| c.to_string()).unwrap_or_default()))
        }
        o => Err(format!("a {} cannot be indexed with [ ]", o.ty().name())),
    }
}

fn set_index(o: &Val, i: &Val, v: Val) -> Result<(), String> {
    match o {
        Val::Array(a) => {
            let mut a = a.borrow_mut();
            let j = index_of(i, a.len())?;
            a[j] = v;
            Ok(())
        }
        Val::Dict(d) => {
            let mut d = d.borrow_mut();
            match d.iter_mut().find(|(k, _)| k.eq_val(i)) {
                Some(slot) => slot.1 = v,
                None => d.push((i.clone(), v)),
            }
            Ok(())
        }
        o => Err(format!("a {} cannot be changed with [ ]", o.ty().name())),
    }
}

// ------------------------------------------------------------------ builtins

fn builtin(id: usize, a: &[Val], me: NodeId, api: &mut dyn Api) -> Result<Val, String> {
    let name = BUILTINS[id].0;
    let n = |i: usize| num(&a[i], &format!("argument {} of {name}()", i + 1));
    let s = |i: usize| a[i].as_str().map(str::to_string).ok_or_else(|| format!("argument {} of {name}() must be text", i + 1));
    Ok(match name {
        "print" => {
            let text: String = a.iter().map(|v| v.to_text()).collect();
            api.print(me, &text);
            Val::Null
        }
        "str" => Val::Str(a.iter().map(|v| v.to_text()).collect::<String>().into()),
        "range" => {
            let (from, to, step) = match a.len() {
                1 => (0, n(0)? as i64, 1),
                2 => (n(0)? as i64, n(1)? as i64, 1),
                _ => (n(0)? as i64, n(1)? as i64, n(2)? as i64),
            };
            if step == 0 {
                return Err("the step of range() cannot be 0".into());
            }
            let mut v = Vec::new();
            let mut i = from;
            while (step > 0 && i < to) || (step < 0 && i > to) {
                v.push(Val::Int(i));
                i += step;
                if v.len() > 10_000_000 {
                    return Err("range() is too big".into());
                }
            }
            Val::array(v)
        }
        "len" => Val::Int(match &a[0] {
            Val::Array(x) => x.borrow().len(),
            Val::Dict(x) => x.borrow().len(),
            Val::Str(x) => x.chars().count(),
            o => return Err(format!("len() needs an Array, Dictionary or String, not {}", o.ty().name())),
        } as i64),
        "int" => Val::Int(match &a[0] {
            Val::Str(t) => t.trim().parse::<f64>().map_err(|_| format!("'{t}' is not a number"))? as i64,
            v => num(v, "int()")? as i64,
        }),
        "float" => Val::Float(match &a[0] {
            Val::Str(t) => t.trim().parse::<f64>().map_err(|_| format!("'{t}' is not a number"))?,
            v => num(v, "float()")?,
        }),
        "bool" => Val::Bool(a[0].truthy()),
        "typeof" => Val::str(a[0].ty().name()),
        "abs" => match &a[0] {
            Val::Int(i) => Val::Int(i.abs()),
            Val::Vec3(v) => Val::Vec3(Vec3::new(v.x.abs(), v.y.abs(), v.z.abs())),
            v => Val::Float(num(v, "abs()")?.abs()),
        },
        "sign" => match &a[0] {
            Val::Int(i) => Val::Int(i.signum()),
            v => {
                let x = num(v, "sign()")?;
                Val::Float(if x > 0.0 {
                    1.0
                } else if x < 0.0 {
                    -1.0
                } else {
                    0.0
                })
            }
        },
        "sin" => Val::Float(n(0)?.sin()),
        "cos" => Val::Float(n(0)?.cos()),
        "tan" => Val::Float(n(0)?.tan()),
        "atan2" => Val::Float(n(0)?.atan2(n(1)?)),
        "sqrt" => Val::Float(n(0)?.sqrt()),
        "floor" => Val::Float(n(0)?.floor()),
        "ceil" => Val::Float(n(0)?.ceil()),
        "round" => Val::Float(n(0)?.round()),
        "pow" => Val::Float(n(0)?.powf(n(1)?)),
        "deg_to_rad" => Val::Float(n(0)?.to_radians()),
        "rad_to_deg" => Val::Float(n(0)?.to_degrees()),
        "min" | "max" => match (&a[0], &a[1]) {
            (Val::Int(x), Val::Int(y)) => Val::Int(if name == "min" { *x.min(y) } else { *x.max(y) }),
            _ => Val::Float(if name == "min" { n(0)?.min(n(1)?) } else { n(0)?.max(n(1)?) }),
        },
        "clamp" => match (&a[0], &a[1], &a[2]) {
            (Val::Int(x), Val::Int(lo), Val::Int(hi)) => Val::Int((*x).clamp(*lo.min(hi), *hi.max(lo))),
            _ => {
                let (lo, hi) = (n(1)?, n(2)?);
                Val::Float(n(0)?.clamp(lo.min(hi), hi.max(lo)))
            }
        },
        "lerp" => match (&a[0], &a[1]) {
            (Val::Vec3(x), Val::Vec3(y)) => Val::Vec3(*x + (*y - *x) * n(2)? as f32),
            (Val::Vec2(x), Val::Vec2(y)) => Val::Vec2(*x + (*y - *x) * n(2)? as f32),
            (Val::Color(x), Val::Color(y)) => {
                let t = n(2)? as f32;
                Val::Color([0, 1, 2, 3].map(|i| x[i] + (y[i] - x[i]) * t))
            }
            _ => Val::Float(n(0)? + (n(1)? - n(0)?) * n(2)?),
        },
        "randf" => Val::Float(api.random()),
        "randi" => Val::Int((api.random() * 2_147_483_647.0) as i64),
        "randf_range" => {
            let (lo, hi) = (n(0)?, n(1)?);
            Val::Float(lo + (hi - lo) * api.random())
        }
        "Vec2" => match a.len() {
            0 => Val::Vec2(Vec2::ZERO),
            1 => Val::Vec2(Vec2::new(n(0)? as f32, n(0)? as f32)),
            _ => Val::Vec2(Vec2::new(n(0)? as f32, n(1)? as f32)),
        },
        "Vec3" => match a.len() {
            0 => Val::Vec3(Vec3::ZERO),
            1 => Val::Vec3(Vec3::splat(n(0)? as f32)),
            3 => Val::Vec3(Vec3::new(n(0)? as f32, n(1)? as f32, n(2)? as f32)),
            _ => return Err("Vec3() takes 0, 1 or 3 numbers".into()),
        },
        "Color" => match a.len() {
            0 => Val::Color([1.0; 4]),
            1 => match &a[0] {
                Val::Str(h) => {
                    let c = crate::v2::parse_hex_color(h).ok_or_else(|| format!("'{h}' is not a color like \"#FFA11F\""))?;
                    Val::Color(c)
                }
                _ => return Err("Color() takes 3 or 4 numbers, or a text like \"#FFA11F\"".into()),
            },
            3 => Val::Color([n(0)? as f32, n(1)? as f32, n(2)? as f32, 1.0]),
            4 => Val::Color([n(0)? as f32, n(1)? as f32, n(2)? as f32, n(3)? as f32]),
            _ => return Err("Color() takes 3 or 4 numbers".into()),
        },
        "wait" => Val::Float(n(0)?.max(0.0)),
        "Input.is_action_pressed" => Val::Bool(api.input("pressed", &s(0)?)),
        "Input.is_action_just_pressed" => Val::Bool(api.input("just_pressed", &s(0)?)),
        "Input.is_action_just_released" => Val::Bool(api.input("just_released", &s(0)?)),
        "Time.now" => Val::Float(api.time()),
        other => return Err(format!("{other}() is not available here")),
    })
}

fn method(recv: &Val, m: &str, a: &[Val], api: &mut dyn Api) -> Result<Val, String> {
    let n = |i: usize| a.get(i).and_then(|v| v.as_f64()).ok_or_else(|| format!("{m}() needs a number as argument {}", i + 1));
    let want = |k: usize| if a.len() == k { Ok(()) } else { Err(format!("{m}() takes {k} argument{}", if k == 1 { "" } else { "s" })) };
    Ok(match recv {
        Val::Node(node) => return api.node_call(*node, m, a),
        Val::Signal(node, name) => match m {
            "emit" => {
                let mut args = Vec::with_capacity(a.len() + 1);
                args.push(Val::Str(name.clone()));
                args.extend(a.iter().cloned());
                return api.node_call(*node, "emit", &args);
            }
            "connect" => {
                want(2)?;
                return api.node_call(*node, "connect", &[Val::Str(name.clone()), a[0].clone(), a[1].clone()]);
            }
            _ => return Err(format!("a Signal has no function '{m}' (use emit or connect)")),
        },
        Val::Vec3(v) => match m {
            "length" => Val::Float(v.length() as f64),
            "normalized" => Val::Vec3(if v.length() > 0.0 { v.normalize() } else { *v }),
            "dot" => Val::Float(v.dot(a.first().and_then(|x| x.as_vec3()).ok_or("dot() needs a Vec3")?) as f64),
            "cross" => Val::Vec3(v.cross(a.first().and_then(|x| x.as_vec3()).ok_or("cross() needs a Vec3")?)),
            "distance_to" => Val::Float((*v - a.first().and_then(|x| x.as_vec3()).ok_or("distance_to() needs a Vec3")?).length() as f64),
            "lerp" => {
                let w = a.first().and_then(|x| x.as_vec3()).ok_or("lerp() needs a Vec3 and a weight")?;
                Val::Vec3(*v + (w - *v) * n(1)? as f32)
            }
            "abs" => Val::Vec3(Vec3::new(v.x.abs(), v.y.abs(), v.z.abs())),
            _ => return Err(format!("Vec3 has no function '{m}'")),
        },
        Val::Vec2(v) => {
            let other = || match a.first() {
                Some(Val::Vec2(w)) => Ok(*w),
                _ => Err(format!("{m}() needs a Vec2")),
            };
            match m {
                "length" => Val::Float(v.length() as f64),
                "normalized" => Val::Vec2(if v.length() > 0.0 { *v * (1.0 / v.length()) } else { *v }),
                "dot" => {
                    let w = other()?;
                    Val::Float((v.x * w.x + v.y * w.y) as f64)
                }
                "distance_to" => Val::Float((*v - other()?).length() as f64),
                "lerp" => {
                    let w = other()?;
                    Val::Vec2(*v + (w - *v) * n(1)? as f32)
                }
                "abs" => Val::Vec2(Vec2::new(v.x.abs(), v.y.abs())),
                _ => return Err(format!("Vec2 has no function '{m}'")),
            }
        }
        Val::Color(c) => match m {
            "to_html" => {
                let b = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
                Val::str(&format!("#{:02X}{:02X}{:02X}", b(c[0]), b(c[1]), b(c[2])))
            }
            "lerp" => match a.first() {
                Some(Val::Color(d)) => {
                    let t = n(1)? as f32;
                    Val::Color([0, 1, 2, 3].map(|i| c[i] + (d[i] - c[i]) * t))
                }
                _ => return Err("lerp() needs a Color and a weight".into()),
            },
            _ => return Err(format!("Color has no function '{m}'")),
        },
        Val::Array(arr) => match m {
            "size" => Val::Int(arr.borrow().len() as i64),
            "is_empty" => Val::Bool(arr.borrow().is_empty()),
            "append" | "push_back" => {
                want(1)?;
                arr.borrow_mut().push(a[0].clone());
                Val::Null
            }
            "pop_back" => arr.borrow_mut().pop().unwrap_or_default(),
            "has" => Val::Bool(arr.borrow().iter().any(|x| a.first().is_some_and(|y| x.eq_val(y)))),
            "clear" => {
                arr.borrow_mut().clear();
                Val::Null
            }
            "erase" => {
                want(1)?;
                let mut v = arr.borrow_mut();
                if let Some(i) = v.iter().position(|x| x.eq_val(&a[0])) {
                    v.remove(i);
                }
                Val::Null
            }
            "insert" => {
                want(2)?;
                let mut v = arr.borrow_mut();
                let i = (n(0)? as usize).min(v.len());
                v.insert(i, a[1].clone());
                Val::Null
            }
            "pick_random" => {
                let v = arr.borrow();
                if v.is_empty() {
                    Val::Null
                } else {
                    let i = ((api.random() * v.len() as f64) as usize).min(v.len() - 1);
                    v[i].clone()
                }
            }
            _ => return Err(format!("Array has no function '{m}'")),
        },
        Val::Dict(d) => match m {
            "size" => Val::Int(d.borrow().len() as i64),
            "is_empty" => Val::Bool(d.borrow().is_empty()),
            "has" => Val::Bool(d.borrow().iter().any(|(k, _)| a.first().is_some_and(|y| k.eq_val(y)))),
            "keys" => Val::array(d.borrow().iter().map(|(k, _)| k.clone()).collect()),
            "values" => Val::array(d.borrow().iter().map(|(_, v)| v.clone()).collect()),
            "get" => {
                let k = a.first().ok_or("get() needs a key")?;
                d.borrow().iter().find(|(x, _)| x.eq_val(k)).map(|(_, v)| v.clone()).unwrap_or_else(|| a.get(1).cloned().unwrap_or_default())
            }
            "erase" => {
                want(1)?;
                d.borrow_mut().retain(|(k, _)| !k.eq_val(&a[0]));
                Val::Null
            }
            "clear" => {
                d.borrow_mut().clear();
                Val::Null
            }
            _ => return Err(format!("Dictionary has no function '{m}'")),
        },
        Val::Str(s) => {
            let arg = |i: usize| a.get(i).and_then(|v| v.as_str()).ok_or_else(|| format!("{m}() needs text"));
            match m {
                "length" => Val::Int(s.chars().count() as i64),
                "to_upper" => Val::str(&s.to_uppercase()),
                "to_lower" => Val::str(&s.to_lowercase()),
                "contains" => Val::Bool(s.contains(arg(0)?)),
                "begins_with" => Val::Bool(s.starts_with(arg(0)?)),
                "ends_with" => Val::Bool(s.ends_with(arg(0)?)),
                "strip_edges" => Val::str(s.trim()),
                "split" => Val::array(s.split(arg(0)?).map(Val::str).collect()),
                _ => return Err(format!("String has no function '{m}'")),
            }
        }
        Val::Null => return Err(format!("cannot call '{m}' on null (the node or value does not exist)")),
        o => return Err(format!("a {} has no function '{m}'", o.ty().name())),
    })
}
