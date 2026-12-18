//! Runtime values and static types of Rail Script.

use rail_math::{Vec2, Vec3};
use rail_scene::NodeId;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

/// A value while a script runs. Small values are copied; arrays and
/// dictionaries are shared (like GDScript).
#[derive(Clone, Debug, Default)]
pub enum Val {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(Rc<str>),
    Vec2(Vec2),
    Vec3(Vec3),
    Color([f32; 4]),
    Array(Rc<RefCell<Vec<Val>>>),
    Dict(Rc<RefCell<Vec<(Val, Val)>>>),
    Node(NodeId),
    /// A signal of a node: `hit` inside the script, `$Door.hit` outside.
    Signal(NodeId, Rc<str>),
}

impl Val {
    pub fn str(s: &str) -> Val {
        Val::Str(s.into())
    }

    pub fn array(v: Vec<Val>) -> Val {
        Val::Array(Rc::new(RefCell::new(v)))
    }

    pub fn dict(v: Vec<(Val, Val)>) -> Val {
        Val::Dict(Rc::new(RefCell::new(v)))
    }

    pub fn ty(&self) -> Ty {
        match self {
            Val::Null => Ty::Null,
            Val::Bool(_) => Ty::Bool,
            Val::Int(_) => Ty::Int,
            Val::Float(_) => Ty::Float,
            Val::Str(_) => Ty::Str,
            Val::Vec2(_) => Ty::Vec2,
            Val::Vec3(_) => Ty::Vec3,
            Val::Color(_) => Ty::Color,
            Val::Array(_) => Ty::Array,
            Val::Dict(_) => Ty::Dict,
            Val::Node(_) => Ty::Node,
            Val::Signal(..) => Ty::Signal,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Val::Null => false,
            Val::Bool(b) => *b,
            Val::Int(i) => *i != 0,
            Val::Float(f) => *f != 0.0,
            Val::Str(s) => !s.is_empty(),
            Val::Array(a) => !a.borrow().is_empty(),
            Val::Dict(d) => !d.borrow().is_empty(),
            _ => true,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Val::Int(i) => Some(*i as f64),
            Val::Float(f) => Some(*f),
            Val::Bool(b) => Some(f64::from(u8::from(*b))),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Val::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_vec3(&self) -> Option<Vec3> {
        match self {
            Val::Vec3(v) => Some(*v),
            Val::Vec2(v) => Some(Vec3::new(v.x, v.y, 0.0)),
            _ => None,
        }
    }

    pub fn eq_val(&self, o: &Val) -> bool {
        match (self, o) {
            (Val::Null, Val::Null) => true,
            (Val::Bool(a), Val::Bool(b)) => a == b,
            (Val::Str(a), Val::Str(b)) => a == b,
            (Val::Vec2(a), Val::Vec2(b)) => a == b,
            (Val::Vec3(a), Val::Vec3(b)) => a == b,
            (Val::Color(a), Val::Color(b)) => a == b,
            (Val::Node(a), Val::Node(b)) => a == b,
            (Val::Signal(a, x), Val::Signal(b, y)) => a == b && x == y,
            (Val::Array(a), Val::Array(b)) => Rc::ptr_eq(a, b) || {
                let (a, b) = (a.borrow(), b.borrow());
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.eq_val(y))
            },
            (Val::Dict(a), Val::Dict(b)) => Rc::ptr_eq(a, b),
            (a, b) => match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) if !matches!(a, Val::Bool(_)) && !matches!(b, Val::Bool(_)) => x == y,
                _ => false,
            },
        }
    }

    /// Text used by `print` and `str`.
    pub fn to_text(&self) -> String {
        self.to_string()
    }

    /// Convert to the scene file format (for exported values).
    pub fn to_asset(&self) -> rail_assets::Value {
        use rail_assets::Value as A;
        match self {
            Val::Null => A::Unit,
            Val::Bool(b) => A::Bool(*b),
            Val::Int(i) => A::Num(*i as f64),
            Val::Float(f) => A::Num(*f),
            Val::Str(s) => A::Str(s.to_string()),
            Val::Vec2(v) => A::Tuple(None, vec![A::Num(v.x as f64), A::Num(v.y as f64)]),
            Val::Vec3(v) => A::Tuple(None, vec![A::Num(v.x as f64), A::Num(v.y as f64), A::Num(v.z as f64)]),
            Val::Color(c) => A::Tuple(Some("Color".into()), c.iter().map(|x| A::Num(*x as f64)).collect()),
            Val::Array(a) => A::List(a.borrow().iter().map(Val::to_asset).collect()),
            Val::Dict(d) => A::Map(d.borrow().iter().map(|(k, v)| (k.to_text(), v.to_asset())).collect()),
            Val::Node(_) | Val::Signal(..) => A::Unit,
        }
    }

    /// Read a value saved in a scene, as type `ty` (None if it does not fit).
    pub fn from_asset(v: &rail_assets::Value, ty: Ty) -> Option<Val> {
        use rail_assets::Value as A;
        let nums = |items: &[A]| items.iter().map(|x| x.as_f32()).collect::<Option<Vec<f32>>>();
        Some(match (ty, v) {
            (Ty::Int, A::Num(n)) => Val::Int(n.round() as i64),
            (Ty::Float | Ty::Any, A::Num(n)) => Val::Float(*n),
            (Ty::Bool | Ty::Any, A::Bool(b)) => Val::Bool(*b),
            (Ty::Str | Ty::NodePath | Ty::Any, A::Str(s)) => Val::str(s),
            (Ty::Vec2, A::Tuple(_, items)) => {
                let n = nums(items)?;
                Val::Vec2(Vec2::new(*n.first()?, *n.get(1)?))
            }
            (Ty::Vec3, A::Tuple(_, items)) => {
                let n = nums(items)?;
                Val::Vec3(Vec3::new(*n.first()?, *n.get(1)?, *n.get(2)?))
            }
            (Ty::Color, A::Tuple(_, items)) => {
                let n = nums(items)?;
                Val::Color([*n.first()?, *n.get(1)?, *n.get(2)?, n.get(3).copied().unwrap_or(1.0)])
            }
            (Ty::Array | Ty::Any, A::List(items)) => Val::array(items.iter().filter_map(|x| Val::from_asset(x, Ty::Any)).collect()),
            _ => return None,
        })
    }
}

impl fmt::Display for Val {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Val::Null => write!(f, "null"),
            Val::Bool(b) => write!(f, "{b}"),
            Val::Int(i) => write!(f, "{i}"),
            Val::Float(x) => {
                if x.fract() == 0.0 && x.abs() < 1e15 {
                    write!(f, "{x:.1}")
                } else {
                    write!(f, "{}", (x * 1e6).round() / 1e6)
                }
            }
            Val::Str(s) => write!(f, "{s}"),
            Val::Vec2(v) => write!(f, "({}, {})", Val::Float(v.x as f64), Val::Float(v.y as f64)),
            Val::Vec3(v) => write!(f, "({}, {}, {})", Val::Float(v.x as f64), Val::Float(v.y as f64), Val::Float(v.z as f64)),
            Val::Color(c) => write!(f, "Color({}, {}, {}, {})", c[0], c[1], c[2], c[3]),
            Val::Array(a) => {
                write!(f, "[")?;
                for (i, v) in a.borrow().iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    match v {
                        Val::Str(s) => write!(f, "\"{s}\"")?,
                        v => write!(f, "{v}")?,
                    }
                }
                write!(f, "]")
            }
            Val::Dict(d) => {
                write!(f, "{{")?;
                for (i, (k, v)) in d.borrow().iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{k:?}: {v}", k = k.to_text())?;
                }
                write!(f, "}}")
            }
            Val::Node(id) => write!(f, "<Node#{}>", id.0.index),
            Val::Signal(_, n) => write!(f, "<Signal {n}>"),
        }
    }
}

/// Static types, as far as the compiler knows them. `Any` is checked when
/// the script runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Any,
    Void,
    Null,
    Bool,
    Int,
    Float,
    Str,
    Vec2,
    Vec3,
    Color,
    Transform,
    Array,
    Dict,
    Node,
    NodePath,
    Signal,
}

impl Ty {
    pub fn from_name(n: &str) -> Option<Ty> {
        Some(match n {
            "int" => Ty::Int,
            "float" => Ty::Float,
            "bool" => Ty::Bool,
            "String" | "string" | "str" => Ty::Str,
            "Vec2" | "Vector2" => Ty::Vec2,
            "Vec3" | "Vector3" => Ty::Vec3,
            "Color" => Ty::Color,
            "Transform" => Ty::Transform,
            "Array" => Ty::Array,
            "Dictionary" | "Dict" => Ty::Dict,
            "Node" | "Node2D" | "Node3D" | "MeshInstance3D" | "Camera3D" | "Sprite2D" | "Area3D" | "DirectionalLight3D" | "OmniLight3D" | "AudioSource" => Ty::Node,
            "NodePath" => Ty::NodePath,
            "Signal" => Ty::Signal,
            "void" => Ty::Void,
            "Variant" | "Any" => Ty::Any,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Ty::Any => "Variant",
            Ty::Void => "void",
            Ty::Null => "null",
            Ty::Bool => "bool",
            Ty::Int => "int",
            Ty::Float => "float",
            Ty::Str => "String",
            Ty::Vec2 => "Vec2",
            Ty::Vec3 => "Vec3",
            Ty::Color => "Color",
            Ty::Transform => "Transform",
            Ty::Array => "Array",
            Ty::Dict => "Dictionary",
            Ty::Node => "Node",
            Ty::NodePath => "NodePath",
            Ty::Signal => "Signal",
        }
    }

    pub const NAMES: &'static [&'static str] = &["int", "float", "bool", "String", "Vec2", "Vec3", "Color", "Transform", "Array", "Dictionary", "Node", "NodePath", "void"];

    pub fn is_number(self) -> bool {
        matches!(self, Ty::Int | Ty::Float)
    }

    /// Can a value of type `from` be stored where `self` is expected?
    pub fn accepts(self, from: Ty) -> bool {
        self == from
            || self == Ty::Any
            || from == Ty::Any
            || (self == Ty::Float && from == Ty::Int)
            || (from == Ty::Null && matches!(self, Ty::Node | Ty::Array | Ty::Dict | Ty::Str | Ty::NodePath))
            || (self == Ty::NodePath && from == Ty::Str)
            || (self == Ty::Str && from == Ty::NodePath)
    }
}
