//! Compiled state table and the tick-driven simulation loop.
//!
//! Mirrors the structure of `StateBytecode.run` / `Char.actionRun` in
//! `src/bytecode.go` and `src/char.go` (replay-v100) for the subset of
//! controllers implemented so far: run the controllers of the current state in
//! order, stop at the first `ChangeState`, apply the state change at the end
//! of the tick, otherwise increment the state time. Then advance physics and
//! resolve hitboxes (Clsn1 vs Clsn2 from the AIR animation).

use std::collections::HashMap;

use ikemen_air::{AnimFrame, Animation, AnimationTable};
use ikemen_state::{CharState, HitDefRun};
use ikemen_vm::bytecode::{compile, Op};
use ikemen_vm::{parse_expression, CnsFile, Physics, StateDef, StateType};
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
pub const SUPPORTED_CONTROLLERS: [&str; 14] = [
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
    "hitdef",
];

/// Parameters pre-compiled for each implemented controller. Returns `None`
/// for controllers that are not implemented.
fn wanted_params(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "changestate" => &["value", "ctrl"],
        "varset" | "varadd" | "fvarset" | "fvaradd" => &["v", "value"],
        "velset" | "veladd" | "velmul" => &["x", "y"],
        "posset" | "posadd" => &["x", "y"],
        "lifeadd" | "poweradd" | "ctrlset" => &["value"],
        "hitdef" => &["damage"],
        _ => return None,
    })
}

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
                if let Some(wanted) = wanted_params(&ctrl.name) {
                    for name in wanted {
                        let Some(raw) = ctrl.params.get(name) else {
                            continue;
                        };
                        if raw.is_empty() {
                            continue;
                        }
                        // HitDef damage is a CSV pair ("damage = 20, 5"): the
                        // first value is used until guard damage is ported.
                        let source = if *name == "damage" {
                            raw.split(',').next().unwrap_or("").trim().to_string()
                        } else {
                            raw.to_string()
                        };
                        let expr = parse_expression(&source).map_err(|e| CompileError::Param {
                            state: entry.def.number,
                            controller: ctrl.name.clone(),
                            param: (*name).to_string(),
                            message: e.to_string(),
                        })?;
                        params.insert((*name).to_string(), compile(&expr));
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
        "hitdef" => {
            let damage = param_i32(ctrl, "damage", ch)?.unwrap_or(0);
            ch.hitdef = Some(HitDefRun {
                damage,
                already_hit: false,
            });
            Ok(ExecResult::Executed)
        }
        _ => Ok(ExecResult::Unsupported),
    }
}

fn physics_to_state_type(p: Physics) -> StateType {
    match p {
        Physics::S => StateType::S,
        Physics::C => StateType::C,
        Physics::A => StateType::A,
        Physics::N => StateType::N,
        Physics::U => StateType::U,
    }
}

/// Returns the animation frame displayed at `time` (`animtime`), honoring the
/// loop (`loopstart`/`totaltime`/`looptime`) computed by `ikemen-air`.
pub fn frame_at(anim: &Animation, time: i32) -> Option<&AnimFrame> {
    if anim.frames.is_empty() {
        return None;
    }
    let mut t = time.max(0);
    if anim.totaltime != -1 && anim.looptime > 0 && t >= anim.totaltime {
        t = anim.prelooptime + (t - anim.prelooptime) % anim.looptime;
    }
    let mut acc: i32 = 0;
    for f in &anim.frames {
        let dur = if f.time < 0 { i32::MAX / 2 } else { f.time };
        if t < acc.saturating_add(dur) {
            return Some(f);
        }
        acc = acc.saturating_add(dur);
    }
    anim.frames.last()
}

fn world_boxes(boxes: &[[f32; 4]], pos: [f32; 2], facing: f32) -> Vec<[f32; 4]> {
    boxes
        .iter()
        .map(|b| {
            let (x1, x2) = if facing >= 0.0 {
                (b[0], b[2])
            } else {
                (-b[2], -b[0])
            };
            [pos[0] + x1, pos[1] + b[1], pos[0] + x2, pos[1] + b[3]]
        })
        .collect()
}

fn boxes_overlap(a: &[[f32; 4]], b: &[[f32; 4]]) -> bool {
    a.iter().any(|ra| {
        b.iter()
            .any(|rb| ra[0] < rb[2] && rb[0] < ra[2] && ra[1] < rb[3] && rb[1] < ra[3])
    })
}

/// Reduced camera: horizontal center of the alive characters, clamped to the
/// stage bounds (`camera.go` follow logic, without zoom/vertical logic yet).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub x: f32,
    pub y: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0 }
    }
}

/// Tick-driven simulation over a compiled [`StateTable`].
#[derive(Debug, Clone)]
pub struct Sim {
    pub table: StateTable,
    pub chars: Vec<CharState>,
    pub anims: AnimationTable,
    /// Vertical acceleration for aerial physics (`yaccel`, M.U.G.E.N default 0.44).
    pub gravity: f32,
    pub frame: i32,
    pub camera: Camera,
    /// Horizontal camera clamp `[left, right]`.
    pub stage_bounds: [f32; 2],
    /// Round timer in frames (60 s × 60 fps by default).
    pub round_time: i32,
    /// Set once a side is KO or the timer ran out.
    pub round_over: bool,
    /// Winner index (`None` for a draw or while the round runs).
    pub round_winner: Option<usize>,
    /// Rounds won by each side (indices match `chars`).
    pub round_wins: Vec<u32>,
}

impl Default for Sim {
    fn default() -> Self {
        Self {
            table: StateTable::default(),
            chars: Vec::new(),
            anims: AnimationTable::default(),
            gravity: 0.44,
            frame: 0,
            camera: Camera::default(),
            stage_bounds: [-160.0, 160.0],
            round_time: 60 * 60,
            round_over: false,
            round_winner: None,
            round_wins: Vec::new(),
        }
    }
}

impl Sim {
    pub fn new(table: StateTable) -> Self {
        Self {
            table,
            ..Self::default()
        }
    }

    pub fn add_char(&mut self, ch: CharState) -> usize {
        self.chars.push(ch);
        let idx = self.chars.len() - 1;
        self.round_wins.push(0);
        let _ = self.enter_state(idx);
        idx
    }

    /// Starts a new round: round timer reset, KO flags cleared, both sides
    /// back to state 0 with full state time. Health is not refilled here.
    pub fn start_round(&mut self) {
        self.round_over = false;
        self.round_winner = None;
        self.round_time = 60 * 60;
        for ch in &mut self.chars {
            ch.state.no = 0;
            ch.state.time = 0;
            ch.anim_no = 0;
            ch.anim_time = 0;
            ch.hitdef = None;
            ch.hitstun = 0;
            ch.hitpause = 0;
            ch.pending_state = None;
        }
    }

    /// Advances every character by one tick, then physics and hit resolution.
    pub fn tick(&mut self) -> Result<(), EvalError> {
        for i in 0..self.chars.len() {
            if self.chars[i].hitpause > 0 {
                self.chars[i].hitpause -= 1; // frozen this tick
            } else {
                self.tick_char(i)?;
            }
        }
        self.apply_physics();
        self.resolve_hits();
        self.update_camera();
        self.update_round();
        self.frame += 1;
        Ok(())
    }

    /// Round end check (`fightscreen` logic, reduced): KO gives the round to
    /// the survivor; a timeout gives it to the highest life (draw on a tie).
    fn update_round(&mut self) {
        if self.round_over {
            return;
        }
        if self.round_time > 0 {
            self.round_time -= 1;
        }
        let winner = self.winner().or_else(|| {
            if self.round_time > 0 {
                return None;
            }
            let max_life = self.chars.iter().map(|c| c.life).max().unwrap_or(0);
            let leaders: Vec<usize> = self
                .chars
                .iter()
                .enumerate()
                .filter(|(_, c)| c.life == max_life)
                .map(|(i, _)| i)
                .collect();
            if leaders.len() == 1 {
                Some(leaders[0])
            } else {
                None
            }
        });
        let time_over = self.round_time == 0;
        if winner.is_some() || time_over {
            self.round_over = true;
            self.round_winner = winner;
            if let Some(w) = winner {
                if let Some(slot) = self.round_wins.get_mut(w) {
                    *slot += 1;
                }
            }
        }
    }

    /// Winner index once at least one character is out of life and at most one
    /// is still standing. `None` while the round is still running.
    pub fn winner(&self) -> Option<usize> {
        let mut dead = false;
        let mut alive = None;
        for (i, c) in self.chars.iter().enumerate() {
            if c.life <= 0 {
                dead = true;
            } else {
                alive = Some(i);
            }
        }
        if dead {
            alive
        } else {
            None
        }
    }

    fn update_camera(&mut self) {
        let mut sum = 0.0f32;
        let mut count = 0u32;
        for c in &self.chars {
            if c.life > 0 {
                sum += c.pos[0];
                count += 1;
            }
        }
        if count > 0 {
            let cx = sum / count as f32;
            self.camera.x = cx.clamp(self.stage_bounds[0], self.stage_bounds[1]);
        }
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
            self.chars[i].hitdef = None;
            self.chars[i].hitstun = 0;
            self.enter_state(i)?;
        } else {
            self.chars[i].state.time += 1;
            self.chars[i].anim_time += 1;
        }
        Ok(())
    }

    /// Applies the StateDef of the state that was just entered: state/move
    /// type, physics and `anim`.
    fn enter_state(&mut self, i: usize) -> Result<(), EvalError> {
        let no = self.chars[i].state.no;
        let Some(def) = self.table.states.get(&no).map(|s| s.def.clone()) else {
            return Ok(());
        };
        if let Some(t) = def.state_type {
            self.chars[i].state.change_state_type(t);
        }
        if let Some(m) = def.move_type {
            self.chars[i].state.change_move_type(m);
        }
        if let Some(p) = def.physics {
            self.chars[i].state.physics = physics_to_state_type(p);
        }
        if let Some(expr) = def.anim.clone() {
            let v = eval(&expr, &self.chars[i])?;
            self.chars[i].anim_no = v.as_i32();
        }
        self.chars[i].anim_time = 0;
        Ok(())
    }

    fn apply_physics(&mut self) {
        let gravity = self.gravity;
        for ch in &mut self.chars {
            if ch.hitpause > 0 {
                continue; // frozen while hitpaused
            }
            if ch.hitstun > 0 {
                // Knockback fall: gravity applies regardless of the state's
                // physics until the character lands back on the ground.
                ch.vel[1] += gravity;
                ch.pos[0] += ch.vel[0];
                ch.pos[1] += ch.vel[1];
                if ch.pos[1] >= 0.0 && ch.vel[1] > 0.0 {
                    ch.pos[1] = 0.0;
                    ch.vel = [0.0, 0.0];
                    ch.hitstun = 0;
                    ch.state.prev_no = ch.state.no;
                    ch.state.no = 0;
                    ch.state.time = 0;
                    ch.anim_no = 0;
                    ch.anim_time = 0;
                }
                continue;
            }
            match ch.state.physics {
                StateType::N | StateType::U => {}
                StateType::A => {
                    ch.vel[1] += gravity;
                    ch.pos[0] += ch.vel[0];
                    ch.pos[1] += ch.vel[1];
                    // Ground level is y = 0 in this reduced model.
                    if ch.pos[1] >= 0.0 && ch.vel[1] > 0.0 {
                        ch.pos[1] = 0.0;
                        ch.vel[1] = 0.0;
                    }
                }
                _ => ch.pos[0] += ch.vel[0],
            }
        }
    }

    fn current_frame(&self, ch: &CharState) -> Option<&AnimFrame> {
        let anim = self.anims.get(ch.anim_no)?;
        frame_at(anim, ch.anim_time)
    }

    /// Clsn1 (attacker) vs Clsn2 (defender) hit test. On a hit the defender
    /// takes the HitDef damage and enters state 5000 (simplified hit reaction:
    /// no GetHitVar yet).
    fn resolve_hits(&mut self) {
        let n = self.chars.len();
        for a in 0..n {
            let Some(hd) = self.chars[a].hitdef.clone() else {
                continue;
            };
            if hd.already_hit {
                continue;
            }
            let atk = match self.current_frame(&self.chars[a]) {
                Some(frame) => world_boxes(&frame.clsn1, self.chars[a].pos, self.chars[a].facing),
                None => continue,
            };
            if atk.is_empty() {
                continue;
            }
            for d in 0..n {
                if d == a || self.chars[d].life <= 0 {
                    continue;
                }
                let hurt = match self.current_frame(&self.chars[d]) {
                    Some(frame) => {
                        world_boxes(&frame.clsn2, self.chars[d].pos, self.chars[d].facing)
                    }
                    None => continue,
                };
                if !boxes_overlap(&atk, &hurt) {
                    continue;
                }
                let facing = self.chars[a].facing;
                if let Some(h) = self.chars[a].hitdef.as_mut() {
                    h.already_hit = true;
                }
                // Guard: a guarding defender facing the attacker blocks the hit.
                if self.chars[d].guarding && self.chars[d].facing * facing < 0.0 {
                    self.chars[a].hitpause = 2;
                    let def = &mut self.chars[d];
                    def.hitpause = 2;
                    def.vel[0] = facing; // small block pushback
                    continue;
                }
                // Corner push: if the defender is already at the wall, the
                // attacker takes the pushback instead.
                let projected = self.chars[d].pos[0] + facing * 16.0;
                let [left, right] = self.stage_bounds;
                if projected < left || projected > right {
                    let excess = if projected < left {
                        left - projected
                    } else {
                        projected - right
                    };
                    self.chars[a].pos[0] -= facing * excess;
                }
                self.chars[a].hitpause = 3;
                let def = &mut self.chars[d];
                def.life = def.life.saturating_sub(hd.damage);
                def.state.prev_no = def.state.no;
                def.state.no = 5000;
                def.state.time = 0;
                def.anim_no = 5000;
                def.anim_time = 0;
                def.vel = [facing * 2.0, -4.0];
                def.hitdef = None;
                def.hitstun = 12;
                def.hitpause = 3;
                break;
            }
        }
    }
}
