#![allow(clippy::field_reassign_with_default)]

use ikemen_air::AnimationTable;
use ikemen_sim::eval::eval;
use ikemen_sim::machine::{CompiledController, ExecResult, Sim, StateTable};
use ikemen_sim::vm;
use ikemen_state::{CharState, Entity, EntityKind};
use ikemen_vm::bytecode::compile;
use ikemen_vm::{parse_expression, CnsFile};

/// Expressions whose bytecode result must equal the direct AST evaluator.
const PARITY: &[&str] = &[
    "time",
    "time + stateno * 2",
    "life > 500 && ctrl",
    "life <= 0 || power > 0",
    "var(3) * 2 + fvar(0)",
    "ifelse(ctrl, 1, 2)",
    "abs(-3)",
    "floor(1.9)",
    "10 / 4",
    "10.0 / 4",
    "-2 ** 2",
    "!(time = 0)",
    "p2life > 0 && (time > 1 || var(3) = 42)",
];

#[test]
fn bytecode_matches_ast_evaluator() {
    let mut ch = CharState::default();
    ch.state.time = 12;
    ch.state.no = 200;
    ch.life = 750;
    ch.power = 0;
    ch.ctrl = true;
    ch.vars[3] = 42;
    ch.fvars[0] = 1.5;

    for src in PARITY {
        let expr = parse_expression(src).unwrap();
        let ops = compile(&expr);
        let ast = eval(&expr, &ch);
        let bytecode = vm::run(&ops, &ch);
        assert_eq!(ast, bytecode, "expression: {src}");
    }
}

#[test]
fn bytecode_short_circuits_like_ast() {
    let ch = CharState::default(); // time = 0
    let same = |src: &str| {
        let e = parse_expression(src).unwrap();
        assert_eq!(eval(&e, &ch), vm::run(&compile(&e), &ch), "{src}");
    };
    same("time = 0 && 1 / 0");
    same("time = 1 && 1 / 0");
    same("time = 0 || 1 / 0");
    same("time = 1 || 1 / 0");
}

fn match_cns() -> &'static str {
    "\
[Statedef 0]
type = S
movetype = I
physics = S
anim = 0

[State 0, wait]
type = ChangeState
value = 200
trigger1 = time = 5

[Statedef 200]
type = A
movetype = A
physics = S
anim = 200

[State 200, init]
type = VarSet
v = 0
value = 1
trigger1 = time = 0

[State 200, move]
type = VelSet
x = 2
y = 0
trigger1 = time = 1

[State 200, add]
type = VarSet
v = 1
value = var(0) + time
trigger1 = time = 2

[State 200, back]
type = ChangeState
value = 0
trigger1 = time = 10
"
}

fn compiled(cns: &str) -> StateTable {
    let file = CnsFile::parse(cns).unwrap();
    StateTable::from_cns(&file).unwrap()
}

#[test]
fn scripted_match_runs_ticks_and_switches_states() {
    let table = compiled(match_cns());
    let mut sim = Sim::new(table);
    let mut ch = CharState {
        life: 1000,
        ..CharState::default()
    };
    ch.anim_no = 0;
    let idx = sim.add_char(ch);

    // Tick 1..5: state 0, no change yet.
    for _ in 0..5 {
        sim.tick().unwrap();
    }
    assert_eq!(sim.chars[idx].state.no, 0);
    assert_eq!(sim.chars[idx].state.time, 5);

    // Tick 6: `time = 5` triggers ChangeState 200; time resets, anim applied.
    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].state.no, 200);
    assert_eq!(sim.chars[idx].state.prev_no, 0);
    assert_eq!(sim.chars[idx].state.time, 0);
    assert_eq!(sim.chars[idx].anim_no, 200);

    // Tick 7: VarSet at time = 0.
    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].vars[0], 1);
    assert_eq!(sim.chars[idx].state.time, 1);

    // Tick 8: VelSet at time = 1, then standing friction (0.85) applies.
    sim.tick().unwrap();
    assert!((sim.chars[idx].vel[0] - 1.7).abs() < 1e-4);
    assert_eq!(sim.chars[idx].vel[1], 0.0);

    // Tick 9: VarSet at time = 2 uses var(0) + time.
    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].vars[1], 3);

    // Continue until `time = 10` in state 200 triggers ChangeState 0.
    while sim.chars[idx].state.no == 200 {
        sim.tick().unwrap();
    }
    assert_eq!(sim.chars[idx].state.no, 0);
    assert_eq!(sim.chars[idx].state.time, 0);
    assert_eq!(sim.chars[idx].anim_no, 0);
    assert_eq!(sim.frame, 17);
}

#[test]
fn compiles_triggers_for_every_controller() {
    let table = compiled(match_cns());
    let state = table.get(200).unwrap();
    assert_eq!(state.controllers.len(), 4);
    for c in &state.controllers {
        assert!(!c.triggers.is_empty());
    }
}

fn combat_air() -> &'static str {
    "\
[Begin Action 0]
Clsn2Default: 1
 Clsn2[0] = -10, -40, 10, 0
0,0, 0,0, 2

[Begin Action 200]
Clsn2: 1
 Clsn2[0] = -10, -40, 10, 0
Clsn1: 1
 Clsn1[0] = 0, -40, 30, 0
200,0, 0,0, 5

[Begin Action 5000]
Clsn2Default: 1
 Clsn2[0] = -10, -40, 10, 0
5000,0, 0,0, 2
"
}

fn combat_cns() -> &'static str {
    "\
[Statedef 0]
type = S
movetype = I
physics = S
anim = 0

[State 0, attack]
type = ChangeState
value = 200
trigger1 = time = 1 && power > 0 && var(5) = 0

[Statedef 200]
type = A
movetype = A
physics = S
anim = 200

[State 200, hit]
type = HitDef
damage = 30, 10
trigger1 = time = 0

[State 200, once]
type = VarSet
v = 5
value = 1
trigger1 = time = 0

[State 200, back]
type = ChangeState
value = 0
trigger1 = time = 6

[Statedef 5000]
type = A
movetype = H
physics = N
anim = 5000

[State 5000, recover]
type = ChangeState
value = 0
trigger1 = time >= 10
"
}

#[test]
fn combat_loop_applies_hitdef_damage_and_hitstun() {
    let table = compiled(combat_cns());
    let (anims, warnings) = AnimationTable::from_text("combat.air", combat_air(), false);
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut sim = Sim::new(table);
    sim.anims = anims;

    let a = CharState {
        life: 100,
        power: 1, // only this char attacks
        ..CharState::default()
    };
    let ia = sim.add_char(a);
    let b = CharState {
        life: 100,
        pos: [20.0, 0.0],
        facing: -1.0,
        ..CharState::default()
    };
    let ib = sim.add_char(b);

    // tick 1: time 0 -> 1. tick 2: A enters state 200. tick 3: HitDef + hit.
    sim.tick().unwrap();
    sim.tick().unwrap();
    assert_eq!(sim.chars[ia].state.no, 200);
    assert_eq!(sim.chars[ia].anim_no, 200);
    sim.tick().unwrap();
    assert_eq!(sim.chars[ib].life, 70);
    assert_eq!(sim.chars[ib].state.no, 5000);
    assert_eq!(sim.chars[ib].anim_no, 5000);
    // Relative to the defender, who faces left: backwards in Go terms.
    assert_eq!(sim.chars[ib].vel, [-2.0, -4.0]);

    // The hitdef can only hit once; both chars are frozen by hitpause for 3 ticks.
    let paused_time = sim.chars[ia].state.time;
    sim.tick().unwrap();
    assert_eq!(sim.chars[ib].life, 70);
    assert_eq!(sim.chars[ia].state.time, paused_time);

    // A leaves state 200 at time 6, B recovers from state 5000 at time >= 10.
    let mut guard = 0;
    while sim.chars[ia].state.no != 0 && guard < 30 {
        sim.tick().unwrap();
        guard += 1;
    }
    assert_eq!(sim.chars[ia].state.no, 0);
    guard = 0;
    while sim.chars[ib].state.no != 0 && guard < 30 {
        sim.tick().unwrap();
        guard += 1;
    }
    assert_eq!(sim.chars[ib].state.no, 0);
}

#[test]
fn winner_is_detected_and_camera_follows_alive_char() {
    let table = compiled(combat_cns());
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;

    let a = CharState {
        life: 100,
        power: 1,
        ..CharState::default()
    };
    let ia = sim.add_char(a);
    let b = CharState {
        life: 20, // lethal hit
        pos: [20.0, 0.0],
        facing: -1.0,
        ..CharState::default()
    };
    let ib = sim.add_char(b);

    assert_eq!(sim.winner(), None);
    sim.tick().unwrap();
    sim.tick().unwrap();
    sim.tick().unwrap();
    assert!(sim.chars[ib].life <= 0);
    assert_eq!(sim.winner(), Some(ia));

    // Dead char is not counted for the camera: it follows the survivor.
    assert_eq!(sim.camera.x, sim.chars[ia].pos[0].clamp(-160.0, 160.0));
}

fn hitfall_cns() -> &'static str {
    "\
[Statedef 0]
type = S
movetype = I
physics = S
anim = 0

[State 0, attack]
type = ChangeState
value = 200
trigger1 = time = 1 && power > 0 && var(5) = 0

[Statedef 200]
type = A
movetype = A
physics = S
anim = 200

[State 200, hit]
type = HitDef
damage = 30, 10
fall = 1
trigger1 = time = 0

[State 200, once]
type = VarSet
v = 5
value = 1
trigger1 = time = 0

[State 200, back]
type = ChangeState
value = 0
trigger1 = time = 6

[Statedef 5000]
type = A
movetype = H
physics = N
anim = 5000

[Statedef 5100]
type = L
movetype = H
physics = N
anim = 5100
"
}

#[test]
fn hitdef_runtime_damage_components_are_applied_to_real_hits() {
    let cns = combat_cns().replace(
        "damage = 30, 10\ntrigger1 = time = 0",
        "damage = 30, var(3) + 5\ntrigger1 = time = 0\n[State 200, contact]\ntype = VarSet\nv = 10\nvalue = 1\ntrigger1 = movecontact\n[State 200, hit]\ntype = VarSet\nv = 11\nvalue = 1\ntrigger1 = movehit\n[State 200, guarded]\ntype = VarSet\nv = 12\nvalue = 1\ntrigger1 = moveguarded",
    );
    let table = compiled(&cns);
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);

    // A guarded collision must use the evaluated second damage component.
    let mut guarded = Sim::new(table.clone());
    guarded.anims = anims.clone();
    let mut attacker = CharState {
        life: 100,
        power: 1,
        ..CharState::default()
    };
    attacker.vars[3] = 17;
    let guarded_attacker = guarded.add_char(attacker);
    let defender = CharState {
        life: 100,
        pos: [20.0, 0.0],
        facing: -1.0,
        guarding: true,
        ..CharState::default()
    };
    let guarded_index = guarded.add_char(defender);
    for _ in 0..6 {
        guarded.tick().unwrap();
    }
    assert_eq!(guarded.chars[guarded_index].life, 78);
    assert!(guarded.chars[guarded_attacker].move_contact_time.abs() > 0);
    assert_eq!(guarded.chars[guarded_attacker].move_contact_type, 1);
    assert_eq!(guarded.chars[guarded_attacker].guard_count, 1);
    assert_eq!(guarded.chars[guarded_attacker].targets.len(), 1);
    assert_eq!(guarded.chars[guarded_attacker].vars[10], 1);
    assert_eq!(guarded.chars[guarded_attacker].vars[11], 0);
    assert_eq!(guarded.chars[guarded_attacker].vars[12], 1);

    // The same HitDef must still use the first component for an ordinary hit.
    let mut normal = Sim::new(table);
    normal.anims = anims;
    let mut attacker = CharState {
        life: 100,
        power: 1,
        ..CharState::default()
    };
    attacker.vars[3] = 17;
    let normal_attacker = normal.add_char(attacker);
    let defender = CharState {
        life: 100,
        pos: [20.0, 0.0],
        facing: -1.0,
        ..CharState::default()
    };
    let normal_index = normal.add_char(defender);
    // A normal hit has 3 ticks of attacker hitpause, one more than the guard
    // hitpause, so contact triggers become observable one tick later.
    for _ in 0..7 {
        normal.tick().unwrap();
    }
    assert_eq!(normal.chars[normal_index].life, 70);
    assert!(normal.chars[normal_attacker].move_contact_time.abs() > 0);
    assert_eq!(normal.chars[normal_attacker].move_contact_type, 0);
    assert_eq!(normal.chars[normal_attacker].hit_count, 1);
    assert_eq!(normal.chars[normal_attacker].uniq_hit_count, 1);
    assert_eq!(normal.chars[normal_attacker].targets.len(), 1);
    assert_eq!(normal.chars[normal_attacker].vars[10], 1);
    assert_eq!(normal.chars[normal_attacker].vars[11], 1);
    assert_eq!(normal.chars[normal_attacker].vars[12], 0);
}

#[test]
fn knockback_falls_and_enters_common_ground_impact_state() {
    let table = compiled(hitfall_cns());
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;
    let a = CharState {
        life: 100,
        power: 1,
        ..CharState::default()
    };
    let _ia = sim.add_char(a);
    let b = CharState {
        life: 100,
        pos: [20.0, 0.0],
        facing: -1.0,
        ..CharState::default()
    };
    let ib = sim.add_char(b);

    sim.tick().unwrap();
    sim.tick().unwrap();
    sim.tick().unwrap();
    assert_eq!(sim.chars[ib].state.no, 5000);
    // Relative to the defender, who faces left: backwards in Go terms.
    assert_eq!(sim.chars[ib].vel, [-2.0, -4.0]);
    assert!(sim.chars[ib].hitstun > 0);

    let mut guard = 0;
    while sim.chars[ib].state.no != 5100 && guard < 80 {
        sim.tick().unwrap();
        guard += 1;
    }
    assert_eq!(sim.chars[ib].state.no, 5100);
    assert_eq!(sim.chars[ib].pos[1], 0.0);
    assert_eq!(sim.chars[ib].vel, [-2.0, 0.0]);
    assert_eq!(sim.chars[ib].anim_no, 5100);
    assert_eq!(sim.chars[ib].state.state_type, ikemen_vm::StateType::L);
    assert_eq!(sim.chars[ib].state.physics, ikemen_vm::StateType::N);
    assert!(sim.chars[ib].pos[0] > 20.0, "knockback moved the defender");
}

#[test]
fn guarding_defender_blocks_front_hits() {
    let table = compiled(combat_cns());
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;
    let a = CharState {
        life: 100,
        power: 1,
        ..CharState::default()
    };
    let _ia = sim.add_char(a);
    let b = CharState {
        life: 100,
        pos: [20.0, 0.0],
        facing: -1.0,
        guarding: true,
        ..CharState::default()
    };
    let ib = sim.add_char(b);

    sim.tick().unwrap();
    sim.tick().unwrap();
    sim.tick().unwrap();
    // `damage = 30, 10`: a guarded hit only takes the guard damage (10).
    assert_eq!(sim.chars[ib].life, 90);
    assert_eq!(sim.chars[ib].state.no, 0);
    assert_eq!(sim.chars[ib].hitpause, 2);
    assert_eq!(sim.chars[ib].vel[0], -1.0);
}

#[test]
fn round_timer_ends_the_round_with_highest_life() {
    let table = compiled(combat_cns());
    let mut sim = Sim::new(table);
    let a = CharState {
        life: 100,
        ..CharState::default()
    };
    sim.add_char(a);
    let b = CharState {
        life: 80,
        ..CharState::default()
    };
    sim.add_char(b);
    sim.round_time = 3;

    assert!(!sim.round_over);
    sim.tick().unwrap();
    sim.tick().unwrap();
    assert!(!sim.round_over);
    sim.tick().unwrap();
    assert!(sim.round_over);
    assert_eq!(sim.round_winner, Some(0));
    assert_eq!(sim.round_wins[0], 1);

    sim.start_round();
    assert!(!sim.round_over);
    assert_eq!(sim.round_winner, None);
    assert_eq!(sim.round_time, 60 * 60);
    assert_eq!(sim.chars[0].state.time, 0);
}

#[test]
fn corner_push_moves_the_attacker_back_at_the_wall() {
    let table = compiled(combat_cns());
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;
    let a = CharState {
        life: 100,
        power: 1,
        pos: [140.0, 0.0],
        ..CharState::default()
    };
    let ia = sim.add_char(a);
    let b = CharState {
        life: 100,
        pos: [160.0, 0.0], // at the right stage bound
        facing: -1.0,
        ..CharState::default()
    };
    let ib = sim.add_char(b);

    sim.tick().unwrap();
    sim.tick().unwrap();
    sim.tick().unwrap();
    assert_eq!(sim.chars[ib].life, 70);
    // The wall blocked the 16-px knockback: the attacker took it instead.
    // Player push first separates the overlapping pair (140 -> 128), then the
    // 16 px knockback blocked by the wall moves the attacker to 112.
    assert_eq!(sim.chars[ia].pos[0], 112.0);
}

#[test]
fn rollback_restore_and_replay_matches_uninterrupted_run() {
    let table = compiled(combat_cns());
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;
    let a = CharState {
        life: 100,
        power: 1,
        ..CharState::default()
    };
    sim.add_char(a);
    let b = CharState {
        life: 100,
        pos: [20.0, 0.0],
        facing: -1.0,
        ..CharState::default()
    };
    sim.add_char(b);

    for _ in 0..5 {
        sim.tick().unwrap();
    }
    let checkpoint = sim.snapshot();
    for _ in 0..7 {
        sim.tick().unwrap();
    }
    let expected = sim.snapshot().checksum();

    // Rollback to frame 5 and replay the same 7 ticks: same final state.
    sim.restore(&checkpoint);
    assert_eq!(sim.snapshot().checksum(), checkpoint.checksum());
    for _ in 0..7 {
        sim.tick().unwrap();
    }
    assert_eq!(sim.snapshot().checksum(), expected);
}

#[test]
fn state_gauges_and_flags_controllers_execute() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, a]
type = StateTypeSet
statetype = A
movetype = H
physics = A
trigger1 = 1
[State 1, b]
type = SprPriority
value = 2
trigger1 = 1
[State 1, c]
type = RedLifeAdd
value = 50
trigger1 = 1
[State 1, d]
type = GuardPointsAdd
value = 10
trigger1 = 1
[State 1, e]
type = DizzyPointsSet
value = 33
trigger1 = 1
[State 1, f]
type = HitAdd
value = 2
trigger1 = 1
[State 1, g]
type = ScoreAdd
value = 100
trigger1 = 1
[State 1, h]
type = AngleAdd
value = 45
trigger1 = 1
[State 1, i]
type = AttackMulSet
value = 1.5
trigger1 = 1
[State 1, j]
type = DefenceMulSet
value = 0.5
trigger1 = 1
[State 1, k]
type = Offset
x = 4
y = -2
trigger1 = 1
[State 1, l]
type = PlayerPush
value = 0
trigger1 = 1
[State 1, m]
type = PosFreeze
value = 1
trigger1 = 1
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    let c = &sim.chars[idx];
    assert_eq!(c.state.state_type, ikemen_vm::StateType::A);
    assert_eq!(c.state.move_type, ikemen_vm::MoveType::H);
    assert_eq!(c.state.physics, ikemen_vm::StateType::A);
    assert_eq!(c.spr_priority, 2);
    assert_eq!(c.red_life, 50);
    assert_eq!(c.guard_points, 10);
    assert_eq!(c.dizzy_points, 33);
    assert_eq!(c.hit_count, 2);
    assert_eq!(c.score, 100);
    assert_eq!(c.angle, 45.0);
    assert_eq!(c.attack_mult, 1.5);
    assert_eq!(c.defence_mult, 0.5);
    assert_eq!(c.offset, [4.0, -2.0]);
    assert!(!c.push_enabled);
    assert!(c.pos_freeze);
}

#[test]
fn target_controllers_affect_the_target_list() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, add]
type = TargetAdd
playerid = 2
trigger1 = 1
[State 1, life]
type = TargetLifeAdd
id = 2
value = -30
trigger1 = 1
[State 1, vel]
type = TargetVelAdd
x = 5
y = -2
trigger1 = 1
[State 1, pow]
type = TargetPowerAdd
value = 100
trigger1 = 1
[State 1, st]
type = TargetState
value = 5000
trigger1 = 1
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut a = CharState::default();
    a.state.no = 1;
    let ia = sim.add_char(a);
    let b = CharState {
        life: 100,
        ..CharState::default()
    };
    let ib = sim.add_char(b);

    sim.tick().unwrap();
    assert_eq!(sim.chars[ia].targets, vec![ib]);
    assert_eq!(sim.chars[ib].life, 70);
    // Standing friction (0.85) is applied after the target velocity add.
    assert!((sim.chars[ib].vel[0] - 4.25).abs() < 1e-4);
    assert_eq!(sim.chars[ib].vel[1], -2.0);
    assert_eq!(sim.chars[ib].power, 100);
    assert_eq!(sim.chars[ib].state.no, 5000);
}

#[test]
fn hitdef_hittime_and_pausetime_params_are_used() {
    let cns = "\
[Statedef 0]
type = S
physics = S
anim = 0

[State 0, attack]
type = ChangeState
value = 200
trigger1 = time = 1 && power > 0

[Statedef 200]
type = A
movetype = A
physics = S
anim = 200

[State 200, hit]
type = HitDef
damage = 30
hittime = 5
pausetime = 4, 6
trigger1 = time = 0

[State 200, back]
type = ChangeState
value = 0
trigger1 = time = 20

[Statedef 5000]
type = A
movetype = H
physics = N
anim = 5000
";
    let table = compiled(cns);
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;
    let a = CharState {
        life: 100,
        power: 1,
        ..CharState::default()
    };
    let ia = sim.add_char(a);
    let b = CharState {
        life: 100,
        pos: [20.0, 0.0],
        facing: -1.0,
        ..CharState::default()
    };
    let ib = sim.add_char(b);

    sim.tick().unwrap();
    sim.tick().unwrap();
    assert_eq!(sim.chars[ia].state.no, 200);
    sim.tick().unwrap();
    assert_eq!(sim.chars[ib].life, 70);
    assert_eq!(sim.chars[ia].hitpause, 4);
    assert_eq!(sim.chars[ib].hitpause, 6);
    assert_eq!(sim.chars[ib].hitstun, 5);
}

#[test]
fn vel_and_pos_triggers_are_evaluated() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, v]
type = VarSet
v = 0
value = 1
trigger1 = vel x > 0
[State 1, p]
type = VarSet
v = 1
value = 1
trigger1 = pos y < 0
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    ch.vel = [2.0, 0.0];
    ch.pos = [0.0, -5.0];
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].vars[0], 1);
    assert_eq!(sim.chars[idx].vars[1], 1);
}

#[test]
fn snapshot_carries_the_rng_seed() {
    let mut sim = Sim::new(StateTable::default());
    sim.rng = ikemen_core::Rng::new(1234);
    let _ = sim.rng.random();
    let seed = sim.rng.seed();
    let snap = sim.snapshot();
    let _ = sim.rng.random();
    assert_ne!(sim.rng.seed(), seed);
    sim.restore(&snap);
    assert_eq!(sim.rng.seed(), seed);
}

#[test]
fn standing_friction_slows_horizontal_velocity() {
    let cns = "\
[Statedef 1]
type = S
physics = S
[State 1, set]
type = VelSet
x = 4
trigger1 = time = 0
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    let idx = sim.add_char(ch);

    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].pos[0], 4.0);
    assert!((sim.chars[idx].vel[0] - 3.4).abs() < 1e-4);

    // Friction repeats each tick until the speed falls under 1 and is zeroed.
    for _ in 0..9 {
        sim.tick().unwrap();
    }
    assert_eq!(sim.chars[idx].vel[0], 0.0);
}

#[test]
fn var_random_sets_var_within_range() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, r]
type = VarRandom
v = 4
range = 10
trigger1 = time = 0
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    let v = sim.chars[idx].vars[4];
    assert!((0..10).contains(&v), "var random out of range: {v}");
}

#[test]
fn p2_triggers_read_the_opponent() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, low]
type = VarSet
v = 0
value = 1
trigger1 = p2, life < 100
[State 1, st]
type = VarSet
v = 1
value = 1
trigger1 = p2, stateno = 300
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut a = CharState::default();
    a.state.no = 1;
    let ia = sim.add_char(a);
    let mut b = CharState::default();
    b.life = 50;
    b.state.no = 300;
    let _ib = sim.add_char(b);
    sim.tick().unwrap();
    assert_eq!(sim.chars[ia].vars[0], 1);
    assert_eq!(sim.chars[ia].vars[1], 1);
}

#[test]
fn parent_root_and_stateowner_redirect_triggers_read_the_owner() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, parent]
type = VarSet
v = 0
value = 1
trigger1 = parent, life > 0
[State 1, root]
type = VarSet
v = 1
value = 1
trigger1 = root, life > 0
[State 1, owner]
type = VarSet
v = 2
value = 1
trigger1 = stateowner, life > 0
[State 1, parent value]
type = VarSet
v = 3
value = parent, life
trigger1 = 1
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let parent = CharState {
        life: 250,
        ..CharState::default()
    };
    let parent_index = sim.add_char(parent);
    let mut helper = CharState {
        life: 100,
        ..CharState::default()
    };
    helper.state.no = 1;
    helper.parent_index = Some(parent_index);
    helper.root_index = Some(parent_index);
    helper.state_owner_index = Some(parent_index);
    let helper_index = sim.add_char(helper);

    sim.tick().unwrap();

    assert_eq!(sim.chars[helper_index].vars[0], 1);
    assert_eq!(sim.chars[helper_index].vars[1], 1);
    assert_eq!(sim.chars[helper_index].vars[2], 1);
    assert_eq!(sim.chars[helper_index].vars[3], 250);
}

#[test]
fn helper_target_and_player_redirects_resolve_character_views() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, helper]
type = VarSet
v = 0
value = 1
trigger1 = helper(7), stateno = 5
[State 1, target]
type = VarSet
v = 1
value = 1
trigger1 = target(77, 0), life > 0
[State 1, player]
type = VarSet
v = 2
value = 1
trigger1 = player(2), life > 0
[State 1, playerindex]
type = VarSet
v = 3
value = 1
trigger1 = playerindex(1), life > 0
[State 1, playerid]
type = VarSet
v = 4
value = 1
trigger1 = playerid(42), life > 0
[State 1, helperindex self]
type = VarSet
v = 5
value = 1
trigger1 = helperindex(0), stateno = 1
[State 1, helperindex child]
type = VarSet
v = 6
value = 1
trigger1 = helperindex(1), stateno = 5
[State 1, target life add]
type = TargetLifeAdd
value = playerid(42), life
trigger1 = target(77, 0), life > 0
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut attacker = CharState {
        life: 100,
        player_id: Some(10),
        ..CharState::default()
    };
    attacker.state.no = 1;
    let attacker_index = sim.add_char(attacker);
    let target = CharState {
        life: 250,
        player_id: Some(42),
        ..CharState::default()
    };
    let target_index = sim.add_char(target);
    sim.chars[attacker_index].targets.push(target_index);
    sim.chars[attacker_index]
        .target_hit_ids
        .insert(target_index, 77);
    sim.entities.push(Entity {
        kind: EntityKind::Helper,
        owner: attacker_index,
        id: 7,
        anim_no: 0,
        hit_anim: 0,
        pos: [0.0, 0.0],
        vel: [0.0, 0.0],
        anim_time: 0,
        life: 10,
        damage: 0,
        state_no: 5,
        state_time: 0,
    });

    sim.tick().unwrap();

    for (index, value) in sim.chars[attacker_index].vars.iter().take(7).enumerate() {
        assert_eq!(*value, 1, "redirect {index}");
    }
    assert_eq!(sim.chars[target_index].life, 500);
}

#[test]
fn partner_enemy_and_enemynear_redirects_use_team_side_and_distance() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, partner]
type = VarSet
v = 0
value = 1
trigger1 = partner(0), stateno = 302
[State 1, enemy]
type = VarSet
v = 1
value = 1
trigger1 = enemy(0), stateno = 301
[State 1, enemynear]
type = VarSet
v = 2
value = 1
trigger1 = enemynear(0), stateno = 303
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut current = CharState {
        life: 100,
        ..CharState::default()
    };
    current.state.no = 1;
    current.pos = [0.0, 0.0];
    let current_index = sim.add_char(current);
    let mut enemy_far = CharState {
        life: 100,
        ..CharState::default()
    };
    enemy_far.state.no = 301;
    enemy_far.pos = [100.0, 0.0];
    let _enemy_far_index = sim.add_char(enemy_far);
    let mut partner = CharState {
        life: 100,
        ..CharState::default()
    };
    partner.state.no = 302;
    partner.pos = [40.0, 0.0];
    let _partner_index = sim.add_char(partner);
    let mut enemy_near = CharState {
        life: 100,
        ..CharState::default()
    };
    enemy_near.state.no = 303;
    enemy_near.pos = [20.0, 0.0];
    let _enemy_near_index = sim.add_char(enemy_near);

    sim.tick().unwrap();

    assert_eq!(sim.chars[current_index].vars[0], 1);
    assert_eq!(sim.chars[current_index].vars[1], 1);
    assert_eq!(sim.chars[current_index].vars[2], 1);
}

#[test]
fn root_and_stateowner_redirect_to_standalone_player() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, root]
type = VarSet
v = 0
value = 1
trigger1 = root, life > 0
[State 1, stateowner]
type = VarSet
v = 1
value = 1
trigger1 = stateowner, life > 0
[State 1, missing parent]
type = VarSet
v = 2
value = 1
trigger1 = parent, life > 0
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut player = CharState {
        life: 250,
        ..CharState::default()
    };
    player.state.no = 1;
    let index = sim.add_char(player);

    sim.tick().unwrap();

    // A root player has no Root target; StateOwner still resolves to itself.
    assert_eq!(sim.chars[index].vars[0], 0);
    assert_eq!(sim.chars[index].vars[1], 1);
    assert_eq!(sim.chars[index].vars[2], 0);
}

#[test]
fn command_and_animelem_triggers() {
    let cns = "\
[Statedef 1]
physics = N
anim = 0
[State 1, cmd]
type = VarSet
v = 0
value = 1
trigger1 = command = \"kick\"
[State 1, elem]
type = VarSet
v = 1
value = 1
trigger1 = animelem = 1
";
    let table = compiled(cns);
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;
    let mut ch = CharState::default();
    ch.state.no = 1;
    ch.commands = vec!["kick".to_string()];
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].vars[0], 1);
    assert_eq!(sim.chars[idx].vars[1], 1);
    assert_eq!(sim.chars[idx].anim_elem, 1);
}

#[test]
fn hitflag_gates_the_hit_and_crouching_uses_state_5001() {
    let cns = "\
[Statedef 0]
type = S
physics = S
anim = 0

[State 0, attack]
type = ChangeState
value = 200
trigger1 = time = 1 && power > 0

[Statedef 200]
type = A
movetype = A
physics = S
anim = 200

[State 200, hit]
type = HitDef
damage = 30
hitflag = L
trigger1 = time = 0

[Statedef 5001]
type = C
anim = 5000
";
    let table = compiled(cns);
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;
    let a = CharState {
        life: 100,
        power: 1,
        ..CharState::default()
    };
    let _ia = sim.add_char(a);
    let b = CharState {
        life: 100,
        pos: [20.0, 0.0],
        facing: -1.0,
        ..CharState::default()
    };
    let ib = sim.add_char(b);

    sim.tick().unwrap();
    sim.tick().unwrap();
    sim.tick().unwrap();
    // B is standing: `hitflag = L` rejects the hit.
    assert_eq!(sim.chars[ib].life, 100);

    // B crouches: the hit lands and the crouching hit state 5001 is used.
    sim.chars[ib].state.state_type = ikemen_vm::StateType::C;
    sim.tick().unwrap();
    assert_eq!(sim.chars[ib].life, 70);
    assert_eq!(sim.chars[ib].state.no, 5001);
}

#[test]
fn hitdefattr_trigger_matches_the_last_hit_attr() {
    let cns = "\
[Statedef 0]
type = S
physics = S
anim = 0

[State 0, attack]
type = ChangeState
value = 200
trigger1 = time = 1 && power > 0

[Statedef 200]
type = A
movetype = A
physics = S
anim = 200

[State 200, hit]
type = HitDef
damage = 30
attr = S, NA
trigger1 = time = 0

[Statedef 5000]
type = A
anim = 5000

[State 5000, attr]
type = VarSet
v = 3
value = 1
trigger1 = hitdefattr = S, NA
";
    let table = compiled(cns);
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;
    let a = CharState {
        life: 100,
        power: 1,
        ..CharState::default()
    };
    let _ia = sim.add_char(a);
    let b = CharState {
        life: 100,
        pos: [20.0, 0.0],
        facing: -1.0,
        ..CharState::default()
    };
    let ib = sim.add_char(b);

    sim.tick().unwrap();
    sim.tick().unwrap();
    sim.tick().unwrap();
    assert_eq!(sim.chars[ib].life, 70);
    assert_eq!(sim.chars[ib].last_hit_attr, "S, NA");
    assert_eq!(sim.chars[ib].state.no, 5000);

    // After the hitpause (3 ticks) the hit-state controller sees `hitdefattr = S, NA`.
    for _ in 0..3 {
        sim.tick().unwrap();
    }
    sim.tick().unwrap();
    assert_eq!(sim.chars[ib].vars[3], 1);
}

#[test]
fn round_time_width_height_trans_and_remappal_controllers() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, t]
type = RoundTimeSet
value = 100
trigger1 = 1
[State 1, a]
type = RoundTimeAdd
value = -10
trigger1 = 1
[State 1, w]
type = Width
player = 20, 18
trigger1 = 1
[State 1, h]
type = Height
value = 70, 2
trigger1 = 1
[State 1, tr]
type = Trans
value = 2
trigger1 = 1
[State 1, rp]
type = RemapPal
source = 1, 1
dest = 1, 3
trigger1 = 1
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    // 100 set, -10 added, then the round timer decrements once this tick.
    assert_eq!(sim.round_time, 89);
    assert_eq!(sim.chars[idx].size_width, [20.0, 18.0]);
    assert_eq!(sim.chars[idx].size_height, [70.0, 2.0]);
    assert_eq!(sim.chars[idx].trans, 2);
    assert_eq!(sim.chars[idx].pal_remap, Some((1, 3)));
}

#[test]
fn auxiliary_controllers_keep_their_state() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, a]
type = DizzySet
value = 50
trigger1 = 1
[State 1, b]
type = AfterImage
value = 20
trigger1 = 1
[State 1, c]
type = PlaySnd
value = 3, 7
trigger1 = 1
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].dizzy_points, 50);
    assert_eq!(
        sim.chars[idx].ext.values.get("afterimage").copied(),
        Some(20)
    );
    assert_eq!(sim.chars[idx].ext.sound, Some((3, 7)));
}

#[test]
fn explod_spawns_an_entity_moves_and_expires() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, spawn]
type = Explod
anim = 7
pos = 10, -20
vel = 1, 0
removetime = 3
trigger1 = time = 0
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    assert_eq!(sim.entities.len(), 1);
    let e = &sim.entities[0];
    assert_eq!(e.kind, ikemen_state::EntityKind::Explod);
    assert_eq!(e.owner, idx);
    assert_eq!(e.anim_no, 7);
    // Spawned this tick, then advanced once: pos 10+1, life 3-1.
    assert_eq!(e.pos, [11.0, -20.0]);
    assert_eq!(e.life, 2);

    sim.tick().unwrap();
    assert_eq!(sim.entities[0].pos, [12.0, -20.0]);
    assert_eq!(sim.entities[0].life, 1);

    sim.tick().unwrap();
    assert!(sim.entities.is_empty());
}

#[test]
fn projectile_hits_an_opponent_and_is_consumed() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, proj]
type = Projectile
projanim = 200
pos = 0, -20
vel = 0, 0
damage = 25
projremovetime = 50
trigger1 = time = 0
";
    let table = compiled(cns);
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;
    let mut a = CharState::default();
    a.state.no = 1;
    let _ia = sim.add_char(a);
    let b = CharState {
        life: 100,
        pos: [20.0, 0.0],
        facing: -1.0,
        ..CharState::default()
    };
    let ib = sim.add_char(b);
    sim.tick().unwrap();
    assert_eq!(sim.chars[ib].life, 75);
    assert_eq!(sim.chars[ib].state.no, 5000);
    assert!(sim.entities.is_empty()); // consumed on hit
}

#[test]
fn helper_runs_its_state_machine() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, h]
type = Helper
state = 10
pos = 0, 0
trigger1 = time = 0

[Statedef 10]
anim = 5
[State 10, go]
type = ChangeState
value = 11
trigger1 = time = 2

[Statedef 11]
anim = 6
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    sim.add_char(ch);
    sim.tick().unwrap();
    assert_eq!(sim.entities.len(), 1);
    assert_eq!(sim.entities[0].kind, ikemen_state::EntityKind::Helper);
    assert_eq!(sim.entities[0].state_no, 10);
    assert_eq!(sim.entities[0].anim_no, 5);

    sim.tick().unwrap();
    sim.tick().unwrap();
    assert_eq!(sim.entities[0].state_no, 11);

    sim.tick().unwrap();
    assert_eq!(sim.entities[0].anim_no, 6);
}

#[test]
fn numexplod_trigger_sees_spawned_entities() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, e]
type = Explod
anim = 7
trigger1 = time = 0
[State 1, t]
type = VarSet
v = 0
value = 1
trigger1 = numexplod > 0
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].vars[0], 0);
    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].vars[0], 1);
}

#[test]
fn projectile_hit_anim_is_played_on_hit() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, proj]
type = Projectile
projanim = 200
projhitanim = 200
pos = 0, -20
vel = 0, 0
damage = 25
projremovetime = 50
trigger1 = time = 0
";
    let table = compiled(cns);
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;
    let mut a = CharState::default();
    a.state.no = 1;
    sim.add_char(a);
    let b = CharState {
        life: 100,
        pos: [20.0, 0.0],
        facing: -1.0,
        ..CharState::default()
    };
    let ib = sim.add_char(b);
    sim.tick().unwrap();
    assert_eq!(sim.chars[ib].life, 75);
    // The projectile survives as the hit animation (damage cleared).
    assert_eq!(sim.entities.len(), 1);
    assert_eq!(sim.entities[0].anim_no, 200);
    assert_eq!(sim.entities[0].damage, 0);
}

#[test]
fn common_state_minus_one_runs_and_changes_state() {
    let cns = "\
[Statedef 0]
type = S
physics = S
anim = 0
[State 0, wait]
type = VarSet
v = 0
value = 1
trigger1 = time = 0

[Statedef -1]
[State -1, punch]
type = ChangeState
value = 200
trigger1 = command = \"punch\"

[Statedef 200]
type = S
movetype = A
physics = S
anim = 0
";
    let table = compiled(cns);
    let (anims, _) = AnimationTable::from_text("combat.air", combat_air(), false);
    let mut sim = Sim::new(table);
    sim.anims = anims;
    let mut ch = CharState::default();
    ch.commands = vec!["punch".to_string()];
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    // State -1 handled the command and switched to state 200.
    assert_eq!(sim.chars[idx].state.no, 200);
    // The state-0 controller did not run on that tick.
    assert_eq!(sim.chars[idx].vars[0], 0);
}

#[test]
fn const_reference_resolves_character_constants() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, walk]
type = VelSet
x = const(velocity.walk.fwd.x)
trigger1 = time = 0
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.constants.insert("velocity.walk.fwd.x".to_string(), 2.4);
    ch.state.no = 1;
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    assert!((sim.chars[idx].vel[0] - 2.4).abs() < 1e-6);
}

#[test]
fn const_resolution_functions_scale_with_localcoord() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, jump]
type = VelSet
y = const720p(-8)
trigger1 = time = 0
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    // 320 / 1280 * -8 = -2
    assert!((sim.chars[idx].vel[1] + 2.0).abs() < 1e-6);
}

#[test]
fn varrandom_compiles_two_bounds_and_dynamic_expressions() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, r1]
type = VarRandom
v = 0
range = 10, 20
trigger1 = time = 0
[State 1, r2]
type = VarRandom
v = 1
range = var(0) + 1, var(0) + 2
trigger1 = time = 0
[State 1, r3]
type = VarRandom
v = 2
range = 5
trigger1 = time = 0
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    let a = sim.chars[idx].vars[0];
    assert!((10..=20).contains(&a));
    let b = sim.chars[idx].vars[1];
    assert!((a + 1..=a + 2).contains(&b));
    assert!((0..=5).contains(&sim.chars[idx].vars[2]));
}

#[test]
fn csv_params_respect_bracket_ranges() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, r]
type = VarSet
v = 0
value = ifelse(anim = [1, 2], 7, 9)
trigger1 = time = 0
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    ch.anim_no = 1;
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].vars[0], 7);
    assert!(sim.warnings.is_empty(), "{:?}", sim.warnings);
}

#[test]
fn extra_controllers_apply_expected_math() {
    let cns = "\
[Statedef 1]
physics = N
[State 1, a]
type = VelSet
x = 2
y = 0
trigger1 = 1
[State 1, b]
type = VelAdd
x = 1
y = 0.5
trigger1 = 1
[State 1, c]
type = VelMul
x = 0.5
y = 2
trigger1 = 1
[State 1, d]
type = PosSet
x = 10
y = 20
trigger1 = 1
[State 1, e]
type = VarAdd
v = 1
value = 5
trigger1 = 1
[State 1, f]
type = FVarAdd
v = 0
value = 1.5
trigger1 = 1
";
    let table = compiled(cns);
    let mut sim = Sim::new(table);
    let mut ch = CharState::default();
    ch.state.no = 1;
    let idx = sim.add_char(ch);
    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].vel, [1.5, 1.0]);
    // Velocity is applied after PosSet, even with physics N.
    assert_eq!(sim.chars[idx].pos, [11.5, 21.0]);
    assert_eq!(sim.chars[idx].vars[1], 5);
    assert_eq!(sim.chars[idx].fvars[0], 1.5);
}

#[test]
fn compiled_executor_reports_unsupported_controllers() {
    let cns = "[Statedef 1]\n[State 1, x]\ntype = FakeController\ntrigger1 = 1\n";
    let table = compiled(cns);
    let ctrl: &CompiledController = &table.get(1).unwrap().controllers[0];
    let mut ch = CharState::default();
    assert_eq!(
        ikemen_sim::machine::execute(ctrl, &mut ch).unwrap(),
        ExecResult::Unsupported
    );
}

#[test]
fn players_push_apart_face_each_other_and_stay_inside_walls() {
    let mut sim = Sim::default();
    for x in [150.0, 160.0] {
        let mut ch = CharState::default();
        ch.life = 100;
        ch.pos = [x, 0.0];
        sim.add_char(ch);
    }
    sim.tick().unwrap();
    let (a, b) = (&sim.chars[0], &sim.chars[1]);
    assert_eq!(b.pos[0], 160.0);
    assert_eq!(a.pos[0], 128.0);
    assert_eq!((a.facing, b.facing), (1.0, -1.0));
}

#[test]
fn changeanim_turn_gravity_and_lifeset_run() {
    let cns = "[Statedef 0]\ntype = S\nphysics = N\n\n\
        [State 0, a]\ntype = ChangeAnim\nvalue = 7\ntrigger1 = time = 0\n\n\
        [State 0, b]\ntype = Gravity\ntrigger1 = time = 0\n\n\
        [State 0, c]\ntype = LifeSet\nvalue = 42\ntrigger1 = time = 0\n\n\
        [State 0, d]\ntype = Turn\ntrigger1 = time = 0\n";
    let mut sim = Sim::new(StateTable::from_cns(&CnsFile::parse(cns).unwrap()).unwrap());
    let mut ch = CharState::default();
    ch.life = 100;
    ch.ctrl = false;
    sim.add_char(ch);
    sim.tick().unwrap();
    let ch = &sim.chars[0];
    assert_eq!((ch.anim_no, ch.anim_time, ch.life), (7, 0, 42));
    assert_eq!(ch.facing, -1.0);
    assert!(ch.vel[1] > 0.0);
}

#[test]
fn varrangeset_and_selfstate_run() {
    let cns = "[Statedef 0]\ntype = S\nphysics = N\n\n\
        [State 0, a]\ntype = VarRangeSet\nvalue = 9\nfirst = 2\nlast = 4\ntrigger1 = time = 0\n\n\
        [State 0, b]\ntype = SelfState\nvalue = 10\ntrigger1 = time = 0\n\n\
        [Statedef 10]\ntype = S\nphysics = N\n";
    let mut sim = Sim::new(StateTable::from_cns(&CnsFile::parse(cns).unwrap()).unwrap());
    sim.add_char(CharState {
        life: 100,
        ..CharState::default()
    });
    sim.tick().unwrap();
    let ch = &sim.chars[0];
    assert_eq!(&ch.vars[1..6], &[0, 9, 9, 9, 0]);
    assert_eq!(ch.state.no, 10);
}

// Regressions found by review: one test per behaviour.
fn review_sim(body: &str) -> Sim {
    let cns = format!("[Statedef 0]\ntype = S\nphysics = N\n\n{body}");
    Sim::new(StateTable::from_cns(&CnsFile::parse(&cns).unwrap()).unwrap())
}

fn review_char(facing: f32, life: i32) -> CharState {
    CharState {
        facing,
        life,
        ..CharState::default()
    }
}

#[test]
fn unported_triggers_are_false_and_reported() {
    let mut sim = review_sim(
        "[State 0, a]\ntype = LifeAdd\nvalue = 1\ntrigger1 = numtext > 0\ntrigger2 = statetype = S\ntrigger2 = time = [0, 1]\n",
    );
    sim.add_char(review_char(1.0, 100));
    for _ in 0..3 {
        sim.tick().unwrap();
    }
    assert_eq!(sim.chars[0].life, 102);
    assert_eq!(sim.warnings.len(), 1);
}

#[test]
fn animtime_is_zero_when_the_action_ends() {
    let mut sim = review_sim("[State 0, a]\ntype = LifeAdd\nvalue = 1\ntrigger1 = animtime = 0\n");
    sim.anims =
        ikemen_air::AnimationTable::from_text("t", "[Begin Action 0]\n0,0, 0,0, 4\n", false).0;
    sim.add_char(review_char(1.0, 100));
    for _ in 0..4 {
        sim.tick().unwrap();
    }
    assert_eq!(sim.chars[0].life, 100);
    sim.tick().unwrap();
    assert_eq!(sim.chars[0].life, 101);
}

#[test]
fn velset_is_partial_and_relative_to_facing() {
    let mut sim = review_sim("[State 0, a]\ntype = VelSet\nx = 2\ntrigger1 = 1\n");
    let mut ch = review_char(-1.0, 100);
    ch.vel = [0.0, 5.0];
    sim.add_char(ch);
    sim.tick().unwrap();
    assert_eq!(sim.chars[0].vel, [2.0, 5.0]);
    assert_eq!(sim.chars[0].pos, [-2.0, 5.0]);
}

#[test]
fn persistent_zero_runs_once_per_state() {
    let mut sim = review_sim(
        "[State 0, a]\ntype = LifeAdd\nvalue = 1\ntrigger1 = 1\npersistent = 0\n\n[State 0, b]\ntype = PowerAdd\nvalue = 1\ntrigger1 = 1\npersistent = 2\n",
    );
    sim.add_char(review_char(1.0, 100));
    for _ in 0..5 {
        sim.tick().unwrap();
    }
    assert_eq!((sim.chars[0].life, sim.chars[0].power), (101, 3));
}

#[test]
fn double_ko_ends_the_round_and_rollback_restores_it() {
    let mut sim = review_sim("");
    sim.add_char(review_char(1.0, 100));
    sim.add_char(review_char(-1.0, 100));
    let before = sim.snapshot();
    sim.chars[0].life = 0;
    sim.chars[1].life = 0;
    sim.tick().unwrap();
    assert!(sim.round_over);
    assert_eq!(sim.round_winner, None);
    sim.restore(&before);
    assert!(!sim.round_over);
    assert_eq!(sim.round_time, 60 * 60);
}

#[test]
fn posfreeze_lasts_one_tick_and_unsupported_triggers_do_not_reject_the_file() {
    let mut sim = review_sim(
        "[State 0, a]\ntype = PosFreeze\ntrigger1 = time = 0\n\n\
         [State 0, b]\ntype = VelSet\nx = 1\ntrigger1 = 1\n\n\
         [State 0, c]\ntype = LifeAdd\nvalue = 1\ntrigger1 = AnimElem = 2, = 1\n",
    );
    sim.add_char(review_char(1.0, 100));
    for _ in 0..3 {
        sim.tick().unwrap();
    }
    assert_eq!(sim.chars[0].pos[0], 2.0);
    assert_eq!(sim.chars[0].life, 100);
    assert_eq!(sim.warnings.len(), 1);
}

#[test]
fn hitvelset_restores_hit_velocity_and_target_id_minus_one_means_all() {
    let mut sim = review_sim(
        "[State 0, a]\ntype = TargetAdd\nplayerid = 2\ntrigger1 = 1\n\n\
         [State 0, b]\ntype = TargetLifeAdd\nid = -1\nvalue = -5\ntrigger1 = 1\n\n\
         [State 0, c]\ntype = HitVelSet\nx = 1\ny = 1\ntrigger1 = 1\n",
    );
    let mut ch = review_char(1.0, 100);
    ch.hit_vel = [-2.0, -4.0];
    sim.add_char(ch);
    sim.add_char(review_char(-1.0, 100));
    sim.tick().unwrap();
    assert_eq!(sim.chars[0].vel, [-2.0, -4.0]);
    assert!(sim.chars[1].life < 100);
}

#[test]
fn hitdef_guard_damage_accepts_runtime_expressions() {
    let table = compiled(
        "[Statedef 200]\ntype = S\n[State 200, hit]\ntype = HitDef\ndamage = 30, var(3) + 5\ntrigger1 = 1\n",
    );
    let state = table.get(200).expect("attack state");
    let hitdef = state
        .controllers
        .iter()
        .find(|controller| controller.name == "hitdef")
        .expect("HitDef controller");
    let damage = hitdef.params_csv.get("damage").expect("CSV damage params");
    assert_eq!(damage.len(), 2);

    let mut attacker = CharState::default();
    attacker.vars[3] = 17;
    assert_eq!(vm::run(&damage[1], &attacker).unwrap().as_i32(), 22);
}

#[test]
fn hitdef_compiles_runtime_pause_and_velocity_components() {
    let table = compiled(
        "[Statedef 200]\ntype = S\n[State 200, attack]\ntype = HitDef\ndamage = 30, var(3) + 5\npausetime = var(4), ifelse(var(5) > 0, 8, 2)\nair.velocity = var(6) * 1.5, -4\nground.velocity = 2, -var(7)\ntrigger1 = 1\n",
    );
    let state = table.get(200).expect("attack state");
    let hitdef = state
        .controllers
        .iter()
        .find(|controller| controller.name == "hitdef")
        .expect("HitDef controller");
    let mut attacker = CharState::default();
    attacker.vars[3] = 17;
    attacker.vars[4] = 6;
    attacker.vars[5] = 1;
    attacker.vars[6] = 2;
    attacker.vars[7] = 3;

    let eval_csv = |name: &str| {
        hitdef
            .params_csv
            .get(name)
            .expect("compiled CSV parameter")
            .iter()
            .map(|ops| vm::run(ops, &attacker).unwrap().as_f32())
            .collect::<Vec<_>>()
    };
    assert_eq!(eval_csv("damage"), vec![30.0, 22.0]);
    assert_eq!(eval_csv("pausetime"), vec![6.0, 8.0]);
    assert_eq!(eval_csv("air.velocity"), vec![3.0, -4.0]);
    assert_eq!(eval_csv("ground.velocity"), vec![2.0, -3.0]);
}

#[test]
fn airborne_hit_reaction_enters_common_ground_impact_state() {
    let table = compiled(
        "[Statedef 0]\ntype = S\nphysics = S\nanim = 0\n[Statedef 5100]\ntype = L\nmovetype = H\nphysics = N\nanim = 5100\n",
    );
    let mut sim = Sim::new(table);
    let mut defender = CharState {
        life: 500,
        ..CharState::default()
    };
    defender.pos[1] = -1.0;
    defender.vel[1] = 2.0;
    defender.hitstun = 3;
    defender.fall = true;
    defender.state.no = 5020;
    defender.state.change_state_type(ikemen_vm::StateType::A);
    let index = sim.add_char(defender);

    sim.tick().unwrap();

    assert_eq!(sim.chars[index].pos[1], 0.0);
    assert_eq!(sim.chars[index].hitstun, 0);
    assert_eq!(sim.chars[index].state.no, 5100);
    assert_eq!(sim.chars[index].anim_no, 5100);
    assert_eq!(sim.chars[index].state.move_type, ikemen_vm::MoveType::H);
}

#[test]
fn gethit_landing_still_transitions_after_hittime_expires_in_air() {
    let table = compiled(
        "[Statedef 0]\ntype = S\nphysics = S\nanim = 0\n[Statedef 5040]\ntype = A\nmovetype = H\nphysics = N\nanim = 5040\n[Statedef 5100]\ntype = L\nmovetype = H\nphysics = N\nanim = 5100\n",
    );
    let mut sim = Sim::new(table);
    let mut defender = CharState {
        life: 500,
        ..CharState::default()
    };
    defender.pos[1] = -10.0;
    defender.vel[1] = 2.0;
    defender.hitstun = 1;
    defender.state.no = 5020;
    defender.state.change_state_type(ikemen_vm::StateType::A);
    defender.state.change_move_type(ikemen_vm::MoveType::H);
    defender.state.physics = ikemen_vm::StateType::N;
    let index = sim.add_char(defender);

    sim.tick().unwrap();
    assert_eq!(sim.chars[index].hitstun, 0);
    assert_eq!(sim.chars[index].state.no, 5020);

    for _ in 0..40 {
        if sim.chars[index].state.no == 5040 {
            break;
        }
        sim.tick().unwrap();
    }
    assert_eq!(sim.chars[index].state.no, 5040);
    assert_eq!(sim.chars[index].anim_no, 5040);
}
