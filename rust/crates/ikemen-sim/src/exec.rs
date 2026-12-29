//! Controller execution on a `CharState`.
//!
//! Subset of the `Run` methods in `src/bytecode.go` (replay-v100), wired with
//! the parameter parsing from `src/compiler_functions.go`
//! (`changeStateSub`, `posSetSub`, `varSetSub`, ...). Unknown controllers
//! report [`ExecResult::Unsupported`] instead of pretending to run.

use ikemen_state::CharState;
use ikemen_vm::{parse_expression, Controller};
use thiserror::Error;

use crate::eval::{eval, EvalError, Value};

/// Result of trying to run one controller on a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecResult {
    /// The trigger did not pass.
    Skipped,
    /// The controller ran.
    Executed,
    /// The controller type is not implemented yet.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ExecError {
    #[error(transparent)]
    Eval(#[from] EvalError),
    #[error("param {name}: {message}")]
    Param { name: String, message: String },
}

/// Combines the triggers exactly like the compiled boolean expression:
/// all `triggerall` must pass, then any numbered group (`trigger1`, `trigger2`,
/// ...) passes when every line with that same number is true.
pub fn triggers_pass(ctrl: &Controller, ch: &CharState) -> Result<bool, EvalError> {
    for t in ctrl.triggers.iter().filter(|t| t.number == 0) {
        if !eval(&t.expr, ch)?.truthy() {
            return Ok(false);
        }
    }
    let numbered: Vec<_> = ctrl.triggers.iter().filter(|t| t.number > 0).collect();
    let mut i = 0;
    while i < numbered.len() {
        let number = numbered[i].number;
        let mut group_ok = true;
        while i < numbered.len() && numbered[i].number == number {
            if !eval(&numbered[i].expr, ch)?.truthy() {
                group_ok = false;
            }
            i += 1;
        }
        if group_ok {
            return Ok(true);
        }
    }
    Ok(false)
}

fn param_value(ctrl: &Controller, name: &str, ch: &CharState) -> Result<Option<Value>, ExecError> {
    let Some(raw) = ctrl.params.get(name) else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Ok(None);
    }
    let expr = parse_expression(raw).map_err(|e| ExecError::Param {
        name: name.to_string(),
        message: e.to_string(),
    })?;
    Ok(Some(eval(&expr, ch)?))
}

fn param_i32(ctrl: &Controller, name: &str, ch: &CharState) -> Result<Option<i32>, ExecError> {
    Ok(param_value(ctrl, name, ch)?.map(|v| v.as_i32()))
}

fn param_f32(ctrl: &Controller, name: &str, ch: &CharState) -> Result<Option<f32>, ExecError> {
    Ok(param_value(ctrl, name, ch)?.map(|v| v.as_f32()))
}

/// Runs `ctrl` on `ch` if its triggers pass. `ChangeState` only records the
/// target in `pending_state`; call `CharState::apply_pending_state` at the end
/// of the tick, like the Go engine applies `stateChange` after controllers.
pub fn execute(ctrl: &Controller, ch: &mut CharState) -> Result<ExecResult, ExecError> {
    if !triggers_pass(ctrl, ch)? {
        return Ok(ExecResult::Skipped);
    }
    match ctrl.name.as_str() {
        "changestate" => {
            let target = param_i32(ctrl, "value", ch)?.unwrap_or(0);
            if let Some(c) = param_i32(ctrl, "ctrl", ch)? {
                ch.ctrl = c != 0;
            }
            ch.pending_state = Some(target);
            Ok(ExecResult::Executed)
        }
        "varset" => {
            let index = param_i32(ctrl, "v", ch)?.unwrap_or(0);
            let value = param_i32(ctrl, "value", ch)?.unwrap_or(0);
            if let Ok(i) = usize::try_from(index) {
                if let Some(slot) = ch.vars.get_mut(i) {
                    *slot = value;
                }
            }
            Ok(ExecResult::Executed)
        }
        "fvarset" => {
            let index = param_i32(ctrl, "v", ch)?.unwrap_or(0);
            let value = param_f32(ctrl, "value", ch)?.unwrap_or(0.0);
            if let Ok(i) = usize::try_from(index) {
                if let Some(slot) = ch.fvars.get_mut(i) {
                    *slot = value;
                }
            }
            Ok(ExecResult::Executed)
        }
        "velset" => {
            let x = param_f32(ctrl, "x", ch)?.unwrap_or(0.0);
            let y = param_f32(ctrl, "y", ch)?.unwrap_or(0.0);
            ch.vel = [x, y];
            Ok(ExecResult::Executed)
        }
        "posadd" => {
            let x = param_f32(ctrl, "x", ch)?.unwrap_or(0.0);
            let y = param_f32(ctrl, "y", ch)?.unwrap_or(0.0);
            ch.pos[0] += x;
            ch.pos[1] += y;
            Ok(ExecResult::Executed)
        }
        "lifeadd" => {
            let v = param_i32(ctrl, "value", ch)?.unwrap_or(0);
            ch.life = ch.life.wrapping_add(v);
            Ok(ExecResult::Executed)
        }
        "poweradd" => {
            let v = param_i32(ctrl, "value", ch)?.unwrap_or(0);
            ch.power = ch.power.wrapping_add(v);
            Ok(ExecResult::Executed)
        }
        "ctrlset" => {
            let v = param_i32(ctrl, "value", ch)?.unwrap_or(0);
            ch.ctrl = v != 0;
            Ok(ExecResult::Executed)
        }
        _ => Ok(ExecResult::Unsupported),
    }
}
