//! Direct evaluator for trigger expressions over a `CharState`, plus the
//! shared value operations used by the bytecode VM.

use ikemen_state::CharState;
use ikemen_vm::{BinOp, Expr, UnaryOp};
use thiserror::Error;

/// Evaluated value of a trigger expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i32),
    Float(f32),
    Str(String),
}

impl Value {
    /// M.U.G.E.N truthiness: non-zero number, non-empty string.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Int(v) => *v != 0,
            Value::Float(v) => *v != 0.0,
            Value::Str(s) => !s.is_empty(),
        }
    }

    pub fn as_f32(&self) -> f32 {
        match self {
            Value::Int(v) => *v as f32,
            Value::Float(v) => *v,
            Value::Str(_) => 0.0,
        }
    }

    pub fn as_i32(&self) -> i32 {
        match self {
            Value::Int(v) => *v,
            Value::Float(v) => *v as i32,
            Value::Str(_) => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EvalError {
    #[error("unknown identifier: {0}")]
    UnknownIdent(String),
    #[error("unknown function: {0}")]
    UnknownFunction(String),
    #[error("wrong argument count for {0}")]
    WrongArity(String),
    #[error("division by zero")]
    DivisionByZero,
    #[error("stack underflow")]
    StackUnderflow,
}

/// Evaluates `expr` against the character state.
pub fn eval(expr: &Expr, ch: &CharState) -> Result<Value, EvalError> {
    match expr {
        Expr::Int(v) => Ok(Value::Int(*v)),
        Expr::Float(v) => Ok(Value::Float(*v)),
        Expr::Str(s) => Ok(Value::Str(s.clone())),
        Expr::Ident(name) => eval_ident(name, ch),
        Expr::Const(name) => Ok(Value::Float(
            ch.constants
                .get(&name.to_ascii_lowercase())
                .copied()
                .unwrap_or(0.0),
        )),
        Expr::Unary { op, expr } => {
            let v = eval(expr, ch)?;
            Ok(eval_unary_value(*op, v))
        }
        Expr::Binary { op, left, right } => eval_binary(*op, left, right, ch),
        Expr::Redirect { kind, .. } => Err(EvalError::UnknownFunction(format!(
            "{kind:?} redirect requires simulation context"
        ))),
        Expr::Call { name, args } => {
            let mut values = Vec::with_capacity(args.len());
            for a in args {
                values.push(eval(a, ch)?);
            }
            apply_call(name, &values, ch)
        }
    }
}

/// `movecontact`, `movehit`, `moveguarded`, `movereversed` are bare
/// identifiers in CNS/ZSS triggers as well as zero-argument calls.
fn move_contact_value(name: &str, ch: &CharState) -> Option<Value> {
    let wanted = match name {
        "movecontact" => 1,
        "movehit" => 0,
        "moveguarded" => 1,
        "movereversed" => 2,
        _ => return None,
    };
    let age = ch.move_contact_time.abs();
    let active = (age > 0 && ch.move_contact_type != 2) as i32;
    Some(Value::Int(match name {
        "movecontact" => active * age,
        "movehit" | "moveguarded" | "movereversed" => {
            i32::from(ch.move_contact_type == wanted) * age
        }
        _ => 0,
    }))
}

pub(crate) fn eval_ident(name: &str, ch: &CharState) -> Result<Value, EvalError> {
    let lower = name.to_ascii_lowercase();
    Ok(match lower.as_str() {
        "time" => Value::Int(ch.state.time),
        "stateno" => Value::Int(ch.state.no),
        "prevstateno" => Value::Int(ch.state.prev_no),
        "life" => Value::Int(ch.life),
        "power" => Value::Int(ch.power),
        "ctrl" => Value::Int(i32::from(ch.ctrl)),
        "facing" => Value::Float(ch.facing),
        "anim" => Value::Int(ch.anim_no),
        "animtime" => Value::Int(ch.anim_remaining),
        "animelem" => Value::Int(ch.anim_elem),
        "numexplod" => Value::Int(ch.num_explod),
        "gametime" => Value::Int(ch.game_time),
        "alive" => Value::Int(i32::from(ch.life > 0)),
        "lifemax" => Value::Int(ch.constants.get("data.life").copied().unwrap_or(1000.0) as i32),
        "powermax" => Value::Int(ch.constants.get("data.power").copied().unwrap_or(3000.0) as i32),
        "dizzypoints" => Value::Int(
            ch.constants
                .get("data.dizzypoints")
                .copied()
                .unwrap_or(1000.0) as i32,
        ),
        "guardpoints" => Value::Int(
            ch.constants
                .get("data.guardpoints")
                .copied()
                .unwrap_or(1000.0) as i32,
        ),
        "numhelper" => Value::Int(ch.num_helper),
        "numproj" => Value::Int(ch.num_proj),
        "velx" => Value::Float(ch.vel[0]),
        "vely" => Value::Float(ch.vel[1]),
        "posx" => Value::Float(ch.pos[0]),
        "posy" => Value::Float(ch.pos[1]),
        "statetype" => Value::Str(format!("{:?}", ch.state.state_type).to_ascii_lowercase()),
        "movetype" => Value::Str(format!("{:?}", ch.state.move_type).to_ascii_lowercase()),
        "s" | "c" | "a" | "i" | "h" | "l" => Value::Str(lower.clone()),
        _ if move_contact_value(&lower, ch).is_some() => move_contact_value(&lower, ch).unwrap(),
        _ if lower.starts_with('$') => Value::Float(ch.locals.get(&lower).copied().unwrap_or(0.0)),
        _ => return Err(EvalError::UnknownIdent(name.to_string())),
    })
}

/// Like [`eval_ident`], but `p2*` identifiers read the opponent view.
pub(crate) fn eval_ident_with(
    name: &str,
    ch: &CharState,
    enemy: Option<&CharState>,
) -> Result<Value, EvalError> {
    let lower = name.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("p2") {
        if let Some(e) = enemy {
            return Ok(match rest {
                "life" => Value::Int(e.life),
                "power" => Value::Int(e.power),
                "stateno" => Value::Int(e.state.no),
                "ctrl" => Value::Int(i32::from(e.ctrl)),
                "facing" => Value::Float(e.facing),
                "anim" => Value::Int(e.anim_no),
                "velx" => Value::Float(e.vel[0]),
                "vely" => Value::Float(e.vel[1]),
                "posx" => Value::Float(e.pos[0]),
                "posy" => Value::Float(e.pos[1]),
                "statetype" => Value::Str(format!("{:?}", e.state.state_type).to_ascii_lowercase()),
                "movetype" => Value::Str(format!("{:?}", e.state.move_type).to_ascii_lowercase()),
                _ => return Err(EvalError::UnknownIdent(name.to_string())),
            });
        }
    }
    eval_ident(name, ch)
}

pub(crate) fn eval_unary_value(op: UnaryOp, v: Value) -> Value {
    match op {
        UnaryOp::Neg => match v {
            Value::Float(f) => Value::Float(-f),
            other => Value::Int(other.as_i32().wrapping_neg()),
        },
        UnaryOp::Pos => v,
        UnaryOp::Not => Value::Int(i32::from(!v.truthy())),
        UnaryOp::BitNot => Value::Int(!v.as_i32()),
    }
}

fn eval_binary(op: BinOp, left: &Expr, right: &Expr, ch: &CharState) -> Result<Value, EvalError> {
    // Logical operators short-circuit like the compiled jumps do.
    match op {
        BinOp::LogicalAnd => {
            if !eval(left, ch)?.truthy() {
                return Ok(Value::Int(0));
            }
            return Ok(Value::Int(i32::from(eval(right, ch)?.truthy())));
        }
        BinOp::LogicalOr => {
            if eval(left, ch)?.truthy() {
                return Ok(Value::Int(1));
            }
            return Ok(Value::Int(i32::from(eval(right, ch)?.truthy())));
        }
        _ => {}
    }
    let l = eval(left, ch)?;
    let r = eval(right, ch)?;
    eval_binary_values(op, l, r)
}

/// Applies a binary operator to two already evaluated values.
pub(crate) fn eval_binary_values(op: BinOp, l: Value, r: Value) -> Result<Value, EvalError> {
    if let (Value::Str(a), Value::Str(b)) = (&l, &r) {
        return Ok(match op {
            BinOp::Eq => Value::Int(i32::from(a == b)),
            BinOp::Ne => Value::Int(i32::from(a != b)),
            BinOp::Lt => Value::Int(i32::from(a < b)),
            BinOp::Le => Value::Int(i32::from(a <= b)),
            BinOp::Gt => Value::Int(i32::from(a > b)),
            BinOp::Ge => Value::Int(i32::from(a >= b)),
            _ => Value::Int(0),
        });
    }

    if op == BinOp::LogicalAnd {
        return Ok(Value::Int(i32::from(l.truthy() && r.truthy())));
    }
    if op == BinOp::LogicalOr {
        return Ok(Value::Int(i32::from(l.truthy() || r.truthy())));
    }

    let both_int = matches!(l, Value::Int(_)) && matches!(r, Value::Int(_));
    if both_int {
        let a = l.as_i32();
        let b = r.as_i32();
        Ok(match op {
            BinOp::Add => Value::Int(a.wrapping_add(b)),
            BinOp::Sub => Value::Int(a.wrapping_sub(b)),
            BinOp::Mul => Value::Int(a.wrapping_mul(b)),
            BinOp::Div => {
                if b == 0 {
                    return Err(EvalError::DivisionByZero);
                }
                Value::Int(a.wrapping_div(b))
            }
            BinOp::Mod => {
                if b == 0 {
                    return Err(EvalError::DivisionByZero);
                }
                Value::Int(a.wrapping_rem(b))
            }
            BinOp::Pow => Value::Float((a as f32).powf(b as f32)),
            BinOp::BitAnd => Value::Int(a & b),
            BinOp::BitXor => Value::Int(a ^ b),
            BinOp::BitOr => Value::Int(a | b),
            BinOp::Eq => Value::Int(i32::from(a == b)),
            BinOp::Ne => Value::Int(i32::from(a != b)),
            BinOp::Lt => Value::Int(i32::from(a < b)),
            BinOp::Le => Value::Int(i32::from(a <= b)),
            BinOp::Gt => Value::Int(i32::from(a > b)),
            BinOp::Ge => Value::Int(i32::from(a >= b)),
            BinOp::LogicalAnd | BinOp::LogicalOr => Value::Int(0),
        })
    } else {
        let a = l.as_f32();
        let b = r.as_f32();
        Ok(match op {
            BinOp::Add => Value::Float(a + b),
            BinOp::Sub => Value::Float(a - b),
            BinOp::Mul => Value::Float(a * b),
            BinOp::Div => Value::Float(a / b),
            BinOp::Mod => Value::Float(a % b),
            BinOp::Pow => Value::Float(a.powf(b)),
            BinOp::BitAnd => Value::Int(l.as_i32() & r.as_i32()),
            BinOp::BitXor => Value::Int(l.as_i32() ^ r.as_i32()),
            BinOp::BitOr => Value::Int(l.as_i32() | r.as_i32()),
            BinOp::Eq => Value::Int(i32::from(a == b)),
            BinOp::Ne => Value::Int(i32::from(a != b)),
            BinOp::Lt => Value::Int(i32::from(a < b)),
            BinOp::Le => Value::Int(i32::from(a <= b)),
            BinOp::Gt => Value::Int(i32::from(a > b)),
            BinOp::Ge => Value::Int(i32::from(a >= b)),
            BinOp::LogicalAnd | BinOp::LogicalOr => Value::Int(0),
        })
    }
}

/// Applies a builtin function to already evaluated arguments.
pub(crate) fn apply_call(name: &str, args: &[Value], ch: &CharState) -> Result<Value, EvalError> {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "sysvar" => {
            let idx = args
                .first()
                .ok_or_else(|| EvalError::WrongArity(name.to_string()))?
                .as_i32();
            Ok(Value::Int(ch.sysvars.get(&idx).copied().unwrap_or(0)))
        }
        "map" => {
            let key = args
                .first()
                .ok_or_else(|| EvalError::WrongArity(name.to_string()))?;
            let key = match key {
                Value::Str(s) => s.clone(),
                other => other.as_i32().to_string(),
            };
            Ok(Value::Int(ch.ext.map.get(&key).copied().unwrap_or(0)))
        }
        "cond" => {
            if args.len() != 3 {
                return Err(EvalError::WrongArity(name.to_string()));
            }
            if args[0].truthy() {
                Ok(args[1].clone())
            } else {
                Ok(args[2].clone())
            }
        }
        // `constp` in char.go: localcoord.x / resolution * value.
        "const240p" | "const480p" | "const720p" | "const1080p" => {
            let base = match lower.as_str() {
                "const240p" => 320.0,
                "const480p" => 640.0,
                "const720p" => 1280.0,
                _ => 1920.0,
            };
            let v = args
                .first()
                .ok_or_else(|| EvalError::WrongArity(name.to_string()))?
                .as_f32();
            Ok(Value::Float(ch.localcoord[0] / base * v))
        }
        "var" => {
            let idx = args
                .first()
                .ok_or_else(|| EvalError::WrongArity(name.to_string()))?
                .as_i32();
            let v = usize::try_from(idx).ok().and_then(|i| ch.vars.get(i));
            Ok(Value::Int(v.copied().unwrap_or(0)))
        }
        "fvar" => {
            let idx = args
                .first()
                .ok_or_else(|| EvalError::WrongArity(name.to_string()))?
                .as_i32();
            let v = usize::try_from(idx).ok().and_then(|i| ch.fvars.get(i));
            Ok(Value::Float(v.copied().unwrap_or(0.0)))
        }
        "abs" => {
            let v = args
                .first()
                .ok_or_else(|| EvalError::WrongArity(name.to_string()))?;
            Ok(match v {
                Value::Float(f) => Value::Float(f.abs()),
                other => Value::Int(other.as_i32().wrapping_abs()),
            })
        }
        "floor" => Ok(Value::Int(
            args.first()
                .ok_or_else(|| EvalError::WrongArity(name.to_string()))?
                .as_f32()
                .floor() as i32,
        )),
        "ceil" => Ok(Value::Int(
            args.first()
                .ok_or_else(|| EvalError::WrongArity(name.to_string()))?
                .as_f32()
                .ceil() as i32,
        )),
        "ifelse" => {
            if args.len() != 3 {
                return Err(EvalError::WrongArity(name.to_string()));
            }
            Ok(if args[0].truthy() {
                args[1].clone()
            } else {
                args[2].clone()
            })
        }
        "command" => {
            let Some(Value::Str(wanted)) = args.first() else {
                return Err(EvalError::WrongArity(name.to_string()));
            };
            let hit = ch.commands.iter().any(|c| c.eq_ignore_ascii_case(wanted));
            Ok(Value::Int(i32::from(hit)))
        }
        "hitcount" => Ok(Value::Int(ch.hit_count)),
        "uniqhitcount" => Ok(Value::Int(ch.uniq_hit_count)),
        "numtarget" => Ok(Value::Int(ch.targets.len() as i32)),
        "guardcount" => Ok(Value::Int(ch.guard_count)),
        "movecontact" => Ok(Value::Int(if ch.move_contact_type == 2 {
            0
        } else {
            ch.move_contact_time.abs()
        })),
        "movehit" => Ok(Value::Int(if ch.move_contact_type == 0 {
            ch.move_contact_time.abs()
        } else {
            0
        })),
        "moveguarded" => Ok(Value::Int(if ch.move_contact_type == 1 {
            ch.move_contact_time.abs()
        } else {
            0
        })),
        "movereversed" => Ok(Value::Int(if ch.move_contact_type == 2 {
            ch.move_contact_time.abs()
        } else {
            0
        })),
        "hitdefattr" => {
            let Some(Value::Str(wanted)) = args.first() else {
                return Err(EvalError::WrongArity(name.to_string()));
            };
            Ok(Value::Int(i32::from(attr_matches(
                wanted,
                &ch.last_hit_attr,
            ))))
        }
        _ => Err(EvalError::UnknownFunction(name.to_string())),
    }
}

/// `hitdefattr` comparison: `"S, NA"` matches `"S,NA"` when the state-type
/// letter and one of the attack-type letters are present.
fn attr_matches(wanted: &str, actual: &str) -> bool {
    let Some((ws, wa)) = wanted.split_once(',') else {
        return false;
    };
    let Some((as_, aa)) = actual.split_once(',') else {
        return false;
    };
    let ws = ws.trim().to_ascii_uppercase();
    let wa = wa.trim().to_ascii_uppercase();
    let ast = as_.trim().to_ascii_uppercase();
    let aat = aa.trim().to_ascii_uppercase();
    ws.chars().any(|c| ast.contains(c)) && wa.chars().any(|c| aat.contains(c))
}
