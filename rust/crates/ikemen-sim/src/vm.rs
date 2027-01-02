//! Stack-machine runtime for the bytecode emitted by `ikemen-vm::bytecode`.

use ikemen_state::CharState;
use ikemen_vm::bytecode::Op;
use ikemen_vm::RedirectKind;

/// Character views available to a trigger redirection.
#[derive(Debug, Clone, Copy, Default)]
pub struct RedirectContext<'a> {
    pub parent: Option<&'a CharState>,
    pub root: Option<&'a CharState>,
    pub p2: Option<&'a CharState>,
    pub state_owner: Option<&'a CharState>,
}


use crate::eval::{
    apply_call, eval_binary_values, eval_ident_with, eval_unary_value, EvalError, Value,
};

/// Executes compiled ops against the character state and returns the top value.
pub fn run(ops: &[Op], ch: &CharState) -> Result<Value, EvalError> {
    run_with(ops, ch, None)
}

/// Like [`run`], with an optional opponent view for `p2*` identifiers.
pub fn run_with(ops: &[Op], ch: &CharState, enemy: Option<&CharState>) -> Result<Value, EvalError> {
    run_with_redirects(
        ops,
        ch,
        &RedirectContext { p2: enemy, ..RedirectContext::default() },
    )
}

/// Executes bytecode with explicit parent/root/opponent/state-owner views.
pub fn run_with_redirects(
    ops: &[Op],
    ch: &CharState,
    redirects: &RedirectContext<'_>,
) -> Result<Value, EvalError> {
    let mut stack: Vec<Value> = Vec::new();
    let mut pc = 0usize;

    while pc < ops.len() {
        match &ops[pc] {
            Op::PushInt(v) => {
                stack.push(Value::Int(*v));
                pc += 1;
            }
            Op::PushFloat(v) => {
                stack.push(Value::Float(*v));
                pc += 1;
            }
            Op::PushStr(s) => {
                stack.push(Value::Str(s.clone()));
                pc += 1;
            }
            Op::LoadIdent(name) => {
                stack.push(eval_ident_with(name, ch, enemy)?);
                pc += 1;
            }
            Op::LoadConst(name) => {
                stack.push(Value::Float(
                    ch.constants
                        .get(&name.to_ascii_lowercase())
                        .copied()
                        .unwrap_or(0.0),
                ));
                pc += 1;
            }
            Op::Call { name, argc } => {
                let n = usize::from(*argc);
                if stack.len() < n {
                    return Err(EvalError::StackUnderflow);
                }
                let args = stack.split_off(stack.len() - n);
                stack.push(apply_call(name, &args, ch)?);
                pc += 1;
            }
            Op::Redirect { kind, args, expr } => {
                if !args.is_empty() {
                    return Err(EvalError::UnknownFunction(format!("{kind:?} redirect arguments")));
                }
                let target = match kind {
                    RedirectKind::Parent => redirects.parent,
                    RedirectKind::Root => redirects.root,
                    RedirectKind::P2 => redirects.p2,
                    RedirectKind::StateOwner => redirects.state_owner,
                    _ => None,
                }
                .ok_or_else(|| EvalError::UnknownFunction(format!("unresolved {kind:?} redirect")))?;
                let nested = RedirectContext { p2: Some(ch), ..RedirectContext::default() };
                stack.push(run_with_redirects(expr, target, &nested)?);
                pc += 1;
            }
            Op::Unary(op) => {
                let v = stack.pop().ok_or(EvalError::StackUnderflow)?;
                stack.push(eval_unary_value(*op, v));
                pc += 1;
            }
            Op::Binary(op) => {
                let r = stack.pop().ok_or(EvalError::StackUnderflow)?;
                let l = stack.pop().ok_or(EvalError::StackUnderflow)?;
                stack.push(eval_binary_values(*op, l, r)?);
                pc += 1;
            }
            Op::Jump(target) => pc = *target,
            Op::JumpIfFalse(target) => {
                let v = stack.pop().ok_or(EvalError::StackUnderflow)?;
                if v.truthy() {
                    pc += 1;
                } else {
                    pc = *target;
                }
            }
            Op::JumpIfTrue(target) => {
                let v = stack.pop().ok_or(EvalError::StackUnderflow)?;
                if v.truthy() {
                    pc = *target;
                } else {
                    pc += 1;
                }
            }
        }
    }
    stack.pop().ok_or(EvalError::StackUnderflow)
}
