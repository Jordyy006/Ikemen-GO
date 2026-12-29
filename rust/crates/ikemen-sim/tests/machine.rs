use ikemen_sim::eval::eval;
use ikemen_sim::machine::{CompiledController, ExecResult, Sim, StateTable};
use ikemen_sim::vm;
use ikemen_state::CharState;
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

    // Tick 8: VelSet at time = 1.
    sim.tick().unwrap();
    assert_eq!(sim.chars[idx].vel, [2.0, 0.0]);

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

#[test]
fn extra_controllers_apply_expected_math() {
    let cns = "\
[Statedef 1]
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
    assert_eq!(sim.chars[idx].pos, [10.0, 20.0]);
    assert_eq!(sim.chars[idx].vars[1], 5);
    assert_eq!(sim.chars[idx].fvars[0], 1.5);
}

#[test]
fn compiled_executor_reports_unsupported_controllers() {
    let cns = "[Statedef 1]\n[State 1, x]\ntype = HitDef\ntrigger1 = 1\n";
    let table = compiled(cns);
    let ctrl: &CompiledController = &table.get(1).unwrap().controllers[0];
    let mut ch = CharState::default();
    assert_eq!(
        ikemen_sim::machine::execute(ctrl, &mut ch).unwrap(),
        ExecResult::Unsupported
    );
}
