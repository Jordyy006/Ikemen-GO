//! Rollback-friendly simulation state, designed before the VM is written.
//!
//! Ported from `StateState` in `src/char.go` and the snapshot part of
//! `GameState` in `src/state.go` (replay-v100). Every per-frame value here is
//! plain `Clone + PartialEq` data: no asset handles, no pointers into caches,
//! so a snapshot is a cheap clone. Fields are added as the matching Go code is
//! ported; this is a skeleton, not yet a complete match snapshot.

use ikemen_vm::{MoveType, StateType};

/// Per-character state machine state (`StateState` in `src/char.go`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateState {
    pub state_type: StateType,
    pub prev_state_type: StateType,
    pub move_type: MoveType,
    pub prev_move_type: MoveType,
    pub store_move_type: bool,
    /// Stored as `StateType` in Go (`physics StateType`).
    pub physics: StateType,
    pub ps: Vec<i32>,
    pub no: i32,
    pub prev_no: i32,
    pub time: i32,
}

impl Default for StateState {
    fn default() -> Self {
        Self {
            state_type: StateType::S,
            prev_state_type: StateType::S,
            move_type: MoveType::I,
            prev_move_type: MoveType::I,
            store_move_type: false,
            physics: StateType::S,
            ps: Vec::new(),
            no: 0,
            prev_no: 0,
            time: 0,
        }
    }
}

impl StateState {
    /// `changeStateType`.
    pub fn change_state_type(&mut self, t: StateType) {
        self.prev_state_type = self.state_type;
        self.state_type = t;
    }

    /// `changeMoveType`.
    pub fn change_move_type(&mut self, t: MoveType) {
        self.prev_move_type = self.move_type;
        self.move_type = t;
    }

    /// `clear`: resets to standing/idle/neutral physics.
    pub fn clear(&mut self) {
        self.change_state_type(StateType::S);
        self.change_move_type(MoveType::I);
        self.physics = StateType::N;
        self.ps.clear();
        self.no = 0;
        self.prev_no = 0;
        self.time = 0;
    }
}

/// Running state of an active `HitDef` controller (`HitDef` in `char.go`,
/// reduced to the fields the combat loop needs so far).
#[derive(Debug, Clone, PartialEq)]
pub struct HitDefRun {
    pub damage: i32,
    /// Second `damage` value: damage dealt on a guarded hit.
    pub guard_damage: i32,
    /// A hit already connected: this hitdef activation cannot hit again.
    pub already_hit: bool,
    /// `hittime`: hitstun applied on hit.
    pub hittime: i32,
    /// `fall`: whether the hit reaction should enter the downed/fall sequence.
    pub fall: bool,
    /// `pausetime` first value: hitpause of the attacker.
    pub pause_attacker: i32,
    /// `pausetime` second value: hitpause of the defender.
    pub pause_defender: i32,
    /// `hitflag` letters (default `MAF`): H/L/A/F/M.
    pub hitflag: String,
    /// `guardflag` letters (default `MA`): H/L/A/M.
    pub guardflag: String,
    /// `air.velocity` knockback for an airborne defender.
    pub air_velocity: [f32; 2],
    /// `ground.velocity` knockback for a grounded defender.
    pub ground_velocity: [f32; 2],
    /// `attr` (e.g. `S, NA`), uppercased and trimmed.
    pub attr: String,
}

/// One active HitBy / NotHitBy slot. The eight slots are shared by both
/// controllers, matching the engine's per-character slot table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HitBySlot {
    /// Attack attribute expression, for example "S, NA". None means no
    /// attribute constraint was supplied.
    pub attr: Option<String>,
    /// Remaining ticks; 0 is inactive and a negative value is indefinite.
    pub time: i32,
    pub not: bool,
    /// 0-based player number constraint.
    pub player_no: Option<usize>,
    /// Engine player ID constraint (distinct from player number).
    pub player_id: Option<i32>,
    /// Stacked slots use OR between themselves; non-stacked slots use AND.
    pub stack: bool,
}

/// Kind of spawned entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityKind {
    Explod,
    Helper,
    Projectile,
}

/// A spawned effect (reduced Explod/Helper/Projectile entity).
#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    pub kind: EntityKind,
    pub owner: usize,
    /// `id` parameter (ModifyExplod / RemoveExplod matching).
    pub id: i32,
    pub anim_no: i32,
    /// Animation played when a projectile hits (`projhitanim`, 0 = none).
    pub hit_anim: i32,
    pub pos: [f32; 2],
    pub vel: [f32; 2],
    pub anim_time: i32,
    /// Remaining ticks, `-1` = forever.
    pub life: i32,
    pub damage: i32,
    /// Helper state number and elapsed ticks.
    pub state_no: i32,
    pub state_time: i32,
}

/// Extra per-character state for controllers whose subsystem is not simulated
/// yet (visual effects, clipboard, spawn requests, map variables, ...).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CharExt {
    pub afterimage_time: i32,
    pub angle_draw: bool,
    pub env_shake: i32,
    pub pause: i32,
    pub super_pause: i32,
    pub zoom: f32,
    pub sound: Option<(i32, i32)>,
    pub clipboard: Vec<String>,
    pub asserts: Vec<String>,
    pub spawns: Vec<String>,
    pub map: std::collections::BTreeMap<String, i32>,
    pub destroy: bool,
    pub bind_to: Option<i32>,
    /// Names recorded for controllers with no simulated subsystem yet.
    pub custom: Vec<String>,
    /// Main numeric value of auxiliary controllers keyed by controller name.
    pub values: std::collections::BTreeMap<String, i32>,
    /// Main raw parameter text of auxiliary controllers keyed by controller name.
    pub records: std::collections::BTreeMap<String, String>,
    /// `MatchRestart` requested.
    pub match_restart: bool,
    /// Entities requested by controllers this tick (drained by the sim).
    pub spawn_queue: Vec<Entity>,
}

/// Default number of integer/fvar variables per character.
pub const DEFAULT_VAR_COUNT: usize = 60;
pub const DEFAULT_FVAR_COUNT: usize = 40;

/// Core per-character simulation values. This is a skeleton: fields are added
/// as the matching Go code (`char.go`) is ported.
#[derive(Debug, Clone, PartialEq)]
pub struct CharState {
    pub state: StateState,
    pub pos: [f32; 2],
    pub vel: [f32; 2],
    pub facing: f32,
    /// Engine player ID. Root players are assigned their simulation index
    /// when added unless a caller supplies an explicit ID.
    pub player_id: Option<i32>,
    /// Team side used by Enemy/Partner redirections (0-based).
    pub team_side: Option<i32>,
    /// Character index of the helper's immediate parent, when applicable.
    pub parent_index: Option<usize>,
    /// Character index of the root character for helper contexts.
    pub root_index: Option<usize>,
    /// Character index owning the currently executing state.
    pub state_owner_index: Option<usize>,
    /// `AnimTime`: elapsed minus total duration (0 when the action ends).
    pub anim_remaining: i32,
    pub life: i32,
    pub power: i32,
    pub anim_no: i32,
    pub anim_time: i32,
    /// 1-based index of the current animation frame (`animelem`).
    pub anim_elem: i32,
    /// Command names triggered this tick (`command = "name"`).
    pub commands: Vec<String>,
    /// Per-character vertical acceleration (`yaccel`, 0.44 by default).
    pub gravity: f32,
    /// Character constants read by `const(...)` (`velocity.walk.fwd.x`,
    /// `movement.yaccel`, `data.life`, ...).
    pub constants: std::collections::BTreeMap<String, f32>,
    /// Character coordinate space (`[Info] localcoord`), 320x240 by default.
    pub localcoord: [f32; 2],
    /// ZSS local variables (`$name`), cleared on state entry.
    pub locals: std::collections::BTreeMap<String, f32>,
    /// ZSS `sysVar(n)` values.
    pub sysvars: std::collections::BTreeMap<i32, i32>,
    /// Persistent counters for the independent common states -4 through -1.
    pub common_state_ps: std::collections::BTreeMap<i32, Vec<i32>>,
    /// Global frame counter (`gameTime`).
    pub game_time: i32,
    pub ctrl: bool,
    /// `var(n)` values.
    pub vars: Vec<i32>,
    /// `fvar(n)` values.
    pub fvars: Vec<f32>,
    /// State requested by `ChangeState`, applied at the end of the tick.
    pub pending_state: Option<i32>,
    /// Active attack definition, cleared when the character changes state.
    pub hitdef: Option<HitDefRun>,
    /// Remaining hitstun ticks (reduced `GetHitVar`), set by a successful hit.
    pub hitstun: i32,
    /// Remaining hitpause ticks: the character is frozen while > 0.
    pub hitpause: i32,
    /// Shared eight-slot HitBy / NotHitBy table.
    pub hit_by: [HitBySlot; 8],
    /// Blocking flag derived from the player's facing-relative back input.
    pub guarding: bool,
    /// `sprPriority`.
    pub spr_priority: i32,
    /// `redLife` (life drain preview).
    pub red_life: i32,
    /// `guardPoints` / `dizzyPoints` gauges.
    pub guard_points: i32,
    pub dizzy_points: i32,
    /// `hitAdd` counter and `scoreAdd`.
    pub hit_count: i32,
    /// Number of unique targets hit during the current move.
    pub uniq_hit_count: i32,
    /// Number of guarded contacts during the current move.
    pub guard_count: i32,
    pub score: i32,
    /// Signed move-contact age; negative means contact occurred this frame.
    pub move_contact_time: i32,
    /// Contact type: 0 hit, 1 guarded, 2 reversed.
    pub move_contact_type: i32,
    /// `angleSet`/`angleAdd`/`angleMul` sprite rotation in degrees.
    pub angle: f32,
    /// Extra draw offset (`offset`).
    pub offset: [f32; 2],
    /// Attack/defence multipliers (`attackMulSet`, `defenceMulSet`).
    pub attack_dist: f32,
    pub attack_mult: f32,
    pub defence_mult: f32,
    /// `groundLevelOffset`.
    pub ground_level_offset: f32,
    /// `hitFallSet` flag.
    pub fall: bool,
    /// `posFreeze`: when set, velocity is not applied.
    pub pos_freeze: bool,
    /// `playerPush` body push enabled.
    pub push_enabled: bool,
    /// `screenBound` camera constraint enabled.
    pub screen_bound: bool,
    /// Indices of the targets this character owns (filled on a successful hit
    /// and by `TargetAdd`).
    pub targets: Vec<usize>,
    /// Hit IDs used by Target(id,index) redirection, keyed by target character index.
    pub target_hit_ids: std::collections::BTreeMap<usize, i32>,
    /// Velocity received from the last hit (`HitVelSet`).
    pub hit_vel: [f32; 2],
    /// Seed of the per-character PRNG used by `VarRandom`.
    pub var_seed: i32,
    /// `attr` of the last hit received (for the `hitdefattr` trigger).
    pub last_hit_attr: String,
    /// `RoundTimeAdd` / `RoundTimeSet` requests, applied by the sim tick.
    pub pending_round_time_add: i32,
    pub pending_round_time_set: Option<i32>,
    /// Push-box width (`Width`: front, back).
    pub size_width: [f32; 2],
    /// `Height`: top, bottom.
    pub size_height: [f32; 2],
    /// `Trans` draw mode.
    pub trans: i32,
    /// `RemapPal` (source, destination) palette indices.
    pub pal_remap: Option<(i32, i32)>,
    /// Auxiliary controller state.
    pub ext: CharExt,
    /// Owned entity counts (`numexplod` / `numhelper` / `numproj`).
    pub num_explod: i32,
    pub num_helper: i32,
    pub num_proj: i32,
}

impl Default for CharState {
    fn default() -> Self {
        Self {
            state: StateState::default(),
            pos: [0.0, 0.0],
            vel: [0.0, 0.0],
            facing: 1.0,
            player_id: None,
            team_side: None,
            parent_index: None,
            root_index: None,
            state_owner_index: None,
            anim_remaining: 0,
            life: 0,
            power: 0,
            anim_no: 0,
            anim_time: 0,
            anim_elem: 0,
            commands: Vec::new(),
            gravity: 0.44,
            constants: default_constants(),
            localcoord: [320.0, 240.0],
            locals: std::collections::BTreeMap::new(),
            sysvars: std::collections::BTreeMap::new(),
            common_state_ps: std::collections::BTreeMap::new(),
            game_time: 0,
            ctrl: true,
            vars: vec![0; DEFAULT_VAR_COUNT],
            fvars: vec![0.0; DEFAULT_FVAR_COUNT],
            pending_state: None,
            hitdef: None,
            hitstun: 0,
            hitpause: 0,
            hit_by: std::array::from_fn(|_| HitBySlot::default()),
            guarding: false,
            spr_priority: 0,
            red_life: 0,
            guard_points: 0,
            dizzy_points: 0,
            hit_count: 0,
            uniq_hit_count: 0,
            guard_count: 0,
            score: 0,
            move_contact_time: 0,
            move_contact_type: 0,
            angle: 0.0,
            offset: [0.0, 0.0],
            attack_dist: 0.0,
            attack_mult: 1.0,
            defence_mult: 1.0,
            ground_level_offset: 0.0,
            fall: false,
            pos_freeze: false,
            push_enabled: true,
            screen_bound: true,
            targets: Vec::new(),
            target_hit_ids: std::collections::BTreeMap::new(),
            hit_vel: [0.0, 0.0],
            var_seed: 1,
            last_hit_attr: String::new(),
            pending_round_time_add: 0,
            pending_round_time_set: None,
            size_width: [16.0, 16.0],
            size_height: [60.0, 0.0],
            trans: 0,
            pal_remap: None,
            ext: CharExt::default(),
            num_explod: 0,
            num_helper: 0,
            num_proj: 0,
        }
    }
}

impl CharState {
    /// Applies a `ChangeState` request at the end of the tick
    /// (`prevno` <- `no`, `no` <- target, state time reset).
    pub fn apply_pending_state(&mut self) {
        if let Some(target) = self.pending_state.take() {
            self.state.prev_no = self.state.no;
            self.state.no = target;
            self.state.time = 0;
        }
    }
}

/// Global per-frame state (`SystemStateVars` in `src/system.go`, subset).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemState {
    pub rand_seed: i32,
    pub match_time: i32,
    pub cur_round_time: i32,
    pub persist_round_count: i32,
    pub cur_play_time: i32,
    pub pause_time: i32,
    pub super_time: i32,
    pub match_no: i32,
    pub round_no: i32,
    pub intro: i32,
    pub win_team: i32,
    pub draws: i32,
    pub special_flag: u32,
}

/// Rollback snapshot of one simulation frame (`GameState` rollback fields).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GameState {
    pub frame: i32,
    /// Seed of `ikemen_core::Rng` at the start of the frame
    /// (mirrors `SystemStateVars.randseed`).
    pub rng_seed: i32,
    pub system: SystemState,
    pub chars: Vec<CharState>,
    pub round: RoundState,
    pub entities: Vec<Entity>,
}

/// Round progress that a rollback must restore.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoundState {
    pub time: i32,
    pub over: bool,
    pub winner: Option<usize>,
    pub wins: Vec<u32>,
}

impl GameState {
    /// Copies the RNG seed into `system.rand_seed`-independent field used by
    /// `ikemen_core::Rng`: call after `Rng::random()` to keep both views synced.
    pub fn sync_rng(&mut self, rng: &ikemen_core::Rng) {
        self.rng_seed = rng.seed();
        self.system.rand_seed = rng.seed();
    }
}

impl GameState {
    /// FNV-1a 32-bit checksum over a canonical byte encoding of the skeleton.
    /// Mirrors `GameState.Checksum`'s intent (debug equality check).
    pub fn checksum(&self) -> u32 {
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(&self.frame.to_le_bytes());
        bytes.extend_from_slice(&self.rng_seed.to_le_bytes());
        let s = &self.system;
        for v in [
            s.rand_seed,
            s.match_time,
            s.cur_round_time,
            s.persist_round_count,
            s.cur_play_time,
            s.pause_time,
            s.super_time,
            s.match_no,
            s.round_no,
            s.intro,
            s.win_team,
            s.draws,
        ] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes.extend_from_slice(&s.special_flag.to_le_bytes());
        bytes.extend_from_slice(&(self.chars.len() as u32).to_le_bytes());
        for c in &self.chars {
            bytes.push(state_type_code(c.state.state_type));
            bytes.push(state_type_code(c.state.prev_state_type));
            bytes.push(move_type_code(c.state.move_type));
            bytes.push(move_type_code(c.state.prev_move_type));
            bytes.push(u8::from(c.state.store_move_type));
            bytes.push(state_type_code(c.state.physics));
            bytes.extend_from_slice(&(c.state.ps.len() as u32).to_le_bytes());
            for v in &c.state.ps {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            bytes.extend_from_slice(&c.state.no.to_le_bytes());
            bytes.extend_from_slice(&c.state.prev_no.to_le_bytes());
            bytes.extend_from_slice(&c.state.time.to_le_bytes());
            bytes.extend_from_slice(&c.pos[0].to_bits().to_le_bytes());
            bytes.extend_from_slice(&c.pos[1].to_bits().to_le_bytes());
            bytes.extend_from_slice(&c.vel[0].to_bits().to_le_bytes());
            bytes.extend_from_slice(&c.vel[1].to_bits().to_le_bytes());
            bytes.extend_from_slice(&c.facing.to_bits().to_le_bytes());
            match c.player_id {
                Some(id) => {
                    bytes.push(1);
                    bytes.extend_from_slice(&id.to_le_bytes());
                }
                None => bytes.push(0),
            }
            match c.team_side {
                Some(side) => {
                    bytes.push(1);
                    bytes.extend_from_slice(&side.to_le_bytes());
                }
                None => bytes.push(0),
            }
            for index in [c.parent_index, c.root_index, c.state_owner_index] {
                match index {
                    Some(index) => {
                        bytes.push(1);
                        bytes.extend_from_slice(&(index as u32).to_le_bytes());
                    }
                    None => bytes.push(0),
                }
            }
            bytes.extend_from_slice(&c.life.to_le_bytes());
            bytes.extend_from_slice(&c.power.to_le_bytes());
            bytes.extend_from_slice(&c.anim_no.to_le_bytes());
            bytes.extend_from_slice(&c.anim_time.to_le_bytes());
            bytes.extend_from_slice(&c.anim_elem.to_le_bytes());
            bytes.extend_from_slice(&c.gravity.to_bits().to_le_bytes());
            bytes.extend_from_slice(&(c.commands.len() as u32).to_le_bytes());
            for cmd in &c.commands {
                bytes.extend_from_slice(&(cmd.len() as u32).to_le_bytes());
                bytes.extend_from_slice(cmd.as_bytes());
            }
            bytes.push(u8::from(c.ctrl));
            bytes.extend_from_slice(&(c.vars.len() as u32).to_le_bytes());
            for v in &c.vars {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            bytes.extend_from_slice(&(c.fvars.len() as u32).to_le_bytes());
            for v in &c.fvars {
                bytes.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            match c.pending_state {
                Some(v) => {
                    bytes.push(1);
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
                None => bytes.push(0),
            }
            match &c.hitdef {
                Some(h) => {
                    bytes.push(1);
                    bytes.extend_from_slice(&h.damage.to_le_bytes());
                    bytes.extend_from_slice(&h.guard_damage.to_le_bytes());
                    bytes.push(u8::from(h.already_hit));
                    bytes.extend_from_slice(&h.hittime.to_le_bytes());
                    bytes.push(u8::from(h.fall));
                    bytes.extend_from_slice(&h.pause_attacker.to_le_bytes());
                    bytes.extend_from_slice(&h.pause_defender.to_le_bytes());
                    for flag in [&h.hitflag, &h.guardflag] {
                        bytes.extend_from_slice(&(flag.len() as u32).to_le_bytes());
                        bytes.extend_from_slice(flag.as_bytes());
                    }
                    for v in [
                        h.air_velocity[0],
                        h.air_velocity[1],
                        h.ground_velocity[0],
                        h.ground_velocity[1],
                    ] {
                        bytes.extend_from_slice(&v.to_bits().to_le_bytes());
                    }
                    bytes.extend_from_slice(&(h.attr.len() as u32).to_le_bytes());
                    bytes.extend_from_slice(h.attr.as_bytes());
                }
                None => bytes.push(0),
            }
            bytes.extend_from_slice(&c.hitstun.to_le_bytes());
            bytes.extend_from_slice(&c.hitpause.to_le_bytes());
            for slot in &c.hit_by {
                bytes.extend_from_slice(&slot.time.to_le_bytes());
                bytes.push(u8::from(slot.not));
                bytes.push(u8::from(slot.stack));
                match slot.attr.as_deref() {
                    Some(attr) => {
                        bytes.push(1);
                        bytes.extend_from_slice(&(attr.len() as u32).to_le_bytes());
                        bytes.extend_from_slice(attr.as_bytes());
                    }
                    None => bytes.push(0),
                }
                match slot.player_no {
                    Some(player_no) => {
                        bytes.push(1);
                        bytes.extend_from_slice(&(player_no as u32).to_le_bytes());
                    }
                    None => bytes.push(0),
                }
                match slot.player_id {
                    Some(player_id) => {
                        bytes.push(1);
                        bytes.extend_from_slice(&player_id.to_le_bytes());
                    }
                    None => bytes.push(0),
                }
            }
            bytes.push(u8::from(c.guarding));
            for v in [
                c.spr_priority,
                c.red_life,
                c.guard_points,
                c.dizzy_points,
                c.hit_count,
                c.uniq_hit_count,
                c.guard_count,
                c.score,
                c.move_contact_time,
                c.move_contact_type,
            ] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            for v in [
                c.angle,
                c.offset[0],
                c.offset[1],
                c.attack_dist,
                c.attack_mult,
                c.defence_mult,
                c.ground_level_offset,
            ] {
                bytes.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            bytes.extend_from_slice(&[
                u8::from(c.fall),
                u8::from(c.pos_freeze),
                u8::from(c.push_enabled),
                u8::from(c.screen_bound),
            ]);
            bytes.extend_from_slice(&(c.targets.len() as u32).to_le_bytes());
            for v in c.hit_vel {
                bytes.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            for t in &c.targets {
                bytes.extend_from_slice(&(*t as u32).to_le_bytes());
            }
            bytes.extend_from_slice(&(c.target_hit_ids.len() as u32).to_le_bytes());
            for (target, hit_id) in &c.target_hit_ids {
                bytes.extend_from_slice(&(*target as u32).to_le_bytes());
                bytes.extend_from_slice(&hit_id.to_le_bytes());
            }
            bytes.extend_from_slice(&c.var_seed.to_le_bytes());
            bytes.extend_from_slice(&(c.last_hit_attr.len() as u32).to_le_bytes());
            bytes.extend_from_slice(c.last_hit_attr.as_bytes());
            bytes.extend_from_slice(&c.pending_round_time_add.to_le_bytes());
            match c.pending_round_time_set {
                Some(v) => {
                    bytes.push(1);
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
                None => bytes.push(0),
            }
            for v in [
                c.size_width[0],
                c.size_width[1],
                c.size_height[0],
                c.size_height[1],
            ] {
                bytes.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            bytes.extend_from_slice(&c.trans.to_le_bytes());
            match c.pal_remap {
                Some((s, d)) => {
                    bytes.push(1);
                    bytes.extend_from_slice(&s.to_le_bytes());
                    bytes.extend_from_slice(&d.to_le_bytes());
                }
                None => bytes.push(0),
            }
            bytes.extend_from_slice(format!("{:?}", c.ext).as_bytes());
            for v in [c.num_explod, c.num_helper, c.num_proj] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&(self.entities.len() as u32).to_le_bytes());
        for e in &self.entities {
            let kind: u8 = match e.kind {
                EntityKind::Explod => 0,
                EntityKind::Helper => 1,
                EntityKind::Projectile => 2,
            };
            bytes.push(kind);
            bytes.extend_from_slice(&(e.owner as u32).to_le_bytes());
            bytes.extend_from_slice(&e.id.to_le_bytes());
            bytes.extend_from_slice(&e.anim_no.to_le_bytes());
            bytes.extend_from_slice(&e.hit_anim.to_le_bytes());
            for v in [e.pos[0], e.pos[1], e.vel[0], e.vel[1]] {
                bytes.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            bytes.extend_from_slice(&e.anim_time.to_le_bytes());
            bytes.extend_from_slice(&e.life.to_le_bytes());
            bytes.extend_from_slice(&e.damage.to_le_bytes());
            bytes.extend_from_slice(&e.state_no.to_le_bytes());
            bytes.extend_from_slice(&e.state_time.to_le_bytes());
        }
        fnv1a32(&bytes)
    }
}

fn state_type_code(t: StateType) -> u8 {
    match t {
        StateType::S => 0,
        StateType::C => 1,
        StateType::A => 2,
        StateType::L => 3,
        StateType::N => 4,
        StateType::U => 5,
    }
}

fn move_type_code(t: MoveType) -> u8 {
    match t {
        MoveType::I => 0,
        MoveType::A => 1,
        MoveType::H => 2,
        MoveType::U => 3,
    }
}

/// Default character constants, matching `initConstants` / the struct `init`
/// methods in `char.go`. A character's CNS sections override these.
pub fn default_constants() -> std::collections::BTreeMap<String, f32> {
    let mut c = std::collections::BTreeMap::new();
    let defaults: &[(&str, f32)] = &[
        ("data.life", 1000.0),
        ("data.power", 3000.0),
        ("data.attack", 100.0),
        ("data.defence", 100.0),
        ("data.dizzypoints", 1000.0),
        ("data.guardpoints", 1000.0),
        ("data.liedown.time", 60.0),
        ("data.airjuggle", 15.0),
        ("data.sparkno", 2.0),
        ("data.guard.sparkno", 40.0),
        ("data.fall.defence_up", 50.0),
        ("data.fall.defence_mul", 1.5),
        ("movement.yaccel", 0.44),
        ("movement.stand.friction", 0.85),
        ("movement.stand.friction.threshold", 2.0),
        ("movement.crouch.friction", 0.82),
        ("movement.crouch.friction.threshold", 0.05),
        ("movement.airjump.num", 1.0),
        ("movement.airjump.height", 35.0),
        ("size.xscale", 1.0),
        ("size.yscale", 1.0),
        ("size.height", 60.0),
        ("size.attack.dist", 160.0),
        ("size.proj.attack.dist", 90.0),
    ];
    for (k, v) in defaults {
        c.insert((*k).to_string(), *v);
    }
    c
}

/// `hash/fnv` New32a.
fn fnv1a32(data: &[u8]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for &b in data {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_round_trip_is_deterministic() {
        let mut gs = GameState {
            frame: 42,
            rng_seed: 123456,
            chars: vec![CharState::default(), CharState::default()],
            ..GameState::default()
        };
        gs.chars[0].state.no = 200;
        gs.chars[0].pos = [10.0, -20.0];
        gs.chars[0].life = 1000;
        let snapshot = gs.clone();
        let checksum = gs.checksum();

        gs.frame = 43;
        gs.chars[0].life = 0;
        gs.chars[0].state.change_state_type(StateType::C);
        assert_ne!(gs.checksum(), checksum);

        let restored = snapshot;
        assert_eq!(restored.checksum(), checksum);
    }

    #[test]
    fn state_clear_matches_go() {
        let mut st = StateState::default();
        st.change_state_type(StateType::C);
        st.change_move_type(MoveType::A);
        st.no = 10;
        st.time = 5;
        st.clear();
        assert_eq!(st.state_type, StateType::S);
        assert_eq!(st.prev_state_type, StateType::C);
        assert_eq!(st.move_type, MoveType::I);
        assert_eq!(st.prev_move_type, MoveType::A);
        assert_eq!(st.physics, StateType::N);
        assert_eq!((st.no, st.prev_no, st.time), (0, 0, 0));
    }

    fn advance(gs: &mut GameState) {
        gs.frame += 1;
        gs.system.cur_round_time += 1;
        gs.system.rand_seed = gs.system.rand_seed.wrapping_mul(16807).wrapping_add(1);
        gs.chars[0].state.time += 1;
        gs.chars[0].pos[0] += 1.0;
    }

    #[test]
    fn rollback_buffer_replays_deterministically() {
        let mut gs = GameState {
            system: SystemState {
                rand_seed: 1,
                ..SystemState::default()
            },
            chars: vec![CharState::default()],
            ..GameState::default()
        };
        let mut history: Vec<GameState> = Vec::new();
        for _ in 0..10 {
            history.push(gs.clone());
            advance(&mut gs);
        }
        // `gs` is now at frame 10; roll back to the frame-5 snapshot and replay.
        let checkpoint = history[5].clone();
        let mut replay = checkpoint;
        for _ in 0..5 {
            advance(&mut replay);
        }
        assert_eq!(replay, gs);
        assert_eq!(replay.checksum(), gs.checksum());
    }

    #[test]
    fn rng_seed_syncs_into_snapshot() {
        let mut rng = ikemen_core::Rng::new(1234);
        let _ = rng.random();
        let mut gs = GameState::default();
        gs.sync_rng(&rng);
        assert_eq!(gs.rng_seed, rng.seed());
        assert_eq!(gs.system.rand_seed, rng.seed());
    }
}
