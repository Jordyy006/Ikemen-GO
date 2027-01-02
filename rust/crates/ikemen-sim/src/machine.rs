//! Compiled state table and the tick-driven simulation loop.
//!
//! Mirrors the structure of `StateBytecode.run` / `Char.actionRun` in
//! `src/bytecode.go` and `src/char.go` (replay-v100) for the subset of
//! controllers implemented so far: run the controllers of the current state in
//! order, stop at the first `ChangeState`, apply the state change at the end
//! of the tick, otherwise increment the state time. Then advance physics and
//! resolve hitboxes (Clsn1 vs Clsn2 from the AIR animation).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use ikemen_air::{frame_at, frame_index_at, AnimFrame, AnimationTable};
use ikemen_state::{CharState, Entity, EntityKind, GameState, HitBySlot, HitDefRun, RoundState};
use ikemen_vm::bytecode::{compile, Op};
use ikemen_vm::{parse_expression, CnsFile, MoveType, Physics, StateDef, StateType};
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
    /// Multi-value (CSV) parameters, each element compiled as its own
    /// expression (`VarRandom range = 10, 20`, `HitDef damage = 20, 5`, ...).
    pub params_csv: HashMap<String, Vec<Vec<Op>>>,
    /// Raw parameter strings (for controllers that take literal keywords).
    pub raw_params: HashMap<String, String>,
    pub persistent: i32,
    /// Run this controller while the character is in hit pause.
    pub ignore_hit_pause: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledState {
    pub def: StateDef,
    pub controllers: Vec<CompiledController>,
}

/// All states of one or more compiled CNS files.
#[derive(Debug, Clone, Default)]
pub struct StateTable {
    pub states: HashMap<i32, Arc<CompiledState>>,
    /// Unsupported parameter expressions found while compiling, kept so
    /// loading real characters reports gaps instead of failing silently.
    pub warnings: BTreeSet<String>,
}

/// Controllers implemented by [`execute`].
pub const SUPPORTED_CONTROLLERS: [&str; 154] = [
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
    "changeanim",
    "gravity",
    "turn",
    "null",
    "lifeset",
    "powerset",
    "selfstate",
    "changeanim2",
    "varrangeset",
    "posfreeze",
    "statetypeset",
    "sprpriority",
    "redlifeadd",
    "redlifeset",
    "guardpointsadd",
    "guardpointsset",
    "dizzypointsadd",
    "dizzypointsset",
    "hitadd",
    "scoreadd",
    "angleset",
    "angleadd",
    "anglemul",
    "attackdist",
    "attackmulset",
    "defencemulset",
    "groundleveloffset",
    "hitvelset",
    "hitfallset",
    "hitfallvel",
    "movehitreset",
    "assertspecial",
    "playerpush",
    "screenbound",
    "offset",
    "depth",
    "targetadd",
    "targetdrop",
    "targetlifeadd",
    "targetpoweradd",
    "targetveladd",
    "targetvelset",
    "targetstate",
    "targetfacing",
    "targetdizzypointsadd",
    "targetguardpointsadd",
    "targetredlifeadd",
    "targetscoreadd",
    "varrandom",
    "roundtimeadd",
    "roundtimeset",
    "width",
    "height",
    "trans",
    "remappal",
    "afterimage",
    "afterimagetime",
    "allpalfx",
    "angledraw",
    "appendtoclipboard",
    "assertanalogvector",
    "assertcommand",
    "assertinput",
    "bgpalfx",
    "bindtoparent",
    "bindtoroot",
    "bindtotarget",
    "cameractrl",
    "changemovelist",
    "clearclipboard",
    "createplatform",
    "destroyself",
    "dialogue",
    "displaytoclipboard",
    "dizzyset",
    "envcolor",
    "envshake",
    "explod",
    "explodbindtime",
    "fallenvshake",
    "forcefeedback",
    "gamemakeanim",
    "gethitvarset",
    "guardbreakset",
    "helper",
    "hitby",
    "hitfalldamage",
    "hitoverride",
    "lifebaraction",
    "loadfile",
    "loadstate",
    "makedust",
    "mapreset",
    "mapset",
    "zsslet",
    "zsssysvarset",
    "matchrestart",
    "modifybgctrl",
    "modifybgctrl3d",
    "modifybgm",
    "modifyexplod",
    "modifyhitdef",
    "modifyplayer",
    "modifyprojectile",
    "modifyreflection",
    "modifyreversaldef",
    "modifyshadow",
    "modifysnd",
    "modifystagebg",
    "modifystagevar",
    "modifytext",
    "nothitby",
    "overrideclsn",
    "palfx",
    "pause",
    "playbgm",
    "playsnd",
    "printtoconsole",
    "projectile",
    "remapsprite",
    "removeexplod",
    "removetext",
    "reversaldef",
    "savefile",
    "savestate",
    "shaderset",
    "shiftinput",
    "sndpan",
    "statedef",
    "stopsnd",
    "storyboard",
    "superpause",
    "tagin",
    "tagout",
    "targetbind",
    "text",
    "transformclsn",
    "transformsprite",
    "victoryquote",
    "zoom",
];

/// Parameters pre-compiled for each implemented controller. Returns `None`
/// for controllers that are not implemented.
fn wanted_params(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "changestate" | "selfstate" => &["value", "ctrl"],
        "varset" | "varadd" | "fvarset" | "fvaradd" => &["v", "value"],
        "velset" | "veladd" | "velmul" => &["x", "y"],
        "posset" | "posadd" => &["x", "y"],
        "lifeadd" | "poweradd" | "ctrlset" => &["value"],
        "hitdef" => &[
            "damage",
            "hittime",
            "fall",
            "pausetime",
            "air.velocity",
            "ground.velocity",
        ],
        "hitby" | "nothitby" => &["time", "playerno", "playerid", "slot", "stack"],
        "changeanim" | "changeanim2" | "lifeset" | "powerset" => &["value"],
        "varrangeset" => &["value", "fvalue", "first", "last"],
        "gravity" | "turn" | "null" | "depth" | "hitfallvel" | "movehitreset" | "statetypeset" => {
            &[]
        }
        "posfreeze" | "sprpriority" | "redlifeadd" | "redlifeset" | "guardpointsadd"
        | "guardpointsset" | "dizzypointsadd" | "dizzypointsset" | "hitadd" | "scoreadd"
        | "angleset" | "angleadd" | "anglemul" | "attackdist" | "attackmulset"
        | "defencemulset" | "groundleveloffset" | "hitfallset" | "playerpush" | "screenbound"
        | "assertspecial" => &["value"],
        "hitvelset" => &["x", "y"],
        "offset" => &["x", "y"],
        "targetadd" => &["playerid"],
        "targetdrop" => &["excludeid"],
        "targetlifeadd"
        | "targetpoweradd"
        | "targetdizzypointsadd"
        | "targetguardpointsadd"
        | "targetredlifeadd"
        | "targetscoreadd"
        | "targetstate"
        | "targetfacing" => &["id", "value"],
        "targetveladd" | "targetvelset" => &["id", "x", "y"],
        "varrandom" => &["v", "range"],
        "zsslet" => &["value"],
        "zsssysvarset" => &["v", "value"],
        "mapset" => &["value"],
        "roundtimeadd" | "roundtimeset" | "trans" => &["value"],
        "width" | "height" | "remappal" => &[],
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
                let mut params_csv: HashMap<String, Vec<Vec<Op>>> = HashMap::new();
                if let Some(wanted) = wanted_params(&ctrl.name) {
                    for name in wanted {
                        let Some(raw) = ctrl.params.get(name) else {
                            continue;
                        };
                        if raw.is_empty() {
                            continue;
                        }
                        let arity = csv_arity(&ctrl.name, name);
                        let sources = if arity > 1 {
                            split_csv_params(raw, arity)
                        } else {
                            // Single-value params ignore trailing CSV values
                            // until those components are implemented, without
                            // splitting commas inside `ifelse(...)` or ranges.
                            vec![split_csv_params(raw, 2)
                                .into_iter()
                                .next()
                                .unwrap_or_default()]
                        };
                        let mut compiled = Vec::with_capacity(sources.len());
                        for source in sources {
                            let normalized = ikemen_vm::normalize_expr(&source);
                            match parse_expression(&normalized) {
                                Ok(expr) => compiled.push(compile(&expr)),
                                Err(e) => {
                                    table.warnings.insert(format!(
                                        "state {} {}.{}: {} ({})",
                                        entry.def.number, ctrl.name, name, e, normalized
                                    ));
                                    continue;
                                }
                            }
                        }
                        if arity > 1 {
                            params_csv.insert((*name).to_string(), compiled.clone());
                        }
                        if let Some(first) = compiled.into_iter().next() {
                            params.insert((*name).to_string(), first);
                        }
                    }
                }
                controllers.push(CompiledController {
                    name: ctrl.name.clone(),
                    triggers,
                    params,
                    params_csv,
                    raw_params: ctrl.params.entries.clone(),
                    persistent: ctrl.persistent,
                    ignore_hit_pause: ctrl.ignore_hit_pause.unwrap_or(false),
                });
            }
            let number = entry.def.number;
            let compiled = Arc::new(CompiledState {
                def: entry.def.clone(),
                controllers,
            });
            match table.states.entry(number) {
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(compiled);
                }
                // File boundaries and negative-state merging are handled
                // by CnsFile::merge_file before bytecode compilation. Any
                // remaining duplicate is therefore first-definition-wins.
                std::collections::hash_map::Entry::Occupied(_) => {}
            }
        }
        Ok(table)
    }

    pub fn get(&self, number: i32) -> Option<&CompiledState> {
        self.states.get(&number).map(Arc::as_ref)
    }
}

/// Maximum number of comma-separated expressions a parameter accepts, as
/// declared by `paramValue(..., VT_Int, N, ...)` in `compiler_functions.go`.
fn csv_arity(controller: &str, param: &str) -> usize {
    match (controller, param) {
        ("varrandom", "range")
        | ("hitdef", "damage")
        | ("hitdef", "pausetime")
        | ("hitdef", "air.velocity")
        | ("hitdef", "ground.velocity") => 2,
        _ => 1,
    }
}

/// Splits a parameter at top-level commas (ignoring commas inside `()` and
/// string literals), up to `limit` expressions.
fn split_csv_params(raw: &str, limit: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut start = 0usize;
    for (i, c) in raw.char_indices() {
        match c {
            '"' => in_str = !in_str,
            '(' | '[' if !in_str => depth += 1,
            ')' | ']' if !in_str => depth -= 1,
            ',' if !in_str && depth == 0 && parts.len() + 1 < limit => {
                parts.push(raw[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = raw[start..].trim();
    if !tail.is_empty() || parts.is_empty() {
        parts.push(tail.to_string());
    }
    parts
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
    Ok(check_triggers(
        ctrl,
        ch,
        &vm::RedirectContext::default(),
        &mut BTreeSet::new(),
    ))
}

fn check_triggers(
    ctrl: &CompiledController,
    ch: &CharState,
    redirects: &vm::RedirectContext<'_>,
    warnings: &mut BTreeSet<String>,
) -> bool {
    let mut holds = |ops: &[Op]| match vm::run_with_redirects(ops, ch, redirects) {
        Ok(v) => v.truthy(),
        Err(e) => {
            warnings.insert(e.to_string());
            false
        }
    };
    for t in ctrl.triggers.iter().filter(|t| t.number == 0) {
        if !holds(&t.ops) {
            return false;
        }
    }
    let numbered: Vec<_> = ctrl.triggers.iter().filter(|t| t.number > 0).collect();
    let mut i = 0;
    while i < numbered.len() {
        let number = numbered[i].number;
        let mut group_ok = true;
        while i < numbered.len() && numbered[i].number == number {
            if !holds(&numbered[i].ops) {
                group_ok = false;
            }
            i += 1;
        }
        if group_ok {
            return true;
        }
    }
    false
}

fn param_i32_with_redirects(
    ctrl: &CompiledController,
    name: &str,
    ch: &CharState,
    redirects: &vm::RedirectContext<'_>,
) -> Result<Option<i32>, EvalError> {
    match ctrl.params.get(name) {
        Some(ops) => Ok(Some(vm::run_with_redirects(ops, ch, redirects)?.as_i32())),
        None => Ok(None),
    }
}

fn param_f32_with_redirects(
    ctrl: &CompiledController,
    name: &str,
    ch: &CharState,
    redirects: &vm::RedirectContext<'_>,
) -> Result<Option<f32>, EvalError> {
    match ctrl.params.get(name) {
        Some(ops) => Ok(Some(vm::run_with_redirects(ops, ch, redirects)?.as_f32())),
        None => Ok(None),
    }
}

/// Raw (non-expression) integer parameter, used by auxiliary controllers.
fn raw_i32(ctrl: &CompiledController, name: &str) -> Option<i32> {
    ctrl.raw_params
        .get(name)
        .and_then(|s| s.trim().parse::<i32>().ok())
}

fn raw_f32(ctrl: &CompiledController, name: &str) -> Option<f32> {
    ctrl.raw_params
        .get(name)
        .and_then(|s| s.trim().parse::<f32>().ok())
}

/// First present raw parameter among `names`.
fn first_raw<'a>(ctrl: &'a CompiledController, names: &[&str]) -> Option<&'a String> {
    names.iter().find_map(|n| ctrl.raw_params.get(*n))
}

/// Executes one compiled controller on `ch` when its triggers pass.
pub fn execute(ctrl: &CompiledController, ch: &mut CharState) -> Result<ExecResult, EvalError> {
    if !triggers_pass(ctrl, ch)? {
        return Ok(ExecResult::Skipped);
    }
    apply(ctrl, ch)
}

/// Runs the controller itself, triggers already checked.
fn apply(ctrl: &CompiledController, ch: &mut CharState) -> Result<ExecResult, EvalError> {
    apply_with_redirects(ctrl, ch, &vm::RedirectContext::default())
}

fn apply_with_redirects(
    ctrl: &CompiledController,
    ch: &mut CharState,
    redirects: &vm::RedirectContext<'_>,
) -> Result<ExecResult, EvalError> {
    match ctrl.name.as_str() {
        // Without custom states from throws, SelfState and ChangeAnim2 behave
        // like ChangeState and ChangeAnim.
        "changestate" | "selfstate" => {
            let target = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            if let Some(c) = param_i32_with_redirects(ctrl, "ctrl", ch, redirects)? {
                ch.ctrl = c != 0;
            }
            ch.pending_state = Some(target);
            Ok(ExecResult::Executed)
        }
        "varset" => {
            let index = param_i32_with_redirects(ctrl, "v", ch, redirects)?.unwrap_or(0);
            let value = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            if let Ok(i) = usize::try_from(index) {
                if let Some(slot) = ch.vars.get_mut(i) {
                    *slot = value;
                }
            }
            Ok(ExecResult::Executed)
        }
        "fvarset" => {
            let index = param_i32_with_redirects(ctrl, "v", ch, redirects)?.unwrap_or(0);
            let value = param_f32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0.0);
            if let Ok(i) = usize::try_from(index) {
                if let Some(slot) = ch.fvars.get_mut(i) {
                    *slot = value;
                }
            }
            Ok(ExecResult::Executed)
        }
        "varadd" => {
            let index = param_i32_with_redirects(ctrl, "v", ch, redirects)?.unwrap_or(0);
            let value = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            if let Ok(i) = usize::try_from(index) {
                if let Some(slot) = ch.vars.get_mut(i) {
                    *slot = slot.wrapping_add(value);
                }
            }
            Ok(ExecResult::Executed)
        }
        "fvaradd" => {
            let index = param_i32_with_redirects(ctrl, "v", ch, redirects)?.unwrap_or(0);
            let value = param_f32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0.0);
            if let Ok(i) = usize::try_from(index) {
                if let Some(slot) = ch.fvars.get_mut(i) {
                    *slot += value;
                }
            }
            Ok(ExecResult::Executed)
        }
        "velset" => {
            // Only the components that are written change.
            let x = param_f32_with_redirects(ctrl, "x", ch, redirects)?;
            let y = param_f32_with_redirects(ctrl, "y", ch, redirects)?;
            ch.vel = [x.unwrap_or(ch.vel[0]), y.unwrap_or(ch.vel[1])];
            Ok(ExecResult::Executed)
        }
        "veladd" => {
            let x = param_f32_with_redirects(ctrl, "x", ch, redirects)?.unwrap_or(0.0);
            let y = param_f32_with_redirects(ctrl, "y", ch, redirects)?.unwrap_or(0.0);
            ch.vel[0] += x;
            ch.vel[1] += y;
            Ok(ExecResult::Executed)
        }
        "velmul" => {
            let x = param_f32_with_redirects(ctrl, "x", ch, redirects)?.unwrap_or(1.0);
            let y = param_f32_with_redirects(ctrl, "y", ch, redirects)?.unwrap_or(1.0);
            ch.vel[0] *= x;
            ch.vel[1] *= y;
            Ok(ExecResult::Executed)
        }
        "posset" => {
            let x = param_f32_with_redirects(ctrl, "x", ch, redirects)?;
            let y = param_f32_with_redirects(ctrl, "y", ch, redirects)?;
            ch.pos = [x.unwrap_or(ch.pos[0]), y.unwrap_or(ch.pos[1])];
            Ok(ExecResult::Executed)
        }
        "posadd" => {
            let x = param_f32_with_redirects(ctrl, "x", ch, redirects)?.unwrap_or(0.0);
            let y = param_f32_with_redirects(ctrl, "y", ch, redirects)?.unwrap_or(0.0);
            ch.pos[0] += x * ch.facing;
            ch.pos[1] += y;
            Ok(ExecResult::Executed)
        }
        "lifeadd" => {
            let v = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            ch.life = ch.life.wrapping_add(v);
            Ok(ExecResult::Executed)
        }
        "poweradd" => {
            let v = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            ch.power = ch.power.wrapping_add(v);
            Ok(ExecResult::Executed)
        }
        "ctrlset" => {
            let v = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            ch.ctrl = v != 0;
            Ok(ExecResult::Executed)
        }
        "changeanim" | "changeanim2" => {
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.anim_no = v;
                // The tick increments anim_time afterwards, landing on 0.
                ch.anim_time = -1;
            }
            Ok(ExecResult::Executed)
        }
        "varrangeset" => {
            let first = param_i32_with_redirects(ctrl, "first", ch, redirects)?
                .unwrap_or(0)
                .max(0) as usize;
            let last =
                param_i32_with_redirects(ctrl, "last", ch, redirects)?.map(|v| v.max(0) as usize);
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                let end = last.map_or(ch.vars.len(), |l| (l + 1).min(ch.vars.len()));
                if let Some(range) = ch.vars.get_mut(first..end) {
                    range.fill(v);
                }
            }
            if let Some(v) = param_f32_with_redirects(ctrl, "fvalue", ch, redirects)? {
                let end = last.map_or(ch.fvars.len(), |l| (l + 1).min(ch.fvars.len()));
                if let Some(range) = ch.fvars.get_mut(first..end) {
                    range.fill(v);
                }
            }
            Ok(ExecResult::Executed)
        }
        "gravity" => {
            ch.vel[1] += DEFAULT_YACCEL;
            Ok(ExecResult::Executed)
        }
        "turn" => {
            ch.facing = -ch.facing;
            Ok(ExecResult::Executed)
        }
        "null" => Ok(ExecResult::Executed),
        "lifeset" => {
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.life = v.max(0);
            }
            Ok(ExecResult::Executed)
        }
        "powerset" => {
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.power = v.max(0);
            }
            Ok(ExecResult::Executed)
        }
        "hitdef" => {
            let damage = param_i32_with_redirects(ctrl, "damage", ch, redirects)?.unwrap_or(0);
            // The second damage component is an expression too (not a
            // literal-only CSV field). Evaluate its compiled form so values
            // such as `var(3)` and `ifelse(...)` behave like the first
            // component and are evaluated in the attacker's state context.
            let guard_damage = match ctrl.params_csv.get("damage").map(Vec::as_slice) {
                Some([_, guard]) => vm::run(guard, ch)?.as_i32(),
                _ => 0,
            };
            let hittime = param_i32_with_redirects(ctrl, "hittime", ch, redirects)?
                .unwrap_or(12)
                .max(0);
            let fall = param_i32_with_redirects(ctrl, "fall", ch, redirects)?.unwrap_or(0) != 0;
            let pauses = match ctrl.params_csv.get("pausetime").map(Vec::as_slice) {
                Some([attacker, defender]) => [
                    vm::run(attacker, ch)?.as_i32().max(0),
                    vm::run(defender, ch)?.as_i32().max(0),
                ],
                Some([attacker]) => {
                    let value = vm::run(attacker, ch)?.as_i32().max(0);
                    [value, value]
                }
                _ => [3, 3],
            };
            let flag = |name: &str, default: &str| -> String {
                ctrl.raw_params
                    .get(name)
                    .map(|s| s.trim().to_ascii_uppercase())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| default.to_string())
            };
            let parse_vel = |name: &str| -> Result<Option<[f32; 2]>, EvalError> {
                match ctrl.params_csv.get(name).map(Vec::as_slice) {
                    Some([x, y]) => Ok(Some([vm::run(x, ch)?.as_f32(), vm::run(y, ch)?.as_f32()])),
                    _ => Ok(None),
                }
            };
            ch.move_contact_time = 0;
            ch.move_contact_type = 0;
            ch.hit_count = 0;
            ch.uniq_hit_count = 0;
            ch.guard_count = 0;
            ch.hitdef = Some(HitDefRun {
                damage,
                guard_damage,
                already_hit: false,
                hittime,
                fall,
                pause_attacker: pauses[0],
                pause_defender: pauses[1],
                hitflag: flag("hitflag", "MAF"),
                guardflag: flag("guardflag", "MA"),
                air_velocity: parse_vel("air.velocity")?.unwrap_or([2.0, -4.0]),
                ground_velocity: parse_vel("ground.velocity")?.unwrap_or([2.0, -4.0]),
                attr: ctrl
                    .raw_params
                    .get("attr")
                    .map(|s| s.trim().to_ascii_uppercase())
                    .unwrap_or_default(),
            });
            Ok(ExecResult::Executed)
        }
        "posfreeze" => {
            ch.pos_freeze =
                param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(1) != 0;
            Ok(ExecResult::Executed)
        }
        "statetypeset" => {
            if let Some(v) = ctrl.raw_params.get("statetype") {
                if let Some(t) = parse_state_type(v) {
                    ch.state.change_state_type(t);
                }
            }
            if let Some(v) = ctrl.raw_params.get("movetype") {
                if let Some(m) = parse_move_type(v) {
                    ch.state.change_move_type(m);
                }
            }
            if let Some(v) = ctrl.raw_params.get("physics") {
                if let Some(p) = parse_physics(v) {
                    ch.state.physics = physics_to_state_type(p);
                }
            }
            Ok(ExecResult::Executed)
        }
        "sprpriority" => {
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.spr_priority = v;
            }
            Ok(ExecResult::Executed)
        }
        "redlifeadd" => {
            let v = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            ch.red_life = ch.red_life.wrapping_add(v);
            Ok(ExecResult::Executed)
        }
        "redlifeset" => {
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.red_life = v;
            }
            Ok(ExecResult::Executed)
        }
        "guardpointsadd" => {
            let v = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            ch.guard_points = ch.guard_points.wrapping_add(v);
            Ok(ExecResult::Executed)
        }
        "guardpointsset" => {
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.guard_points = v;
            }
            Ok(ExecResult::Executed)
        }
        "dizzypointsadd" => {
            let v = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            ch.dizzy_points = ch.dizzy_points.wrapping_add(v);
            Ok(ExecResult::Executed)
        }
        "dizzypointsset" => {
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.dizzy_points = v;
            }
            Ok(ExecResult::Executed)
        }
        "hitadd" => {
            let v = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            ch.hit_count = ch.hit_count.wrapping_add(v);
            Ok(ExecResult::Executed)
        }
        "scoreadd" => {
            let v = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            ch.score = ch.score.wrapping_add(v);
            Ok(ExecResult::Executed)
        }
        "angleset" => {
            if let Some(v) = param_f32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.angle = v;
            }
            Ok(ExecResult::Executed)
        }
        "angleadd" => {
            ch.angle += param_f32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0.0);
            Ok(ExecResult::Executed)
        }
        "anglemul" => {
            ch.angle *= param_f32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(1.0);
            Ok(ExecResult::Executed)
        }
        "attackdist" => {
            if let Some(v) = param_f32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.attack_dist = v;
            }
            Ok(ExecResult::Executed)
        }
        "attackmulset" => {
            if let Some(v) = param_f32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.attack_mult = v;
            }
            Ok(ExecResult::Executed)
        }
        "defencemulset" => {
            if let Some(v) = param_f32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.defence_mult = v;
            }
            Ok(ExecResult::Executed)
        }
        "groundleveloffset" => {
            if let Some(v) = param_f32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.ground_level_offset = v;
            }
            Ok(ExecResult::Executed)
        }
        "hitvelset" => {
            let x = param_i32_with_redirects(ctrl, "x", ch, redirects)?.unwrap_or(1) != 0;
            let y = param_i32_with_redirects(ctrl, "y", ch, redirects)?.unwrap_or(1) != 0;
            if x {
                ch.vel[0] = ch.hit_vel[0];
            }
            if y {
                ch.vel[1] = ch.hit_vel[1];
            }
            Ok(ExecResult::Executed)
        }
        "hitfallset" => {
            let v = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(-1);
            if v >= 0 {
                ch.fall = v != 0;
            }
            Ok(ExecResult::Executed)
        }
        "hitfallvel" => Ok(ExecResult::Executed), // reduced: no fall velocity table yet
        "movehitreset" => {
            ch.hitdef = None;
            ch.move_contact_time = 0;
            ch.move_contact_type = 0;
            Ok(ExecResult::Executed)
        }
        "assertspecial" => Ok(ExecResult::Executed), // flags not modelled yet
        "playerpush" => {
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.push_enabled = v != 0;
            }
            Ok(ExecResult::Executed)
        }
        "screenbound" => {
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.screen_bound = v != 0;
            }
            Ok(ExecResult::Executed)
        }
        "offset" => {
            if let Some(x) = param_f32_with_redirects(ctrl, "x", ch, redirects)? {
                ch.offset[0] = x;
            }
            if let Some(y) = param_f32_with_redirects(ctrl, "y", ch, redirects)? {
                ch.offset[1] = y;
            }
            Ok(ExecResult::Executed)
        }
        "depth" => Ok(ExecResult::Executed), // z-depth is not modelled in the 2D loop yet
        "varrandom" => {
            let v = param_i32_with_redirects(ctrl, "v", ch, redirects)?.unwrap_or(0);
            // `paramValue(..., "range", VT_Int, 2, false)` in Go: one value is
            // the upper bound [0, n], two values are [min, max].
            let (min, max) = match ctrl.params_csv.get("range").map(Vec::as_slice) {
                Some([lo, hi]) => (vm::run(lo, ch)?.as_i32(), vm::run(hi, ch)?.as_i32()),
                Some([hi]) => (0, vm::run(hi, ch)?.as_i32()),
                _ => (0, 1000),
            };
            let mut rng = ikemen_core::Rng::new(ch.var_seed);
            let r = rng.rand(min, max.max(min));
            ch.var_seed = rng.seed();
            if let Ok(i) = usize::try_from(v) {
                if let Some(slot) = ch.vars.get_mut(i) {
                    *slot = r;
                }
            }
            Ok(ExecResult::Executed)
        }
        "roundtimeadd" => {
            let v = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            ch.pending_round_time_add = ch.pending_round_time_add.wrapping_add(v);
            Ok(ExecResult::Executed)
        }
        "roundtimeset" => {
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.pending_round_time_set = Some(v);
            }
            Ok(ExecResult::Executed)
        }
        "trans" => {
            if let Some(v) = param_i32_with_redirects(ctrl, "value", ch, redirects)? {
                ch.trans = v;
            }
            Ok(ExecResult::Executed)
        }
        "width" => {
            let name = if ctrl.raw_params.contains_key("player") {
                "player"
            } else {
                "value"
            };
            if let Some(raw) = ctrl.raw_params.get(name) {
                let mut it = raw.split(',').filter_map(|p| p.trim().parse::<f32>().ok());
                if let Some(front) = it.next() {
                    let back = it.next().unwrap_or(front);
                    ch.size_width = [front, back];
                }
            }
            Ok(ExecResult::Executed)
        }
        "height" => {
            if let Some(raw) = ctrl.raw_params.get("value") {
                let mut it = raw.split(',').filter_map(|p| p.trim().parse::<f32>().ok());
                if let Some(top) = it.next() {
                    let bottom = it.next().unwrap_or(0.0);
                    ch.size_height = [top, bottom];
                }
            }
            Ok(ExecResult::Executed)
        }
        "remappal" => {
            // `source = 1, 1` / `dest = 1, 3`: palette group and index; the
            // palette index is the second value.
            let pair = |name: &str| -> Option<i32> {
                let raw = ctrl.raw_params.get(name)?;
                let parts: Vec<&str> = raw.split(',').collect();
                parts
                    .get(1)
                    .or_else(|| parts.first())
                    .and_then(|p| p.trim().parse::<i32>().ok())
            };
            if let (Some(s), Some(d)) = (pair("source"), pair("dest")) {
                ch.pal_remap = Some((s, d));
            }
            Ok(ExecResult::Executed)
        }
        "afterimagetime" => {
            ch.ext.afterimage_time = raw_i32(ctrl, "value").unwrap_or(0);
            Ok(ExecResult::Executed)
        }
        "angledraw" => {
            ch.ext.angle_draw = true;
            Ok(ExecResult::Executed)
        }
        "appendtoclipboard" | "displaytoclipboard" | "printtoconsole" | "dialogue" | "text" => {
            if let Some(v) = first_raw(ctrl, &["value", "text", "msg", "caption"]) {
                ch.ext.clipboard.push(v.clone());
            }
            Ok(ExecResult::Executed)
        }
        "clearclipboard" => {
            ch.ext.clipboard.clear();
            Ok(ExecResult::Executed)
        }
        "destroyself" => {
            ch.ext.destroy = true;
            Ok(ExecResult::Executed)
        }
        "envshake" | "fallenvshake" => {
            ch.ext.env_shake = raw_i32(ctrl, "time")
                .or_else(|| raw_i32(ctrl, "value"))
                .unwrap_or(0);
            Ok(ExecResult::Executed)
        }
        "hitby" | "nothitby" => {
            let legacy_value = ctrl.raw_params.get("value");
            let legacy_value2 = ctrl.raw_params.get("value2");
            let (slot_index, attr_raw) = if let Some(value) = legacy_value {
                (Some(0usize), Some(value.as_str()))
            } else if let Some(value2) = legacy_value2 {
                (Some(1usize), Some(value2.as_str()))
            } else {
                let index = param_i32_with_redirects(ctrl, "slot", ch, redirects)?
                    .map(|value| value.max(0) as usize)
                    .map(|value| if value >= 8 { 0 } else { value });
                (index, ctrl.raw_params.get("attr").map(String::as_str))
            };

            let time = param_i32_with_redirects(ctrl, "time", ch, redirects)?.unwrap_or(1);
            let player_no = param_i32_with_redirects(ctrl, "playerno", ch, redirects)?
                .filter(|value| *value > 0)
                .and_then(|value| usize::try_from(value - 1).ok());
            let player_id = param_i32_with_redirects(ctrl, "playerid", ch, redirects)?
                .filter(|value| *value >= 0);
            let stack = param_i32_with_redirects(ctrl, "stack", ch, redirects)?.unwrap_or(0) != 0;
            let attr = attr_raw
                .map(|value| value.trim().trim_matches('"').to_ascii_uppercase())
                .filter(|value| !value.is_empty());

            // The original controller requires at least one filter parameter.
            if attr.is_some() || player_no.is_some() || player_id.is_some() {
                if let Some(index) = slot_index {
                    ch.hit_by[index] = HitBySlot {
                        attr,
                        time,
                        not: ctrl.name == "nothitby",
                        player_no,
                        player_id,
                        stack,
                    };
                }
            }
            Ok(ExecResult::Executed)
        }
        "pause" => {
            ch.ext.pause = raw_i32(ctrl, "time")
                .or_else(|| raw_i32(ctrl, "value"))
                .unwrap_or(0);
            Ok(ExecResult::Executed)
        }
        "superpause" => {
            ch.ext.super_pause = raw_i32(ctrl, "time")
                .or_else(|| raw_i32(ctrl, "value"))
                .unwrap_or(0);
            Ok(ExecResult::Executed)
        }
        "zoom" => {
            ch.ext.zoom = raw_f32(ctrl, "value").unwrap_or(1.0);
            Ok(ExecResult::Executed)
        }
        "mapset" => {
            if let Some(key) = first_raw(ctrl, &["map", "name"]) {
                let key = key.trim().trim_matches('"').to_string();
                let value = param_i32_with_redirects(ctrl, "value", ch, redirects)?
                    .or_else(|| raw_i32(ctrl, "value"))
                    .unwrap_or(0);
                ch.ext.map.insert(key, value);
            }
            Ok(ExecResult::Executed)
        }
        "zsslet" => {
            if let Some(name) = first_raw(ctrl, &["name"]) {
                let value = param_f32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0.0);
                ch.locals.insert(name.trim().to_ascii_lowercase(), value);
            }
            Ok(ExecResult::Executed)
        }
        "zsssysvarset" => {
            let index = param_i32_with_redirects(ctrl, "v", ch, redirects)?.unwrap_or(0);
            let value = param_i32_with_redirects(ctrl, "value", ch, redirects)?.unwrap_or(0);
            ch.sysvars.insert(index, value);
            Ok(ExecResult::Executed)
        }
        "mapreset" => {
            ch.ext.map.clear();
            Ok(ExecResult::Executed)
        }
        "playsnd" => {
            if let Some(v) = first_raw(ctrl, &["value"]) {
                let mut it = v.split(',').filter_map(|p| p.trim().parse::<i32>().ok());
                if let (Some(g), Some(n)) = (it.next(), it.next()) {
                    ch.ext.sound = Some((g, n));
                }
            }
            Ok(ExecResult::Executed)
        }
        "stopsnd" => {
            ch.ext.sound = None;
            Ok(ExecResult::Executed)
        }
        "bindtoparent" | "bindtoroot" | "bindtotarget" => {
            ch.ext.bind_to = Some(match ctrl.name.as_str() {
                "bindtoparent" => -1,
                "bindtoroot" => -2,
                _ => -3,
            });
            Ok(ExecResult::Executed)
        }
        "assertcommand" | "assertinput" | "assertanalogvector" => {
            let label = first_raw(ctrl, &["command", "value", "name"])
                .cloned()
                .unwrap_or_else(|| ctrl.name.clone());
            ch.ext.asserts.push(label);
            Ok(ExecResult::Executed)
        }
        "explod" | "helper" | "projectile" | "makedust" | "gamemakeanim" | "createplatform" => {
            let kind = match ctrl.name.as_str() {
                "helper" => EntityKind::Helper,
                "projectile" => EntityKind::Projectile,
                _ => EntityKind::Explod,
            };
            let anim = raw_i32(ctrl, "anim")
                .or_else(|| raw_i32(ctrl, "projanim"))
                .unwrap_or(0);
            let parse_pair = |name: &str| -> Option<[f32; 2]> {
                let raw = ctrl.raw_params.get(name)?;
                let mut it = raw.split(',').filter_map(|p| p.trim().parse::<f32>().ok());
                Some([it.next()?, it.next().unwrap_or(0.0)])
            };
            let pos = parse_pair("pos").unwrap_or([0.0, 0.0]);
            let vel = parse_pair("vel")
                .or_else(|| parse_pair("velocity"))
                .unwrap_or([0.0, 0.0]);
            let life = raw_i32(ctrl, "projremovetime")
                .or_else(|| raw_i32(ctrl, "removetime"))
                .unwrap_or(if kind == EntityKind::Helper { -1 } else { 60 });
            let damage = raw_i32(ctrl, "damage").unwrap_or(0);
            ch.ext.spawn_queue.push(Entity {
                kind,
                owner: 0,
                id: raw_i32(ctrl, "id").unwrap_or(0),
                anim_no: anim,
                hit_anim: raw_i32(ctrl, "projhitanim").unwrap_or(0),
                pos,
                vel,
                anim_time: 0,
                life,
                damage,
                state_no: raw_i32(ctrl, "state").unwrap_or(0),
                state_time: 0,
            });
            ch.ext.spawns.push(ctrl.name.clone());
            Ok(ExecResult::Executed)
        }
        "victoryquote" => {
            ch.ext.custom.push(format!(
                "victoryquote:{}",
                raw_i32(ctrl, "value").unwrap_or(0)
            ));
            Ok(ExecResult::Executed)
        }
        "dizzyset" | "guardbreakset" => {
            // Reduced: `value` drives the corresponding gauge.
            let v = raw_i32(ctrl, "value").unwrap_or(1);
            if ctrl.name == "dizzyset" {
                ch.dizzy_points = v;
            } else {
                ch.guard_points = v;
            }
            ch.ext.values.insert(ctrl.name.clone(), v);
            Ok(ExecResult::Executed)
        }
        "matchrestart" => {
            ch.ext.match_restart = true;
            Ok(ExecResult::Executed)
        }
        other if SUPPORTED_CONTROLLERS.contains(&other) => {
            // Recognised controller without a simulated subsystem yet: keep
            // its main value and raw parameter as state for later systems.
            let value = raw_i32(ctrl, "value")
                .or_else(|| raw_i32(ctrl, "time"))
                .unwrap_or(0);
            ch.ext.values.insert(other.to_string(), value);
            if let Some(raw) = first_raw(ctrl, &["value", "text", "name", "command", "spriteno"]) {
                ch.ext.records.insert(other.to_string(), raw.clone());
            }
            if !ch.ext.custom.iter().any(|c| c == other) {
                ch.ext.custom.push(other.to_string());
            }
            Ok(ExecResult::Executed)
        }
        _ => Ok(ExecResult::Unsupported),
    }
}

fn parse_state_type(v: &str) -> Option<StateType> {
    match v.trim().chars().next()?.to_ascii_lowercase() {
        's' => Some(StateType::S),
        'c' => Some(StateType::C),
        'a' => Some(StateType::A),
        'l' => Some(StateType::L),
        'u' => Some(StateType::U),
        _ => None,
    }
}

fn parse_move_type(v: &str) -> Option<ikemen_vm::MoveType> {
    match v.trim().chars().next()?.to_ascii_lowercase() {
        'i' => Some(ikemen_vm::MoveType::I),
        'a' => Some(ikemen_vm::MoveType::A),
        'h' => Some(ikemen_vm::MoveType::H),
        'u' => Some(ikemen_vm::MoveType::U),
        _ => None,
    }
}

fn parse_physics(v: &str) -> Option<Physics> {
    match v.trim().chars().next()?.to_ascii_lowercase() {
        's' => Some(Physics::S),
        'c' => Some(Physics::C),
        'a' => Some(Physics::A),
        'n' => Some(Physics::N),
        'u' => Some(Physics::U),
        _ => None,
    }
}

/// M.U.G.E.N default `yaccel`.
const DEFAULT_YACCEL: f32 = 0.44;
/// Reduced player-push size (per-character size constants are not ported yet).
const PUSH_WIDTH: f32 = 32.0;
const PUSH_HEIGHT: f32 = 60.0;

/// `Animation.AnimTime` (`curtime - totaltime`) from the elapsed ticks,
/// wrapping inside the loop once the action has ended.
fn anim_remaining(anims: &AnimationTable, ch: &CharState) -> i32 {
    let Some(anim) = anims.get(ch.anim_no) else {
        return 0;
    };
    let (total, looped) = (anim.totaltime, anim.looptime);
    let mut time = ch.anim_time;
    if total > 0 && looped > 0 && time > total {
        time = total - looped + 1 + (time - total - 1) % looped;
    }
    time - total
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

/// `hitflag` / `guardflag` letter check against the defender's state type:
/// H = standing, L = crouching, A = airborne, F = lying, M = any ground posture.
fn flag_allows(flag: &str, st: StateType) -> bool {
    let f = flag.to_ascii_uppercase();
    match st {
        StateType::S => f.contains('H') || f.contains('M'),
        StateType::C => f.contains('L') || f.contains('M'),
        StateType::A => f.contains('A') || f.contains('M'),
        StateType::L => f.contains('F') || f.contains('M'),
        _ => f.contains('M'),
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct HitAttrMask {
    state: u8,
    attack: u16,
}

/// Parses the SCA + attack portions of a CNS HitDef/HitBy attr.
fn parse_hit_attr(raw: &str) -> HitAttrMask {
    let mut mask = HitAttrMask::default();
    let mut parts = raw.split(',');
    if let Some(states) = parts.next() {
        for state in states.trim().chars().map(|c| c.to_ascii_uppercase()) {
            mask.state |= match state {
                'S' => 1,
                'C' => 2,
                'A' => 4,
                _ => 0,
            };
        }
    }
    for token in parts {
        let bit = match token.trim().to_ascii_uppercase().as_str() {
            "NA" => 1 << 0,
            "NT" => 1 << 1,
            "NP" => 1 << 2,
            "SA" => 1 << 3,
            "ST" => 1 << 4,
            "SP" => 1 << 5,
            "HA" => 1 << 6,
            "HT" => 1 << 7,
            "HP" => 1 << 8,
            "AA" => 1 << 9,
            "AT" => 1 << 10,
            "AP" => 1 << 11,
            "N" => (1 << 0) | (1 << 1) | (1 << 2),
            "S" => (1 << 3) | (1 << 4) | (1 << 5),
            "H" | "A" => (1 << 6) | (1 << 7) | (1 << 8),
            _ => 0,
        };
        mask.attack |= bit;
    }
    mask
}

/// Mirrors Char.checkHitBySlot / checkHitByAllSlots in replay-v100.
/// Attribute matching deliberately treats SCA and attack type separately.
fn hit_by_slot_allows(
    slot: &HitBySlot,
    attack: HitAttrMask,
    attacker_player_no: usize,
    attacker_player_id: Option<i32>,
) -> bool {
    let (attr_check, state_match, attack_match) = match slot.attr.as_deref() {
        Some(attr) => {
            let allowed = parse_hit_attr(attr);
            (
                true,
                allowed.state & attack.state != 0,
                allowed.attack & attack.attack != 0,
            )
        }
        None => (false, false, false),
    };
    let player_no_check = slot.player_no.is_some();
    let player_no_match = slot.player_no == Some(attacker_player_no);
    let player_id_check = slot.player_id.is_some();
    let player_id_match = slot.player_id.is_some() && slot.player_id == attacker_player_id;

    if slot.not {
        let any_match = (attr_check && (state_match || attack_match))
            || (player_no_check && player_no_match)
            || (player_id_check && player_id_match);
        !any_match
    } else {
        (!attr_check || (state_match && attack_match))
            && (!player_no_check || player_no_match)
            && (!player_id_check || player_id_match)
    }
}

/// Returns whether an attack is allowed by all active defensive slots.
/// Non-stacked slots combine with AND; stacked slots combine with OR.
fn hit_by_allows(
    slots: &[HitBySlot],
    attack_attr: &str,
    attacker_player_no: usize,
    attacker_player_id: Option<i32>,
) -> bool {
    let attack = parse_hit_attr(attack_attr);
    let mut has_stack_slot = false;
    let mut stack_hit = false;
    let mut non_stack_hit = true;

    for slot in slots.iter().filter(|slot| slot.time != 0) {
        let allows = hit_by_slot_allows(slot, attack, attacker_player_no, attacker_player_id);
        if slot.stack {
            has_stack_slot = true;
            stack_hit |= allows;
        } else {
            non_stack_hit &= allows;
        }
    }

    if has_stack_slot {
        stack_hit && non_stack_hit
    } else {
        non_stack_hit
    }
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
    /// Per-character state tables (used when a character comes from its own
    /// `.cns`); `None` falls back to `table`.
    pub char_tables: Vec<Option<StateTable>>,
    pub chars: Vec<CharState>,
    pub anims: AnimationTable,
    /// Per-character animation tables (each character has its own `.air`);
    /// `None` falls back to `anims`.
    pub char_anims: Vec<Option<AnimationTable>>,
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
    /// Expressions that failed to evaluate (unported triggers); each such
    /// trigger counts as false instead of stopping the match.
    pub warnings: BTreeSet<String>,
    /// Deterministic match RNG (`SystemStateVars.randseed`).
    pub rng: ikemen_core::Rng,
    /// Spawned entities (Explod / Helper / Projectile).
    pub entities: Vec<Entity>,
}

impl Default for Sim {
    fn default() -> Self {
        Self {
            table: StateTable::default(),
            char_tables: Vec::new(),
            chars: Vec::new(),
            anims: AnimationTable::default(),
            char_anims: Vec::new(),
            gravity: 0.44,
            frame: 0,
            camera: Camera::default(),
            stage_bounds: [-160.0, 160.0],
            round_time: 60 * 60,
            round_over: false,
            round_winner: None,
            round_wins: Vec::new(),
            warnings: BTreeSet::new(),
            rng: ikemen_core::Rng::new(0),
            entities: Vec::new(),
        }
    }
}

impl Sim {
    pub fn new(table: StateTable) -> Self {
        let mut sim = Self {
            table,
            ..Self::default()
        };
        sim.warnings.extend(sim.table.warnings.iter().cloned());
        sim
    }

    pub fn add_char(&mut self, ch: CharState) -> usize {
        self.chars.push(ch);
        self.char_tables.push(None);
        self.char_anims.push(None);
        let idx = self.chars.len() - 1;
        if self.chars[idx].player_id.is_none() {
            self.chars[idx].player_id = Some(idx as i32);
        }
        if self.chars[idx].team_side.is_none() {
            self.chars[idx].team_side = Some((idx % 2) as i32);
        }
        if self.chars[idx].root_index.is_none() {
            self.chars[idx].root_index = Some(idx);
        }
        if self.chars[idx].state_owner_index.is_none() {
            self.chars[idx].state_owner_index = Some(idx);
        }
        self.round_wins.push(0);
        let _ = self.enter_state(idx);
        idx
    }

    /// Adds a character with its own state table and animation table (loaded
    /// from its `.def`: CNS compiled to bytecode + AIR animations).
    pub fn add_char_with(
        &mut self,
        ch: CharState,
        table: StateTable,
        anims: AnimationTable,
    ) -> usize {
        self.warnings.extend(table.warnings.iter().cloned());
        self.chars.push(ch);
        self.char_tables.push(Some(table));
        self.char_anims.push(Some(anims));
        let idx = self.chars.len() - 1;
        if self.chars[idx].player_id.is_none() {
            self.chars[idx].player_id = Some(idx as i32);
        }
        if self.chars[idx].team_side.is_none() {
            self.chars[idx].team_side = Some((idx % 2) as i32);
        }
        if self.chars[idx].root_index.is_none() {
            self.chars[idx].root_index = Some(idx);
        }
        if self.chars[idx].state_owner_index.is_none() {
            self.chars[idx].state_owner_index = Some(idx);
        }
        self.round_wins.push(0);
        let _ = self.enter_state(idx);
        idx
    }

    fn p2_for(&self, i: usize) -> Option<&CharState> {
        let current = self.chars.get(i)?;
        let side = current.team_side?;
        self.chars
            .iter()
            .enumerate()
            .filter(|(index, candidate)| {
                *index != i
                    && candidate.life > 0
                    && candidate.team_side.is_some_and(|other| other != side)
            })
            .min_by(|(_, left), (_, right)| {
                let distance = |candidate: &CharState| {
                    (candidate.pos[0] - current.pos[0]).powi(2)
                        + (candidate.pos[1] - current.pos[1]).powi(2)
                };
                distance(left).total_cmp(&distance(right))
            })
            .map(|(_, candidate)| candidate)
    }

    fn state_table_for(&self, i: usize) -> &StateTable {
        match self.char_tables.get(i).and_then(|t| t.as_ref()) {
            Some(t) => t,
            None => &self.table,
        }
    }

    fn anims_for(&self, i: usize) -> &AnimationTable {
        match self.char_anims.get(i).and_then(|t| t.as_ref()) {
            Some(t) => t,
            None => &self.anims,
        }
    }

    /// Starts a new round: round timer reset, KO flags cleared, both sides
    /// back to state 0 with full state time. Health is not refilled here.
    pub fn start_round(&mut self) {
        self.round_over = false;
        self.round_winner = None;
        self.round_time = 60 * 60;
        for ch in &mut self.chars {
            ch.state.clear();
            ch.anim_no = 0;
            ch.anim_time = 0;
            ch.hitdef = None;
            ch.hitstun = 0;
            ch.hitpause = 0;
            for slot in &mut ch.hit_by {
                *slot = HitBySlot::default();
            }
            ch.pending_state = None;
            ch.common_state_ps.clear();
            ch.guarding = false;
            ch.vel = [0.0, 0.0];
        }
        // Re-apply StateDef 0 so its anim, physics, move type and ctrl flag
        // replace values left behind by the previous round's final state.
        for i in 0..self.chars.len() {
            let _ = self.enter_state(i);
        }
    }

    /// Advances every character by one tick, then physics and hit resolution.
    pub fn tick(&mut self) -> Result<(), EvalError> {
        // Entity counts for the `numexplod` / `numhelper` / `numproj` triggers.
        let frame = self.frame;
        for i in 0..self.chars.len() {
            self.chars[i].game_time = frame;
            let (mut ne, mut nh, mut np) = (0, 0, 0);
            for e in &self.entities {
                if e.owner != i {
                    continue;
                }
                match e.kind {
                    EntityKind::Explod => ne += 1,
                    EntityKind::Helper => nh += 1,
                    EntityKind::Projectile => np += 1,
                }
            }
            self.chars[i].num_explod = ne;
            self.chars[i].num_helper = nh;
            self.chars[i].num_proj = np;
        }
        let hitpaused_this_tick: Vec<bool> = self.chars.iter().map(|ch| ch.hitpause > 0).collect();
        for (i, hitpaused) in hitpaused_this_tick.iter().copied().enumerate() {
            if hitpaused {
                self.tick_hitpause_char(i)?;
            } else {
                self.tick_char(i)?;
            }
        }
        // Drain spawn requests (Explod/Helper/Projectile) and advance entities.
        for (i, ch) in self.chars.iter_mut().enumerate() {
            for mut e in ch.ext.spawn_queue.drain(..) {
                e.owner = i;
                self.entities.push(e);
            }
        }
        self.tick_helpers();
        for e in &mut self.entities {
            if e.kind == EntityKind::Helper
                || hitpaused_this_tick.get(e.owner).copied().unwrap_or(false)
            {
                continue;
            }
            e.pos[0] += e.vel[0];
            e.pos[1] += e.vel[1];
            e.anim_time += 1;
            if e.life > 0 {
                e.life -= 1;
            }
            // Ground collision: projectiles disappear, explods stop at y = 0.
            if e.pos[1] > 0.0 {
                match e.kind {
                    EntityKind::Projectile => e.life = 0,
                    _ => {
                        e.pos[1] = 0.0;
                        e.vel[1] = 0.0;
                    }
                }
            }
        }
        self.entities.retain(|e| e.life != 0);
        // Round-time requests from `RoundTimeAdd` / `RoundTimeSet`.
        for ch in &mut self.chars {
            if let Some(v) = ch.pending_round_time_set.take() {
                self.round_time = v.max(0);
            }
            let add = std::mem::take(&mut ch.pending_round_time_add);
            if add != 0 {
                self.round_time = (self.round_time + add).max(0);
            }
        }
        // `MatchRestart`: reset the round state on request.
        if self.chars.iter_mut().any(|c| {
            let requested = c.ext.match_restart;
            c.ext.match_restart = false;
            requested
        }) {
            self.start_round();
        }
        // RemoveExplod: drop the Explod entities owned by the requester.
        for i in 0..self.chars.len() {
            if self.chars[i].ext.values.remove("removeexplod").is_some() {
                self.entities
                    .retain(|e| !(e.kind == EntityKind::Explod && e.owner == i));
            }
        }
        self.apply_physics()?;
        self.push_and_clamp();
        for (i, was_hitpaused) in hitpaused_this_tick.iter().copied().enumerate() {
            if was_hitpaused {
                self.chars[i].hitpause = self.chars[i].hitpause.saturating_sub(1);
            }
        }
        self.resolve_hits();
        self.resolve_projectiles();
        self.tick_hit_by_timers(&hitpaused_this_tick);
        self.update_camera();
        self.update_round();
        self.frame += 1;
        Ok(())
    }

    fn tick_hit_by_timers(&mut self, hitpaused_this_tick: &[bool]) {
        for (index, ch) in self.chars.iter_mut().enumerate() {
            if hitpaused_this_tick.get(index).copied().unwrap_or(false) || ch.hitpause > 0 {
                continue;
            }
            for slot in &mut ch.hit_by {
                if slot.time > 0 {
                    slot.time -= 1;
                    if slot.time == 0 {
                        *slot = HitBySlot::default();
                    }
                }
            }
        }
    }

    /// Rollback snapshot of the mutable simulation state (frame + chars).
    /// Round/camera fields are derived and rebuilt on restore.
    pub fn snapshot(&self) -> GameState {
        GameState {
            frame: self.frame,
            rng_seed: self.rng.seed(),
            chars: self.chars.clone(),
            round: RoundState {
                time: self.round_time,
                over: self.round_over,
                winner: self.round_winner,
                wins: self.round_wins.clone(),
            },
            entities: self.entities.clone(),
            ..GameState::default()
        }
    }

    /// Restores a snapshot taken by [`Sim::snapshot`].
    pub fn restore(&mut self, state: &GameState) {
        self.frame = state.frame;
        self.rng = ikemen_core::Rng::new(state.rng_seed);
        self.chars = state.chars.clone();
        self.round_time = state.round.time;
        self.round_over = state.round.over;
        self.round_winner = state.round.winner;
        self.round_wins = state.round.wins.clone();
        self.entities = state.entities.clone();
        self.update_camera();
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
        let all_dead = !self.chars.is_empty() && self.chars.iter().all(|c| c.life <= 0);
        if winner.is_some() || time_over || all_dead {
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

    /// Common state `-1` runs every tick before the current state
    /// (`Char.actionRun` in `char.go`). A `ChangeState` from it applies before
    /// the current state's controllers run.
    fn run_common_state(
        &mut self,
        i: usize,
        common_no: i32,
        during_hitpause: bool,
    ) -> Result<(), EvalError> {
        let state = self.state_table_for(i).states.get(&common_no).cloned();
        let Some(state) = state else {
            return Ok(());
        };
        self.chars[i]
            .common_state_ps
            .entry(common_no)
            .or_default()
            .resize(state.controllers.len(), 0);
        for (index, ctrl) in state.controllers.iter().enumerate() {
            if during_hitpause && !ctrl.ignore_hit_pause {
                continue;
            }
            let ready = {
                let counters = self.chars[i].common_state_ps.get_mut(&common_no).unwrap();
                let counter = &mut counters[index];
                if *counter != i32::MAX {
                    *counter = (*counter).saturating_sub(1);
                }
                *counter <= 0
            };
            if !ready {
                continue;
            }
            let redirect_chars = self.chars.clone();
            let redirect_entities = self.entities.clone();
            let p2_id = self.p2_for(i).and_then(|enemy| enemy.player_id);
            let redirects = vm::RedirectContext {
                parent: self.chars[i]
                    .parent_index
                    .and_then(|index| redirect_chars.get(index)),
                root: self.chars[i]
                    .root_index
                    .and_then(|index| redirect_chars.get(index)),
                p2: p2_id.and_then(|id| {
                    redirect_chars
                        .iter()
                        .find(|candidate| candidate.player_id == Some(id))
                }),
                state_owner: self.chars[i]
                    .state_owner_index
                    .and_then(|index| redirect_chars.get(index)),
                chars: &redirect_chars,
                entities: &redirect_entities,
                current_index: Some(i),
            };
            if !check_triggers(ctrl, &self.chars[i], &redirects, &mut self.warnings) {
                continue;
            }
            self.chars[i].common_state_ps.get_mut(&common_no).unwrap()[index] =
                if ctrl.persistent == 0 {
                    i32::MAX
                } else {
                    ctrl.persistent
                };
            let result = if ctrl.name.starts_with("target") {
                run_target_controller(ctrl, &mut self.chars, i, &redirects)
            } else {
                apply_with_redirects(ctrl, &mut self.chars[i], &redirects)
            };
            if let Err(e) = result {
                self.warnings.insert(e.to_string());
            }
            if self.chars[i].pending_state.is_some() {
                break;
            }
        }
        Ok(())
    }

    /// During hit pause, only controllers explicitly marked IgnoreHitPause
    /// execute. State/animation clocks and character physics remain frozen.
    fn tick_hitpause_char(&mut self, i: usize) -> Result<(), EvalError> {
        for common_no in [-4, -3, -2, -1] {
            self.run_common_state(i, common_no, true)?;
            if self.chars[i].pending_state.is_some() {
                let previous_ps = self.chars[i].state.ps.clone();
                self.chars[i].apply_pending_state();
                self.chars[i].hitdef = None;
                self.chars[i].hitstun = 0;
                self.enter_state_during_hitpause(i, previous_ps)?;
            }
        }

        let state_no = self.chars[i].state.no;
        let state = self.state_table_for(i).states.get(&state_no).cloned();
        if let Some(state) = state {
            if self.chars[i].state.ps.len() < state.controllers.len() {
                self.chars[i].state.ps.resize(state.controllers.len(), 0);
            }
            for (n, ctrl) in state.controllers.iter().enumerate() {
                if !ctrl.ignore_hit_pause {
                    continue;
                }
                let ready = {
                    let ch = &mut self.chars[i];
                    if ch.state.ps[n] != i32::MAX {
                        ch.state.ps[n] = ch.state.ps[n].saturating_sub(1);
                    }
                    ch.state.ps[n] <= 0
                };
                if !ready {
                    continue;
                }
                let redirect_chars = self.chars.clone();
                let redirect_entities = self.entities.clone();
                let p2_id = self.p2_for(i).and_then(|enemy| enemy.player_id);
                let redirects = vm::RedirectContext {
                    parent: self.chars[i]
                        .parent_index
                        .and_then(|index| redirect_chars.get(index)),
                    root: self.chars[i]
                        .root_index
                        .and_then(|index| redirect_chars.get(index)),
                    p2: p2_id.and_then(|id| {
                        redirect_chars
                            .iter()
                            .find(|candidate| candidate.player_id == Some(id))
                    }),
                    state_owner: self.chars[i]
                        .state_owner_index
                        .and_then(|index| redirect_chars.get(index)),
                    chars: &redirect_chars,
                    entities: &redirect_entities,
                    current_index: Some(i),
                };
                if !check_triggers(ctrl, &self.chars[i], &redirects, &mut self.warnings) {
                    continue;
                }
                self.chars[i].state.ps[n] = if ctrl.persistent == 0 {
                    i32::MAX
                } else {
                    ctrl.persistent
                };
                let result = if ctrl.name.starts_with("target") {
                    run_target_controller(ctrl, &mut self.chars, i, &redirects)
                } else {
                    apply_with_redirects(ctrl, &mut self.chars[i], &redirects)
                };
                if let Err(e) = result {
                    self.warnings.insert(e.to_string());
                }
                if self.chars[i].pending_state.is_some() {
                    break;
                }
            }
        }
        if self.chars[i].pending_state.is_some() {
            let previous_ps = self.chars[i].state.ps.clone();
            self.chars[i].apply_pending_state();
            self.chars[i].hitdef = None;
            self.chars[i].hitstun = 0;
            self.enter_state_during_hitpause(i, previous_ps)?;
        }
        Ok(())
    }

    /// MUGEN carries current-state persistent counters across a ChangeState
    /// performed during hit pause, then reconciles run-once and timed
    /// controllers against the destination state's persistent settings.
    fn enter_state_during_hitpause(
        &mut self,
        i: usize,
        previous_ps: Vec<i32>,
    ) -> Result<(), EvalError> {
        self.enter_state(i)?;
        let controllers = self
            .state_table_for(i)
            .states
            .get(&self.chars[i].state.no)
            .map(|state| state.controllers.clone())
            .unwrap_or_default();
        let counters = &mut self.chars[i].state.ps;
        counters.resize(controllers.len(), 0);
        for (index, ctrl) in controllers.iter().enumerate() {
            let carried = previous_ps.get(index).copied().unwrap_or(0);
            counters[index] = if ctrl.persistent == i32::MAX && carried > 1 {
                i32::MAX
            } else if ctrl.persistent != i32::MAX && carried == i32::MAX {
                ctrl.persistent
            } else {
                carried
            };
        }
        Ok(())
    }

    fn tick_char(&mut self, i: usize) -> Result<(), EvalError> {
        // Advance contact age once per active tick; hitpause freezes this counter.
        if self.chars[i].move_contact_time < 0 {
            self.chars[i].move_contact_time = 1;
        } else if self.chars[i].move_contact_time > 0 {
            self.chars[i].move_contact_time = self.chars[i].move_contact_time.saturating_add(1);
        }
        // Go's actionRun executes the global/player minus states in order.
        // State -4 is global, -3/-2 are player-wide, and -1 is command input.
        let mut common_changed = false;
        for common_no in [-4, -3, -2, -1] {
            self.run_common_state(i, common_no, false)?;
            if self.chars[i].pending_state.is_some() {
                common_changed = true;
                self.chars[i].apply_pending_state();
                self.chars[i].hitdef = None;
                self.chars[i].hitstun = 0;
                self.chars[i].state.ps.clear();
                self.enter_state(i)?;
            }
        }
        self.apply_basic_keys(i);
        if self.chars[i].pending_state.is_some() {
            common_changed = true;
            self.chars[i].apply_pending_state();
            self.chars[i].hitdef = None;
            self.chars[i].hitstun = 0;
            self.chars[i].state.ps.clear();
            self.enter_state(i)?;
        }
        let state_no = self.chars[i].state.no;
        let state = self.state_table_for(i).states.get(&state_no).cloned();
        if let Some(state) = state {
            // PosFreeze, PlayerPush and ScreenBound only last for the tick
            // that sets them.
            self.chars[i].pos_freeze = false;
            self.chars[i].push_enabled = true;
            self.chars[i].screen_bound = true;
            if self.chars[i].state.ps.len() < state.controllers.len() {
                self.chars[i].state.ps.resize(state.controllers.len(), 0);
            }
            for (n, ctrl) in state.controllers.iter().enumerate() {
                // `persistent`, as in `StateBlock.Run`: counted before triggers.
                let remaining = anim_remaining(self.anims_for(i), &self.chars[i]);
                let elem = self
                    .anims_for(i)
                    .get(self.chars[i].anim_no)
                    .and_then(|a| frame_index_at(a, self.chars[i].anim_time))
                    .map_or(0, |x| x as i32 + 1);
                {
                    let ch = &mut self.chars[i];
                    if ch.state.ps[n] != i32::MAX {
                        ch.state.ps[n] = ch.state.ps[n].saturating_sub(1);
                    }
                    if ch.state.ps[n] > 0 {
                        continue;
                    }
                    ch.anim_remaining = remaining;
                    ch.anim_elem = elem;
                }
                let redirect_chars = self.chars.clone();
                let redirect_entities = self.entities.clone();
                let p2_id = self.p2_for(i).and_then(|enemy| enemy.player_id);
                let redirects = vm::RedirectContext {
                    parent: self.chars[i]
                        .parent_index
                        .and_then(|index| redirect_chars.get(index)),
                    root: self.chars[i]
                        .root_index
                        .and_then(|index| redirect_chars.get(index)),
                    p2: p2_id.and_then(|id| {
                        redirect_chars
                            .iter()
                            .find(|candidate| candidate.player_id == Some(id))
                    }),
                    state_owner: self.chars[i]
                        .state_owner_index
                        .and_then(|index| redirect_chars.get(index)),
                    chars: &redirect_chars,
                    entities: &redirect_entities,
                    current_index: Some(i),
                };
                if !check_triggers(ctrl, &self.chars[i], &redirects, &mut self.warnings) {
                    continue;
                }
                self.chars[i].state.ps[n] = if ctrl.persistent == 0 {
                    i32::MAX
                } else {
                    ctrl.persistent
                };
                let result = if ctrl.name.starts_with("target") {
                    run_target_controller(ctrl, &mut self.chars, i, &redirects)
                } else {
                    apply_with_redirects(ctrl, &mut self.chars[i], &redirects)
                };
                if let Err(e) = result {
                    self.warnings.insert(e.to_string());
                }
                if self.chars[i].pending_state.is_some() {
                    break; // a ChangeState stops the remaining controllers of this tick
                }
            }
        }
        let changed = self.chars[i].pending_state.is_some();
        self.chars[i].apply_pending_state();
        if changed {
            self.chars[i].hitdef = None;
            self.chars[i].hitstun = 0;
            self.chars[i].state.ps.clear();
            self.enter_state(i)?;
        } else if !common_changed {
            self.chars[i].state.time += 1;
            self.chars[i].anim_time += 1;
        }
        Ok(())
    }

    /// Built-in M.U.G.E.N movement controls. Attack buttons are never
    /// mapped to a guessed StateDef: they are consumed by the character's
    /// own .cmd commands and CNS/ZSS controllers.
    fn apply_basic_keys(&mut self, i: usize) {
        if self.round_over || i >= self.chars.len() {
            return;
        }
        let commands = &self.chars[i].commands;
        let forward = commands.iter().any(|name| name == "holdfwd");
        let back = commands.iter().any(|name| name == "holdback");
        let run_forward = commands.iter().any(|name| name == "doubletapfwd");
        let run_back = commands.iter().any(|name| name == "doubletapback");
        let up = commands.iter().any(|name| name == "holdup");
        let down = commands.iter().any(|name| name == "holddown");
        let ch = &self.chars[i];
        if !ch.ctrl || ch.hitstun > 0 || ch.hitpause > 0 {
            return;
        }
        let state_type = ch.state.state_type;
        let state_no = ch.state.no;

        // Guard only when the opponent is close enough and currently attacking.
        let enemy_attacking = self
            .chars
            .get(1usize.saturating_sub(i))
            .is_some_and(|enemy| {
                enemy.life > 0
                    && enemy.hitdef.is_some()
                    && (enemy.pos[0] - ch.pos[0]).abs() <= 100.0
            });
        if back && enemy_attacking && ch.state.move_type == MoveType::I {
            self.chars[i].pending_state = Some(120);
            return;
        }

        let next = if run_forward && forward && state_type == StateType::S && state_no != 100 {
            Some(100)
        } else if run_back && back && state_type == StateType::S && state_no != 105 {
            Some(105)
        } else if up && state_type == StateType::S && state_no != 40 {
            Some(40)
        } else if down && state_type == StateType::S && !matches!(state_no, 10 | 12 | 100) {
            Some(10)
        } else if !down && state_type == StateType::C && !matches!(state_no, 10 | 12) {
            Some(12)
        } else if state_type == StateType::S
            && (forward ^ back)
            && !matches!(state_no, 10 | 12 | 20 | 100)
        {
            Some(20)
        } else if state_no == 20 && forward == back {
            Some(0)
        } else {
            None
        };
        if let Some(target) = next {
            if self.state_table_for(i).states.contains_key(&target) {
                self.chars[i].pending_state = Some(target);
            }
        }
    }

    /// Applies the StateDef of the state that was just entered: state/move
    /// type, physics, animation and optional control flag.
    fn enter_state(&mut self, i: usize) -> Result<(), EvalError> {
        let no = self.chars[i].state.no;
        let Some(def) = self
            .state_table_for(i)
            .states
            .get(&no)
            .map(|s| s.def.clone())
        else {
            return Ok(());
        };
        self.chars[i].locals.clear();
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
            match eval(&expr, &self.chars[i]) {
                Ok(v) => self.chars[i].anim_no = v.as_i32(),
                Err(e) => {
                    self.warnings.insert(e.to_string());
                }
            }
        }
        if let Some(expr) = def.ctrl.clone() {
            match eval(&expr, &self.chars[i]) {
                Ok(value) => self.chars[i].ctrl = value.truthy(),
                Err(e) => {
                    self.warnings.insert(e.to_string());
                }
            }
        }
        self.chars[i].anim_time = 0;
        Ok(())
    }

    fn apply_physics(&mut self) -> Result<(), EvalError> {
        let mut landed = Vec::new();
        for (index, ch) in self.chars.iter_mut().enumerate() {
            let gravity = if ch.gravity > 0.0 {
                ch.gravity
            } else {
                self.gravity
            };
            if ch.hitpause > 0 {
                continue; // frozen while hitpaused
            }
            if ch.pos_freeze {
                continue; // PosFreeze: velocity is not applied
            }
            if ch.hitstun > 0 {
                // GetHitVar.hittime counts down once per active simulation
                // tick (hitpause was handled above). Gravity continues to
                // apply while knockback is active, independently of StateDef
                // physics.
                ch.hitstun = ch.hitstun.saturating_sub(1);
                ch.vel[1] += gravity;
                ch.pos[0] += ch.vel[0] * ch.facing;
                ch.pos[1] += ch.vel[1];
                if ch.pos[1] >= 0.0 && ch.vel[1] > 0.0 {
                    ch.pos[1] = 0.0;
                    // Landing ends vertical motion, but horizontal knockback
                    // belongs to common state 5100/5040 (friction/recovery).
                    ch.vel[1] = 0.0;
                    ch.hitstun = 0;
                    ch.state.prev_no = ch.state.no;
                    // Standard common-state landing reaction. State 5100
                    // owns the character-specific ground-impact/lie-down
                    // behavior; do not silently reset to the idle state.
                    ch.state.no = if ch.fall { 5100 } else { 5040 };
                    ch.state.time = 0;
                    ch.state.ps.clear();
                    landed.push(index);
                }
                continue;
            }
            // A GetHit state can use Physics = N while its airborne
            // knockback is still in flight. Keep gravity active after
            // GetHitVar.hittime reaches zero until that reaction lands.
            let airborne_gethit =
                ch.state.move_type == MoveType::H && (ch.pos[1] < 0.0 || ch.vel[1] != 0.0);
            let airborne = ch.state.physics == StateType::A || airborne_gethit;
            if airborne {
                ch.vel[1] += gravity;
            }
            ch.pos[0] += ch.vel[0] * ch.facing;
            ch.pos[1] += ch.vel[1];
            // Ground level is y = 0 in this reduced model.
            if airborne && ch.pos[1] >= 0.0 && ch.vel[1] > 0.0 {
                ch.pos[1] = 0.0;
                ch.vel[1] = 0.0;
                if ch.state.move_type == MoveType::H {
                    ch.state.prev_no = ch.state.no;
                    ch.state.no = if ch.fall { 5100 } else { 5040 };
                    ch.state.time = 0;
                    ch.state.ps.clear();
                    landed.push(index);
                }
            }
            // Friction from `Char.posUpdate`: standing 0.85 (zero below 1),
            // crouching 0.82.
            match ch.state.physics {
                StateType::S => {
                    ch.vel[0] *= 0.85;
                    if ch.vel[0].abs() < 1.0 {
                        ch.vel[0] = 0.0;
                    }
                }
                StateType::C => ch.vel[0] *= 0.82,
                _ => {}
            }
        }
        // Apply the destination StateDef after releasing the mutable character
        // iteration, so its state type, move type, physics, animation and ctrl
        // settings take effect on the landing frame.
        for index in landed {
            self.enter_state(index)?;
        }
        Ok(())
    }

    /// Idle characters face their opponent, overlapping characters push each
    /// other apart and nobody leaves the stage walls.
    fn push_and_clamp(&mut self) {
        let [left, right] = self.stage_bounds;
        if self.chars.len() == 2 {
            let dx = self.chars[1].pos[0] - self.chars[0].pos[0];
            for (i, dir) in [(0, dx), (1, -dx)] {
                let ch = &mut self.chars[i];
                if ch.ctrl && ch.state.no == 0 && ch.hitpause == 0 && dir != 0.0 {
                    ch.facing = dir.signum();
                }
            }
        }
        for ch in &mut self.chars {
            if ch.hitpause > 0 {
                continue;
            }
            if ch.screen_bound {
                ch.pos[0] = ch.pos[0].clamp(left, right);
            }
        }
        for a in 0..self.chars.len() {
            for b in a + 1..self.chars.len() {
                let (pa, pb) = (self.chars[a].pos, self.chars[b].pos);
                let dx = pb[0] - pa[0];
                let overlap = PUSH_WIDTH - dx.abs();
                if overlap <= 0.0
                    || !self.chars[a].push_enabled
                    || !self.chars[b].push_enabled
                    || (pa[1] - pb[1]).abs() >= PUSH_HEIGHT
                    || self.chars[a].life <= 0
                    || self.chars[b].life <= 0
                    || self.chars[a].hitpause > 0
                    || self.chars[b].hitpause > 0
                {
                    continue;
                }
                let dir = if dx < 0.0 { -1.0 } else { 1.0 };
                let new_a = (pa[0] - dir * overlap / 2.0).clamp(left, right);
                // Whatever the wall swallowed on one side goes to the other.
                let new_b = (new_a + dir * PUSH_WIDTH).clamp(left, right);
                self.chars[a].pos[0] = (new_b - dir * PUSH_WIDTH).clamp(left, right);
                self.chars[b].pos[0] = new_b;
            }
        }
    }

    /// Helpers run a reduced state machine on their owner's state table:
    /// state `anim`, controllers, `ChangeState` and velocity integration.
    fn tick_helpers(&mut self) {
        let redirect_chars = self.chars.clone();
        let redirect_entities = self.entities.clone();
        for idx in 0..self.entities.len() {
            if self.entities[idx].kind != EntityKind::Helper {
                continue;
            }
            let e = self.entities[idx].clone();
            let owner = e.owner;
            if owner >= self.chars.len() || self.chars[owner].hitpause > 0 {
                continue;
            }
            let mut ch = CharState {
                pos: e.pos,
                vel: e.vel,
                facing: self.chars[owner].facing,
                gravity: self.chars[owner].gravity,
                anim_no: e.anim_no,
                anim_time: e.anim_time,
                ..CharState::default()
            };
            ch.state.no = e.state_no;
            ch.state.time = e.state_time;
            ch.team_side = self.chars[owner].team_side;
            ch.parent_index = Some(owner);
            ch.root_index = self.chars[owner].root_index.or(Some(owner));
            ch.state_owner_index = ch.root_index;

            let def = self
                .state_table_for(owner)
                .states
                .get(&ch.state.no)
                .map(|s| s.def.clone());
            if let Some(def) = def {
                if ch.state.time == 0 {
                    if let Some(t) = def.state_type {
                        ch.state.change_state_type(t);
                    }
                    if let Some(m) = def.move_type {
                        ch.state.change_move_type(m);
                    }
                    if let Some(expr) = def.anim.clone() {
                        if let Ok(v) = eval(&expr, &ch) {
                            ch.anim_no = v.as_i32();
                            ch.anim_time = 0;
                        }
                    }
                }
            }
            let state = self
                .state_table_for(owner)
                .states
                .get(&ch.state.no)
                .cloned();
            if let Some(state) = state {
                for ctrl in &state.controllers {
                    if ctrl.name.starts_with("target") {
                        continue;
                    }
                    let owner_char = &redirect_chars[owner];
                    let root_index = owner_char.root_index.unwrap_or(owner);
                    let p2 = redirect_chars
                        .iter()
                        .enumerate()
                        .filter(|(index, candidate)| {
                            *index != owner
                                && candidate.life > 0
                                && candidate.team_side.is_some_and(|side| {
                                    owner_char
                                        .team_side
                                        .is_some_and(|owner_side| side != owner_side)
                                })
                        })
                        .min_by(|(_, left), (_, right)| {
                            let distance = |candidate: &CharState| {
                                (candidate.pos[0] - ch.pos[0]).powi(2)
                                    + (candidate.pos[1] - ch.pos[1]).powi(2)
                            };
                            distance(left).total_cmp(&distance(right))
                        })
                        .map(|(_, candidate)| candidate);
                    let redirects = vm::RedirectContext {
                        parent: Some(owner_char),
                        root: redirect_chars.get(root_index),
                        p2,
                        state_owner: redirect_chars.get(root_index),
                        chars: &redirect_chars,
                        entities: &redirect_entities,
                        current_index: Some(owner),
                    };
                    if check_triggers(ctrl, &ch, &redirects, &mut self.warnings) {
                        let _ = apply_with_redirects(ctrl, &mut ch, &redirects);
                        if ch.pending_state.is_some() {
                            break;
                        }
                    }
                }
            }
            let changed = ch.pending_state.is_some();
            ch.apply_pending_state();
            if changed {
                ch.anim_time = 0;
                ch.state.time = 0;
            } else {
                ch.state.time += 1;
                ch.anim_time += 1;
            }
            ch.pos[0] += ch.vel[0];
            ch.pos[1] += ch.vel[1];

            let ent = &mut self.entities[idx];
            ent.pos = ch.pos;
            ent.vel = ch.vel;
            ent.state_no = ch.state.no;
            ent.state_time = ch.state.time;
            ent.anim_no = ch.anim_no;
            ent.anim_time = ch.anim_time;
            if ent.life > 0 {
                ent.life -= 1;
            }
        }
        self.entities.retain(|e| e.life != 0);
    }

    /// Projectile entities hit an opponent whose Clsn2 overlaps the Clsn1 of
    /// the entity's animation frame; the projectile is consumed on hit.
    fn resolve_projectiles(&mut self) {
        let n = self.chars.len();
        for idx in 0..self.entities.len() {
            let e = self.entities[idx].clone();
            if e.kind != EntityKind::Projectile || e.damage <= 0 {
                continue;
            }
            let atk = match self
                .anims_for(e.owner)
                .get(e.anim_no)
                .and_then(|a| frame_at(a, e.anim_time))
            {
                Some(frame) => world_boxes(&frame.clsn1, e.pos, 1.0),
                None => continue,
            };
            if atk.is_empty() {
                continue;
            }
            for d in 0..n {
                if d == e.owner || self.chars[d].life <= 0 {
                    continue;
                }
                let hurt = match self.current_frame(d) {
                    Some(frame) => {
                        world_boxes(&frame.clsn2, self.chars[d].pos, self.chars[d].facing)
                    }
                    None => continue,
                };
                if !boxes_overlap(&atk, &hurt) {
                    continue;
                }
                let off = self.chars[d].pos[0] - self.chars[e.owner].pos[0];
                let dir = if off < 0.0 { -1.0 } else { 1.0 };
                let def = &mut self.chars[d];
                def.life = def.life.saturating_sub(e.damage);
                def.state.prev_no = def.state.no;
                def.state.no = 5000;
                def.state.time = 0;
                def.state.ps.clear();
                def.anim_no = 5000;
                def.anim_time = 0;
                def.vel = [dir * 2.0, -4.0];
                def.hitstun = 12;
                def.hitpause = 3;
                if e.hit_anim != 0 {
                    let ent = &mut self.entities[idx];
                    ent.anim_no = e.hit_anim;
                    ent.anim_time = 0;
                    ent.damage = 0;
                    ent.life = 12;
                } else {
                    self.entities[idx].life = 0;
                }
                break;
            }
        }
        self.entities.retain(|e| e.life != 0);
    }

    fn current_frame(&self, i: usize) -> Option<&AnimFrame> {
        let ch = self.chars.get(i)?;
        let anim = self.anims_for(i).get(ch.anim_no)?;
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
            let atk = match self.current_frame(a) {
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
                let hurt = match self.current_frame(d) {
                    Some(frame) => {
                        world_boxes(&frame.clsn2, self.chars[d].pos, self.chars[d].facing)
                    }
                    None => continue,
                };
                if !boxes_overlap(&atk, &hurt) {
                    continue;
                }
                let def_type = self.chars[d].state.state_type;
                // `hitflag`: the defender's posture must be hittable.
                if !flag_allows(&hd.hitflag, def_type) {
                    continue;
                }
                // HitBy / NotHitBy checks precede target registration and
                // consuming the active HitDef, so an invulnerable defender
                // does not waste the attack.
                if !hit_by_allows(&self.chars[d].hit_by, &hd.attr, a, self.chars[a].player_id) {
                    continue;
                }
                let facing = self.chars[a].facing;
                if let Some(h) = self.chars[a].hitdef.as_mut() {
                    h.already_hit = true;
                }
                // A successful hit registers the defender as a target.
                let unique_target = !self.chars[a].targets.contains(&d);
                if unique_target && self.chars[a].targets.len() < 8 {
                    self.chars[a].targets.push(d);
                    self.chars[a].uniq_hit_count = self.chars[a].uniq_hit_count.saturating_add(1);
                }
                self.chars[a].hit_count = self.chars[a].hit_count.saturating_add(1);
                let hit_id = self.chars[a].player_id.unwrap_or(a as i32);
                self.chars[a].target_hit_ids.insert(d, hit_id);
                // Guard: a guarding defender facing the attacker blocks the hit
                // when `guardflag` allows its posture.
                if self.chars[d].guarding
                    && self.chars[d].facing * facing < 0.0
                    && flag_allows(&hd.guardflag, def_type)
                {
                    self.chars[a].hitpause = 2;
                    let def = &mut self.chars[d];
                    def.hitpause = 2;
                    def.life = def.life.saturating_sub(hd.guard_damage);
                    def.vel[0] = facing * def.facing; // small block pushback
                    self.chars[a].move_contact_time = -1;
                    self.chars[a].move_contact_type = 1;
                    self.chars[a].guard_count = self.chars[a].guard_count.saturating_add(1);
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
                self.chars[a].hitpause = hd.pause_attacker;
                self.chars[a].move_contact_time = -1;
                self.chars[a].move_contact_type = 0;
                let (hit_state, hit_vel) = match def_type {
                    StateType::A => (5020, hd.air_velocity),
                    StateType::C => (5001, hd.ground_velocity),
                    _ => (5000, hd.ground_velocity),
                };
                {
                    let def = &mut self.chars[d];
                    def.life = def.life.saturating_sub(hd.damage);
                    def.state.prev_no = def.state.no;
                    def.state.no = hit_state;
                    def.state.time = 0;
                    def.state.ps.clear();
                    def.hitdef = None;
                    def.last_hit_attr = hd.attr.clone();
                    def.fall = hd.fall;
                }
                // Apply the actual get-hit StateDef (move type, physics,
                // animation and ctrl) instead of only changing the state number.
                if let Err(error) = self.enter_state(d) {
                    self.warnings.insert(error.to_string());
                }
                let def = &mut self.chars[d];
                def.vel = [facing * def.facing * hit_vel[0], hit_vel[1]];
                def.hit_vel = def.vel;
                def.hitstun = hd.hittime;
                def.hitpause = hd.pause_defender;
                break;
            }
        }
    }

    /// Advances helper entities using their owner's state table.
    fn tick_helpers(&mut self) {
        for idx in 0..self.entities.len() {
            if self.entities[idx].kind != EntityKind::Helper {
                continue;
            }
            let e = self.entities[idx].clone();
            let owner = e.owner;
            if owner >= self.chars.len() || self.chars[owner].hitpause > 0 {
                continue;
            }
            let mut ch = CharState {
                pos: e.pos,
                vel: e.vel,
                facing: self.chars[owner].facing,
                gravity: self.chars[owner].gravity,
                anim_no: e.anim_no,
                anim_time: e.anim_time,
                ..CharState::default()
            };
            ch.state.no = e.state_no;
            ch.state.time = e.state_time;
            ch.team_side = self.chars[owner].team_side;
            ch.parent_index = Some(owner);
            ch.root_index = self.chars[owner].root_index.or(Some(owner));
            ch.state_owner_index = ch.root_index;

            let def = self
                .state_table_for(owner)
                .states
                .get(&ch.state.no)
                .map(|s| s.def.clone());
            if let Some(def) = def {
                if ch.state.time == 0 {
                    if let Some(t) = def.state_type {
                        ch.state.change_state_type(t);
                    }
                    if let Some(m) = def.move_type {
                        ch.state.change_move_type(m);
                    }
                    if let Some(expr) = def.anim.clone() {
                        if let Ok(v) = eval(&expr, &ch) {
                            ch.anim_no = v.as_i32();
                            ch.anim_time = 0;
                        }
                    }
                }
            }
            let state = self
                .state_table_for(owner)
                .states
                .get(&ch.state.no)
                .cloned();
            if let Some(state) = state {
                for ctrl in &state.controllers {
                    if ctrl.name.starts_with("target") {
                        continue;
                    }
                    let root_index = self.chars[owner].root_index.unwrap_or(owner);
                    let redirects = vm::RedirectContext {
                        parent: Some(&self.chars[owner]),
                        root: self.chars.get(root_index),
                        p2: self.p2_for(owner),
                        state_owner: self.chars.get(root_index),
                        chars: &self.chars,
                        entities: &self.entities,
                        current_index: Some(owner),
                    };
                    if check_triggers(ctrl, &ch, &redirects, &mut self.warnings) {
                        let _ = apply_with_redirects(ctrl, &mut ch, &redirects);
                        if ch.pending_state.is_some() {
                            break;
                        }
                    }
                }
            }
            let changed = ch.pending_state.is_some();
            ch.apply_pending_state();
            if changed {
                ch.anim_time = 0;
                ch.state.time = 0;
            } else {
                ch.state.time += 1;
                ch.anim_time += 1;
            }
            ch.pos[0] += ch.vel[0];
            ch.pos[1] += ch.vel[1];

            let ent = &mut self.entities[idx];
            ent.pos = ch.pos;
            ent.vel = ch.vel;
            ent.state_no = ch.state.no;
            ent.state_time = ch.state.time;
            ent.anim_no = ch.anim_no;
            ent.anim_time = ch.anim_time;
            if ent.life > 0 {
                ent.life -= 1;
            }
        }
        self.entities.retain(|e| e.life != 0);
    }

    /// Projectile entities hit an opponent whose Clsn2 overlaps the Clsn1 of
    /// the entity's animation frame; the projectile is consumed on hit.
    fn resolve_projectiles(&mut self) {
        let n = self.chars.len();
        for idx in 0..self.entities.len() {
            let e = self.entities[idx].clone();
            if e.kind != EntityKind::Projectile || e.damage <= 0 {
                continue;
            }
            let atk = match self
                .anims_for(e.owner)
                .get(e.anim_no)
                .and_then(|a| frame_at(a, e.anim_time))
            {
                Some(frame) => world_boxes(&frame.clsn1, e.pos, 1.0),
                None => continue,
            };
            if atk.is_empty() {
                continue;
            }
            for d in 0..n {
                if d == e.owner || self.chars[d].life <= 0 {
                    continue;
                }
                let hurt = match self.current_frame(d) {
                    Some(frame) => {
                        world_boxes(&frame.clsn2, self.chars[d].pos, self.chars[d].facing)
                    }
                    None => continue,
                };
                if !boxes_overlap(&atk, &hurt) {
                    continue;
                }
                let off = self.chars[d].pos[0] - self.chars[e.owner].pos[0];
                let dir = if off < 0.0 { -1.0 } else { 1.0 };
                let def = &mut self.chars[d];
                def.life = def.life.saturating_sub(e.damage);
                def.state.prev_no = def.state.no;
                def.state.no = 5000;
                def.state.time = 0;
                def.state.ps.clear();
                def.anim_no = 5000;
                def.anim_time = 0;
                def.vel = [dir * 2.0, -4.0];
                def.hitstun = 12;
                def.hitpause = 3;
                if e.hit_anim != 0 {
                    let ent = &mut self.entities[idx];
                    ent.anim_no = e.hit_anim;
                    ent.anim_time = 0;
                    ent.damage = 0;
                    ent.life = 12;
                } else {
                    self.entities[idx].life = 0;
                }
                break;
            }
        }
        self.entities.retain(|e| e.life != 0);
    }

    fn current_frame(&self, i: usize) -> Option<&AnimFrame> {
        let ch = self.chars.get(i)?;
        let anim = self.anims_for(i).get(ch.anim_no)?;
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
            let atk = match self.current_frame(a) {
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
                let hurt = match self.current_frame(d) {
                    Some(frame) => {
                        world_boxes(&frame.clsn2, self.chars[d].pos, self.chars[d].facing)
                    }
                    None => continue,
                };
                if !boxes_overlap(&atk, &hurt) {
                    continue;
                }
                let def_type = self.chars[d].state.state_type;
                // `hitflag`: the defender's posture must be hittable.
                if !flag_allows(&hd.hitflag, def_type) {
                    continue;
                }
                // HitBy / NotHitBy checks precede target registration and
                // consuming the active HitDef, so an invulnerable defender
                // does not waste the attack.
                if !hit_by_allows(&self.chars[d].hit_by, &hd.attr, a, self.chars[a].player_id) {
                    continue;
                }
                let facing = self.chars[a].facing;
                if let Some(h) = self.chars[a].hitdef.as_mut() {
                    h.already_hit = true;
                }
                // A successful hit registers the defender as a target.
                let unique_target = !self.chars[a].targets.contains(&d);
                if unique_target && self.chars[a].targets.len() < 8 {
                    self.chars[a].targets.push(d);
                    self.chars[a].uniq_hit_count = self.chars[a].uniq_hit_count.saturating_add(1);
                }
                self.chars[a].hit_count = self.chars[a].hit_count.saturating_add(1);
                let hit_id = self.chars[a].player_id.unwrap_or(a as i32);
                self.chars[a].target_hit_ids.insert(d, hit_id);
                // Guard: a guarding defender facing the attacker blocks the hit
                // when `guardflag` allows its posture.
                if self.chars[d].guarding
                    && self.chars[d].facing * facing < 0.0
                    && flag_allows(&hd.guardflag, def_type)
                {
                    self.chars[a].hitpause = 2;
                    let def = &mut self.chars[d];
                    def.hitpause = 2;
                    def.life = def.life.saturating_sub(hd.guard_damage);
                    def.vel[0] = facing * def.facing; // small block pushback
                    self.chars[a].move_contact_time = -1;
                    self.chars[a].move_contact_type = 1;
                    self.chars[a].guard_count = self.chars[a].guard_count.saturating_add(1);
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
                self.chars[a].hitpause = hd.pause_attacker;
                self.chars[a].move_contact_time = -1;
                self.chars[a].move_contact_type = 0;
                let (hit_state, hit_vel) = match def_type {
                    StateType::A => (5020, hd.air_velocity),
                    StateType::C => (5001, hd.ground_velocity),
                    _ => (5000, hd.ground_velocity),
                };
                {
                    let def = &mut self.chars[d];
                    def.life = def.life.saturating_sub(hd.damage);
                    def.state.prev_no = def.state.no;
                    def.state.no = hit_state;
                    def.state.time = 0;
                    def.state.ps.clear();
                    def.hitdef = None;
                    def.last_hit_attr = hd.attr.clone();
                    def.fall = hd.fall;
                }
                // Apply the actual get-hit StateDef (move type, physics,
                // animation and ctrl) instead of only changing the state number.
                if let Err(error) = self.enter_state(d) {
                    self.warnings.insert(error.to_string());
                }
                let def = &mut self.chars[d];
                def.vel = [facing * def.facing * hit_vel[0], hit_vel[1]];
                def.hit_vel = def.vel;
                def.hitstun = hd.hittime;
                def.hitpause = hd.pause_defender;
                break;
            }
        }
    }
}

/// Applies a `Target*` controller: triggers are already checked. Targets are
/// stored as indices into `chars`; `id` filters by 1-based player number.
fn run_target_controller(
    ctrl: &CompiledController,
    chars: &mut [CharState],
    i: usize,
    redirects: &vm::RedirectContext<'_>,
) -> Result<ExecResult, EvalError> {
    let id = param_i32_with_redirects(ctrl, "id", &chars[i], redirects)?;
    let matches = |t: usize| match id {
        Some(id) if id >= 0 => t as i32 + 1 == id,
        _ => true,
    };
    match ctrl.name.as_str() {
        "targetadd" => {
            let pid =
                param_i32_with_redirects(ctrl, "playerid", &chars[i], redirects)?.unwrap_or(0);
            if pid > 0 {
                let idx = (pid - 1) as usize;
                if idx < chars.len() && idx != i && !chars[i].targets.contains(&idx) {
                    chars[i].targets.push(idx);
                    let hit_id = chars[idx].player_id.unwrap_or(pid);
                    chars[i].target_hit_ids.insert(idx, hit_id);
                }
            }
        }
        "targetdrop" => {
            let exclude = param_i32_with_redirects(ctrl, "excludeid", &chars[i], redirects)?;
            let removed = {
                let list = &mut chars[i].targets;
                if let Some(ex) = exclude {
                    let removed: Vec<usize> = list
                        .iter()
                        .copied()
                        .filter(|&t| t as i32 + 1 != ex)
                        .collect();
                    list.retain(|&t| t as i32 + 1 == ex);
                    removed
                } else {
                    let removed = list.clone();
                    list.clear();
                    removed
                }
            };
            for target in removed {
                chars[i].target_hit_ids.remove(&target);
            }
        }
        _ => {
            let targets: Vec<usize> = chars[i]
                .targets
                .iter()
                .copied()
                .filter(|&t| t < chars.len() && matches(t))
                .collect();
            match ctrl.name.as_str() {
                "targetlifeadd" => {
                    let v =
                        param_i32_with_redirects(ctrl, "value", &chars[i], redirects)?.unwrap_or(0);
                    for t in targets {
                        chars[t].life = chars[t].life.wrapping_add(v);
                    }
                }
                "targetpoweradd" => {
                    let v =
                        param_i32_with_redirects(ctrl, "value", &chars[i], redirects)?.unwrap_or(0);
                    for t in targets {
                        chars[t].power = chars[t].power.wrapping_add(v);
                    }
                }
                "targetdizzypointsadd" => {
                    let v =
                        param_i32_with_redirects(ctrl, "value", &chars[i], redirects)?.unwrap_or(0);
                    for t in targets {
                        chars[t].dizzy_points = chars[t].dizzy_points.wrapping_add(v);
                    }
                }
                "targetguardpointsadd" => {
                    let v =
                        param_i32_with_redirects(ctrl, "value", &chars[i], redirects)?.unwrap_or(0);
                    for t in targets {
                        chars[t].guard_points = chars[t].guard_points.wrapping_add(v);
                    }
                }
                "targetredlifeadd" => {
                    let v =
                        param_i32_with_redirects(ctrl, "value", &chars[i], redirects)?.unwrap_or(0);
                    for t in targets {
                        chars[t].red_life = chars[t].red_life.wrapping_add(v);
                    }
                }
                "targetscoreadd" => {
                    let v =
                        param_i32_with_redirects(ctrl, "value", &chars[i], redirects)?.unwrap_or(0);
                    for t in targets {
                        chars[t].score = chars[t].score.wrapping_add(v);
                    }
                }
                "targetveladd" => {
                    let x =
                        param_f32_with_redirects(ctrl, "x", &chars[i], redirects)?.unwrap_or(0.0);
                    let y =
                        param_f32_with_redirects(ctrl, "y", &chars[i], redirects)?.unwrap_or(0.0);
                    for t in targets {
                        chars[t].vel[0] += x;
                        chars[t].vel[1] += y;
                    }
                }
                "targetvelset" => {
                    let x = param_f32_with_redirects(ctrl, "x", &chars[i], redirects)?;
                    let y = param_f32_with_redirects(ctrl, "y", &chars[i], redirects)?;
                    for t in targets {
                        let ch = &mut chars[t];
                        ch.vel[0] = x.unwrap_or(ch.vel[0]);
                        ch.vel[1] = y.unwrap_or(ch.vel[1]);
                    }
                }
                "targetstate" => {
                    if let Some(v) = param_i32_with_redirects(ctrl, "value", &chars[i], redirects)?
                    {
                        for t in targets {
                            let ch = &mut chars[t];
                            ch.state.prev_no = ch.state.no;
                            ch.state.no = v;
                            ch.state.time = 0;
                            ch.anim_time = 0;
                        }
                    }
                }
                "targetfacing" => {
                    if let Some(v) = param_i32_with_redirects(ctrl, "value", &chars[i], redirects)?
                    {
                        for t in targets {
                            chars[t].facing = v as f32;
                        }
                    }
                }
                _ => return Ok(ExecResult::Unsupported),
            }
        }
    }
    Ok(ExecResult::Executed)
}

#[cfg(test)]
mod input_runtime_tests {
    use super::*;

    fn sim_with_cns(text: &str) -> Sim {
        let cns = CnsFile::parse(text).unwrap();
        let table = StateTable::from_cns(&cns).unwrap();
        let mut sim = Sim::new(StateTable::default());
        sim.add_char_with(CharState::default(), table, AnimationTable::default());
        sim
    }

    #[test]
    fn common_state_persistent_is_tracked_separately_from_current_state() {
        let mut sim = sim_with_cns(
            "[Statedef -2]\n[State -2, count]\ntype = VarAdd\nv = 0\nvalue = 1\npersistent = 2\ntrigger1 = 1\n[Statedef 0]\ntype = S\nphysics = S\n",
        );
        sim.run_common_state(0, -2, false).unwrap();
        assert_eq!(sim.chars[0].vars[0], 1);
        sim.run_common_state(0, -2, false).unwrap();
        assert_eq!(sim.chars[0].vars[0], 1);
        sim.run_common_state(0, -2, false).unwrap();
        assert_eq!(sim.chars[0].vars[0], 2);
    }

    #[test]
    fn ignore_hit_pause_controllers_run_without_advancing_state_time() {
        let mut sim = sim_with_cns(
            "[Statedef -2]\n[State -2, during hitpause]\ntype = VarAdd\nv = 2\nvalue = 1\nignorehitpause = 1\npersistent = 0\ntrigger1 = 1\n[Statedef 0]\ntype = S\nphysics = S\n[State 0, during hitpause]\ntype = VarAdd\nv = 0\nvalue = 1\nignorehitpause = 1\npersistent = 0\ntrigger1 = 1\n[State 0, frozen controller]\ntype = VarAdd\nv = 1\nvalue = 1\ntrigger1 = 1\n",
        );
        sim.chars[0].hitpause = 2;
        sim.chars[0].vel[0] = 3.0;
        sim.tick().unwrap();
        sim.tick().unwrap();
        assert_eq!(sim.chars[0].vars[0], 1);
        assert_eq!(sim.chars[0].vars[1], 0);
        assert_eq!(sim.chars[0].vars[2], 1);
        assert_eq!(sim.chars[0].pos[0], 0.0);
        assert_eq!(sim.chars[0].state.time, 0);
        assert_eq!(sim.chars[0].anim_time, 0);
    }

    #[test]
    fn hitpause_state_change_reconciles_persistent_counters() {
        let mut sim = sim_with_cns(
            "[Statedef 0]\ntype = S\nphysics = S\n[Statedef 200]\ntype = S\nphysics = S\n[State 200, once]\ntype = VarAdd\nv = 0\nvalue = 1\npersistent = 0\ntrigger1 = 1\n[State 200, timed]\ntype = VarAdd\nv = 1\nvalue = 1\npersistent = 2\ntrigger1 = 1\n",
        );
        sim.chars[0].state.ps = vec![4, i32::MAX];
        sim.chars[0].pending_state = Some(200);
        sim.tick_hitpause_char(0).unwrap();
        assert_eq!(sim.chars[0].state.no, 200);
        assert_eq!(sim.chars[0].state.ps, vec![i32::MAX, 2]);
    }

    #[test]
    fn hit_by_attr_matches_state_and_attack_components_independently() {
        let slot = HitBySlot {
            attr: Some("S, NA".into()),
            time: -1,
            ..HitBySlot::default()
        };
        let slots = [slot, HitBySlot::default()];
        assert!(hit_by_allows(&slots, "S, NA", 0, Some(10)));
        assert!(!hit_by_allows(&slots, "C, NA", 0, Some(10)));
        assert!(!hit_by_allows(&slots, "S, SA", 0, Some(10)));
    }

    #[test]
    fn not_hit_by_blocks_when_either_attr_component_matches() {
        let slot = HitBySlot {
            attr: Some("S, NA".into()),
            time: -1,
            not: true,
            ..HitBySlot::default()
        };
        let slots = [slot, HitBySlot::default()];
        assert!(!hit_by_allows(&slots, "S, SA", 0, Some(10)));
        assert!(!hit_by_allows(&slots, "C, NA", 0, Some(10)));
        assert!(hit_by_allows(&slots, "C, SA", 0, Some(10)));
    }

    #[test]
    fn hit_by_stack_slots_use_or_while_regular_slots_use_and() {
        let first = HitBySlot {
            attr: Some("S, NA".into()),
            time: -1,
            ..HitBySlot::default()
        };
        let second = HitBySlot {
            attr: Some("C, SA".into()),
            time: -1,
            ..HitBySlot::default()
        };
        let regular = [first.clone(), second.clone()];
        assert!(!hit_by_allows(&regular, "S, NA", 0, Some(10)));

        let stacked = [
            HitBySlot {
                stack: true,
                ..first
            },
            HitBySlot {
                stack: true,
                ..second
            },
        ];
        assert!(hit_by_allows(&stacked, "S, NA", 0, Some(10)));
        assert!(!hit_by_allows(&stacked, "A, HA", 0, Some(10)));
    }

    #[test]
    fn hit_by_player_filters_and_duration_follow_controller_parameters() {
        let mut sim = sim_with_cns(
            "[Statedef 0]\ntype = S\nphysics = S\n[State 0, player-specific HitBy]\ntype = HitBy\nattr = S, NA\nslot = 2\ntime = 4\nplayerno = 2\nplayerid = 77\nstack = 1\npersistent = 0\ntrigger1 = 1\n",
        );
        sim.chars[0].player_id = Some(12);
        sim.chars[0].life = 1000;
        sim.tick().unwrap();

        let slot = &sim.chars[0].hit_by[2];
        assert_eq!(slot.time, 3);
        assert_eq!(slot.attr.as_deref(), Some("S, NA"));
        assert_eq!(slot.player_no, Some(1));
        assert_eq!(slot.player_id, Some(77));
        assert!(slot.stack);
    }

    #[test]
    fn hit_by_timer_freezes_during_hitpause_and_expires_afterward() {
        let mut sim = sim_with_cns("[Statedef 0]\ntype = S\nphysics = S\n");
        sim.chars[0].life = 1000;
        sim.chars[0].hit_by[0] = HitBySlot {
            attr: Some("S, NA".into()),
            time: 2,
            ..HitBySlot::default()
        };
        sim.tick().unwrap();
        assert_eq!(sim.chars[0].hit_by[0].time, 1);

        sim.chars[0].hitpause = 1;
        sim.tick().unwrap();
        assert_eq!(sim.chars[0].hit_by[0].time, 1);

        sim.tick().unwrap();
        assert_eq!(sim.chars[0].hit_by[0].time, 0);
        assert_eq!(sim.chars[0].hit_by[0].attr, None);
    }

    #[test]
    fn double_tap_forward_enters_run_state() {
        let mut sim = sim_with_cns(
            "[Statedef 0]\ntype = S\nphysics = S\nctrl = 1\n[Statedef 100]\ntype = S\nphysics = S\n",
        );
        sim.chars[0].commands = vec!["holdfwd".into(), "doubletapfwd".into()];
        sim.tick().unwrap();
        assert_eq!(sim.chars[0].state.no, 100);
    }

    #[test]
    fn jump_and_crouch_inputs_enter_common_movement_states() {
        let mut sim = sim_with_cns(
            "[Statedef 0]\ntype = S\nphysics = S\nctrl = 1\n[Statedef 10]\ntype = C\nphysics = C\n[Statedef 40]\ntype = S\nphysics = S\nctrl = 0\n",
        );
        sim.chars[0].commands = vec!["holddown".into()];
        sim.tick().unwrap();
        assert_eq!(sim.chars[0].state.no, 10);

        // Use a fresh round: a single-character Sim ends its round after the
        // first tick, which correctly blocks further player input.
        let mut jump_sim = sim_with_cns(
            "[Statedef 0]\ntype = S\nphysics = S\nctrl = 1\n[Statedef 40]\ntype = S\nphysics = S\nctrl = 0\n",
        );
        jump_sim.chars[0].commands = vec!["holdup".into()];
        jump_sim.tick().unwrap();
        assert_eq!(jump_sim.chars[0].state.no, 40);
    }

    #[test]
    fn round_reset_reapplies_state_zero_properties() {
        let mut sim = sim_with_cns(
            "[Statedef 0]\ntype = S\nphysics = S\nanim = 5\nctrl = 0\n[Statedef 200]\ntype = S\nphysics = N\nanim = 200\nctrl = 1\n",
        );
        sim.chars[0].state.no = 200;
        sim.chars[0].ctrl = true;
        sim.start_round();
        assert_eq!(sim.chars[0].state.no, 0);
        assert_eq!(sim.chars[0].anim_no, 5);
        assert!(!sim.chars[0].ctrl);
    }

    #[test]
    fn forward_input_enters_the_character_walk_state() {
        let mut sim = sim_with_cns(
            "[Statedef 0]\ntype = S\nphysics = S\nctrl = 1\n[Statedef 20]\ntype = S\nphysics = S\n[State 20, walk]\ntype = VelSet\nx = 3\ntrigger1 = command = \"holdfwd\"\n",
        );
        sim.chars[0].commands.push("holdfwd".into());
        sim.tick().unwrap();
        assert_eq!(sim.chars[0].state.no, 20);
        assert!(sim.chars[0].pos[0] > 0.0);
    }
}
