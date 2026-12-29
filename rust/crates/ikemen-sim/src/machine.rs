//! Compiled state table and the tick-driven simulation loop.
//!
//! Mirrors the structure of `StateBytecode.run` / `Char.actionRun` in
//! `src/bytecode.go` and `src/char.go` (replay-v100) for the subset of
//! controllers implemented so far: run the controllers of the current state in
//! order, stop at the first `ChangeState`, apply the state change at the end
//! of the tick, otherwise increment the state time.

use std::collections::HashMap;

use ikemen_state::CharState;
use ikemen_vm::bytecode::{compile, Op};
use ikemen_vm::{parse_expression, CnsFile, StateDef};
use thiserror::Error;

use crate::eval::{eval, EvalError, Value};
use crate::vm;

/// Error raised while pre-compiling a CNS file into bytecode.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CompileError {
    #[error("state {state} controller {controller} param {param}: {message}")]
    Param {
        state: i32,
        controller: String,
        param: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledTrigger {
    pub number: i32,
    pub ops: Vec<Op>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledController {
    pub name: String,
    pub triggers: Vec<CompiledTrigger>,
    /// Pre-compiled parameter expressions (only for implemented controllers).
    pub params: HashMap<String, Vec<Op>>,
    pub persistent: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledState {
    pub def: StateDef,
    pub controllers: Vec<CompiledController>,
}

/// All states of one or more compiled CNS files.
#[derive(Debug, Clone, Default)]
pub struct StateTable {
    pub states: HashMap<i32, CompiledState>,
}

/// Controllers implemented by [`execute`].
pub const SUPPORTED_CONTROLLERS: [&str; 13] = [
    "changestate",
    "varset",
    "varadd",
    "fvarset",
    "fvaradd",
    "velset",
    "veladd",
    "velmul",
    "posset",
    "posadd",
    "lifeadd",
    "poweradd",
    "ctrlset",
];

impl StateTable {
    /// Compiles every controller trigger (and the params of implemented
    /// controllers) to bytecode, once.
    pub fn from_cns(file: &CnsFile) -> Result<Self, CompileError> {
        let mut table = StateTable::default();
        for entry in &file.states {
            let mut controllers = Vec::with_capacity(entry.controllers.len());
            for ctrl in &entry.controllers {
                let triggers = ctrl
                    .triggers
                    .iter()
                    .map(|t| CompiledTrigger {
                        number: t.number,
                        ops: compile(&t.expr),
                    })
                    .collect();
                let mut params = HashMap::new();
                if SUPPORTED_CONTROLLERS.contains(&ctrl.name.as_str()) {
                    for (name, raw) in &ctrl.params.entries {
                        if raw.is_empty() {
                            continue;
                        }
                        let expr = parse_expression(raw).map_err(|e| CompileError::Param {
                            state: entry.def.number,
                            controller: ctrl.name.clone(),
                            param: name.clone(),
                            message: e.to_string(),
                        })?;
                        params.insert(name.clone(), compile(&expr));
                    }
                }
                controllers.push(CompiledController {
                    name: ctrl.name.clone(),
                    triggers,
                    params,
                    persistent: ctrl.persistent,
                });
            }
            table.states.insert(
                entry.def.number,
                CompiledState {
                    def: entry.def.clone(),
                    controllers,
                },
            );
        }
        Ok(table)
    }

    pub fn get(&self, number: i32) -> Option<&CompiledState> {
        self.states.get(&number)
    }
}

/// Result of running one compiled controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecResult {
    Skipped,
    Executed,
    Unsupported,
}

/// Trigger combination: all `triggerall` must pass, then any numbered group
/// passes when every line with that number is true.
pub fn triggers_pass(ctrl: &CompiledController, ch: &CharState) -> Result<bool, EvalError> {
    for t in ctrl.triggers.iter().filter(|t| t.number == 0) {
        if !vm::run(&t.ops, ch)?.truthy() {
            return Ok(false);
        }
    }
    let numbered: Vec<_> = ctrl.triggers.iter().filter(|t| t.number > 0).collect();
    let mut i = 0;
    while i < numbered.len() {
        let number = numbered[i].number;
        let mut group_ok = true;
        while i < numbered.len() && numbered[i].number == number {
            if !vm::run(&numbered[i].ops, ch)?.truthy() {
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

fn param(
    ctrl: &CompiledController,
    name: &str,
    ch: &CharState,
) -> Result<Option<Value>, EvalError> {
    match ctrl.params.get(name) {
        Some(ops) => Ok(Some(vm::run(ops, ch)?)),
        None => Ok(None),
    }
}

fn param_i32(
    ctrl: &CompiledController,
    name: &str,
    ch: &CharState,
) -> Result<Option<i32>, EvalError> {
    Ok(param(ctrl, name, ch)?.map(|v| v.as_i32()))
}

fn param_f32(
    ctrl: &CompiledController,
    name: &str,
    ch: &CharState,
) -> Result<Option<f32>, EvalError> {
    Ok(param(ctrl, name, ch)?.map(|v| v.as_f32()))
}

/// Executes one compiled controller on `ch` when its triggers pass.
pub fn execute(ctrl: &CompiledController, ch: &mut CharState) -> Result<ExecResult, EvalError> {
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
        "varadd" => {
            let index = param_i32(ctrl, "v", ch)?.unwrap_or(0);
            let value = param_i32(ctrl, "value", ch)?.unwrap_or(0);
            if let Ok(i) = usize::try_from(index) {
                if let Some(slot) = ch.vars.get_mut(i) {
                    *slot = slot.wrapping_add(value);
                }
            }
            Ok(ExecResult::Executed)
        }
        "fvaradd" => {
            let index = param_i32(ctrl, "v", ch)?.unwrap_or(0);
            let value = param_f32(ctrl, "value", ch)?.unwrap_or(0.0);
            if let Ok(i) = usize::try_from(index) {
                if let Some(slot) = ch.fvars.get_mut(i) {
                    *slot += value;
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
        "veladd" => {
            let x = param_f32(ctrl, "x", ch)?.unwrap_or(0.0);
            let y = param_f32(ctrl, "y", ch)?.unwrap_or(0.0);
            ch.vel[0] += x;
            ch.vel[1] += y;
            Ok(ExecResult::Executed)
        }
        "velmul" => {
            let x = param_f32(ctrl, "x", ch)?.unwrap_or(1.0);
            let y = param_f32(ctrl, "y", ch)?.unwrap_or(1.0);
            ch.vel[0] *= x;
            ch.vel[1] *= y;
            Ok(ExecResult::Executed)
        }
        "posset" => {
            let x = param_f32(ctrl, "x", ch)?.unwrap_or(0.0);
            let y = param_f32(ctrl, "y", ch)?.unwrap_or(0.0);
            ch.pos = [x, y];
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

/// Tick-driven simulation over a compiled [`StateTable`].
#[derive(Debug, Clone, Default)]
pub struct Sim {
    pub table: StateTable,
    pub chars: Vec<CharState>,
    pub frame: i32,
}

impl Sim {
    pub fn new(table: StateTable) -> Self {
        Self {
            table,
            chars: Vec::new(),
            frame: 0,
        }
    }

    pub fn add_char(&mut self, ch: CharState) -> usize {
        self.chars.push(ch);
        self.chars.len() - 1
    }

    /// Advances every character by one tick.
    pub fn tick(&mut self) -> Result<(), EvalError> {
        for i in 0..self.chars.len() {
            self.tick_char(i)?;
        }
        self.frame += 1;
        Ok(())
    }

    fn tick_char(&mut self, i: usize) -> Result<(), EvalError> {
        let state_no = self.chars[i].state.no;
        if let Some(state) = self.table.states.get(&state_no) {
            for ctrl in &state.controllers {
                if execute(ctrl, &mut self.chars[i])? == ExecResult::Executed
                    && self.chars[i].pending_state.is_some()
                {
                    break; // a ChangeState stops the remaining controllers of this tick
                }
            }
        }
        let changed = self.chars[i].pending_state.is_some();
        self.chars[i].apply_pending_state();
        if changed {
            self.enter_state(i)?;
        } else {
            self.chars[i].state.time += 1;
            self.chars[i].anim_time += 1;
        }
        Ok(())
    }

    /// Applies the `anim` of the state that was just entered.
    fn enter_state(&mut self, i: usize) -> Result<(), EvalError> {
        let no = self.chars[i].state.no;
        let anim_expr = self.table.states.get(&no).and_then(|s| s.def.anim.clone());
        if let Some(expr) = anim_expr {
            let v = eval(&expr, &self.chars[i])?;
            self.chars[i].anim_no = v.as_i32();
        }
        self.chars[i].anim_time = 0;
        Ok(())
    }
}
