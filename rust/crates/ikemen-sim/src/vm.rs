//! Stack-machine runtime for the bytecode emitted by `ikemen-vm::bytecode`.

use ikemen_state::{CharState, Entity, EntityKind};
use ikemen_vm::bytecode::Op;
use ikemen_vm::RedirectKind;

/// Character views available to a trigger redirection.
#[derive(Debug, Clone, Copy, Default)]
pub struct RedirectContext<'a> {
    pub parent: Option<&'a CharState>,
    pub root: Option<&'a CharState>,
    pub p2: Option<&'a CharState>,
    pub state_owner: Option<&'a CharState>,
    pub chars: &'a [CharState],
    pub entities: &'a [Entity],
    pub current_index: Option<usize>,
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
        &RedirectContext {
            p2: enemy,
            ..RedirectContext::default()
        },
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
                stack.push(eval_ident_with(name, ch, redirects.p2)?);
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
                let values = args
                    .iter()
                    .map(|ops| run_with_redirects(ops, ch, redirects).map(|value| value.as_i32()))
                    .collect::<Result<Vec<_>, _>>()?;
                let arg =
                    |index: usize, default: i32| values.get(index).copied().unwrap_or(default);

                if matches!(kind, RedirectKind::Helper | RedirectKind::HelperIndex) {
                    if *kind == RedirectKind::HelperIndex && arg(0, 0) <= 0 {
                        stack.push(run_with_redirects(expr, ch, redirects)?);
                        pc += 1;
                        continue;
                    }
                    let Some(owner) = redirects.current_index else {
                        stack.push(Value::Int(0));
                        pc += 1;
                        continue;
                    };
                    let wanted_id = if *kind == RedirectKind::Helper {
                        arg(0, -1)
                    } else {
                        -1
                    };
                    let wanted_index = if *kind == RedirectKind::Helper {
                        usize::try_from(arg(1, 0)).ok()
                    } else {
                        usize::try_from(arg(0, 0) - 1).ok()
                    };
                    let Some(wanted_index) = wanted_index else {
                        stack.push(Value::Int(0));
                        pc += 1;
                        continue;
                    };
                    let Some(entity) = redirects
                        .entities
                        .iter()
                        .filter(|entity| {
                            entity.kind == EntityKind::Helper
                                && entity.owner == owner
                                && (wanted_id <= 0 || entity.id == wanted_id)
                                && entity.life != 0
                        })
                        .nth(wanted_index)
                    else {
                        stack.push(Value::Int(0));
                        pc += 1;
                        continue;
                    };
                    let root_index = redirects
                        .chars
                        .get(owner)
                        .and_then(|parent| parent.root_index)
                        .unwrap_or(owner);
                    let mut helper = CharState {
                        pos: entity.pos,
                        vel: entity.vel,
                        anim_no: entity.anim_no,
                        anim_time: entity.anim_time,
                        team_side: redirects
                            .chars
                            .get(owner)
                            .and_then(|parent| parent.team_side),
                        parent_index: Some(owner),
                        root_index: Some(root_index),
                        state_owner_index: Some(root_index),
                        ..CharState::default()
                    };
                    helper.state.no = entity.state_no;
                    helper.state.time = entity.state_time;
                    let nested = RedirectContext {
                        parent: redirects.chars.get(owner),
                        root: redirects.chars.get(root_index),
                        p2: redirects.p2,
                        state_owner: redirects.chars.get(root_index),
                        chars: redirects.chars,
                        entities: redirects.entities,
                        current_index: Some(owner),
                    };
                    stack.push(run_with_redirects(expr, &helper, &nested)?);
                    pc += 1;
                    continue;
                }

                let target_index = match kind {
                    RedirectKind::Player => usize::try_from(arg(0, 1).saturating_sub(1))
                        .ok()
                        .filter(|index| *index < redirects.chars.len()),
                    RedirectKind::PlayerIndex => usize::try_from(arg(0, -1))
                        .ok()
                        .filter(|index| *index < redirects.chars.len()),
                    RedirectKind::PlayerId => {
                        let id = arg(0, -1);
                        redirects
                            .chars
                            .iter()
                            .position(|candidate| candidate.player_id == Some(id))
                    }
                    RedirectKind::Target => {
                        let wanted_id = arg(0, -1);
                        usize::try_from(arg(1, 0)).ok().and_then(|wanted_index| {
                            ch.targets
                                .iter()
                                .copied()
                                .filter(|target| {
                                    wanted_id < 0
                                        || ch.target_hit_ids.get(target).copied() == Some(wanted_id)
                                })
                                .nth(wanted_index)
                        })
                    }
                    _ => None,
                };
                let select_team_member = |same_side: bool, nearest: bool, wanted: i32| {
                    let mut candidates: Vec<(usize, &CharState)> = redirects
                        .chars
                        .iter()
                        .enumerate()
                        .filter(|(index, candidate)| {
                            Some(*index) != redirects.current_index
                                && candidate.life > 0
                                && match (ch.team_side, candidate.team_side) {
                                    (Some(current), Some(other)) => (current == other) == same_side,
                                    _ => false,
                                }
                        })
                        .collect();
                    if nearest {
                        candidates.sort_by(|(_, left), (_, right)| {
                            let distance = |candidate: &CharState| {
                                (candidate.pos[0] - ch.pos[0]).powi(2)
                                    + (candidate.pos[1] - ch.pos[1]).powi(2)
                            };
                            distance(left).total_cmp(&distance(right))
                        });
                    }
                    usize::try_from(wanted)
                        .ok()
                        .and_then(|index| candidates.get(index).map(|(_, candidate)| *candidate))
                };
                let target = match kind {
                    RedirectKind::Parent => redirects.parent,
                    RedirectKind::Root => redirects.root,
                    RedirectKind::P2 => redirects.p2,
                    RedirectKind::Enemy => select_team_member(false, false, arg(0, 0)),
                    RedirectKind::EnemyNear => select_team_member(false, true, arg(0, 0)),
                    RedirectKind::Partner => select_team_member(true, false, arg(0, 0)),
                    RedirectKind::StateOwner => redirects.state_owner,
                    RedirectKind::Player
                    | RedirectKind::PlayerIndex
                    | RedirectKind::PlayerId
                    | RedirectKind::Target => {
                        target_index.and_then(|index| redirects.chars.get(index))
                    }
                    RedirectKind::Helper | RedirectKind::HelperIndex => unreachable!(),
                };
                let Some(target) = target else {
                    stack.push(Value::Int(0));
                    pc += 1;
                    continue;
                };
                let resolved_index = target_index.or_else(|| {
                    redirects
                        .chars
                        .iter()
                        .position(|candidate| std::ptr::eq(candidate, target))
                });
                let nested_p2 = if matches!(
                    kind,
                    RedirectKind::P2 | RedirectKind::Enemy | RedirectKind::EnemyNear
                ) {
                    Some(ch)
                } else {
                    redirects.p2
                };
                let nested = RedirectContext {
                    parent: target
                        .parent_index
                        .and_then(|index| redirects.chars.get(index)),
                    root: target
                        .root_index
                        .and_then(|index| redirects.chars.get(index)),
                    p2: nested_p2,
                    state_owner: target
                        .state_owner_index
                        .and_then(|index| redirects.chars.get(index)),
                    chars: redirects.chars,
                    entities: redirects.entities,
                    current_index: resolved_index,
                };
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
