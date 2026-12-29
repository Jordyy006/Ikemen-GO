use ikemen_sim::{eval, execute, triggers_pass, EvalError, ExecResult, Value};
use ikemen_state::CharState;
use ikemen_vm::{parse_expression, CnsFile, Controller};

fn controllers(text: &str) -> Vec<Controller> {
    CnsFile::parse(text)
        .unwrap()
        .states
        .into_iter()
        .flat_map(|s| s.controllers)
        .collect()
}

#[test]
fn evaluates_identifiers_and_functions() {
    let mut ch = CharState::default();
    ch.state.time = 12;
    ch.state.no = 200;
    ch.life = 750;
    ch.power = 1500;
    ch.ctrl = true;
    ch.vars[3] = 42;

    let ev = |src: &str| eval(&parse_expression(src).unwrap(), &ch).unwrap();
    assert_eq!(ev("time + stateno"), Value::Int(212));
    assert_eq!(ev("var(3) * 2"), Value::Int(84));
    assert!(ev("life > 500 && ctrl").truthy());
    assert_eq!(ev("ifelse(ctrl, 1, 2)"), Value::Int(1));
    assert_eq!(ev("abs(-3)"), Value::Int(3));
    assert_eq!(ev("floor(1.9)"), Value::Int(1));
    assert_eq!(ev("10 / 4"), Value::Int(2));
    assert_eq!(ev("10.0 / 4"), Value::Float(2.5));
}

#[test]
fn logical_operators_short_circuit() {
    let ch = CharState::default();
    let ev = |src: &str| eval(&parse_expression(src).unwrap(), &ch);
    // time is 0: `time = 0` is true, so `&&` must evaluate its right side.
    assert_eq!(ev("time = 0 && 1 / 0"), Err(EvalError::DivisionByZero));
    // Left side false: `&&` short-circuits and never divides.
    assert_eq!(ev("time = 1 && 1 / 0").unwrap(), Value::Int(0));
    // Left side false: `||` evaluates its right side.
    assert_eq!(ev("time = 1 || 1 / 0"), Err(EvalError::DivisionByZero));
    // Left side true: `||` short-circuits.
    assert_eq!(ev("time = 0 || 1 / 0").unwrap(), Value::Int(1));
}

#[test]
fn unknown_names_are_errors() {
    let ch = CharState::default();
    assert_eq!(
        eval(&parse_expression("nope").unwrap(), &ch),
        Err(EvalError::UnknownIdent("nope".into()))
    );
    assert_eq!(
        eval(&parse_expression("nope(1)").unwrap(), &ch),
        Err(EvalError::UnknownFunction("nope".into()))
    );
}

const STATE_SWITCH: &str = "\
[Statedef 0]
[State 0, check]
type = ChangeState
value = 200
triggerall = ctrl
trigger1 = time = 0
trigger1 = life > 0
trigger2 = power > 0
";

#[test]
fn triggerall_and_grouped_triggers_follow_mugen_rules() {
    let ctrl = &controllers(STATE_SWITCH)[0];
    let mut ch = CharState {
        ctrl: true,
        life: 10,
        ..CharState::default()
    };

    // trigger1 group: both lines true.
    assert!(triggers_pass(ctrl, &ch).unwrap());

    // Same trigger number repeated is ANDed: life > 0 fails, power is 0 so
    // trigger2 also fails.
    ch.life = 0;
    assert!(!triggers_pass(ctrl, &ch).unwrap());

    // trigger2 passes on its own.
    ch.power = 1;
    assert!(triggers_pass(ctrl, &ch).unwrap());

    // triggerall must pass regardless of numbered triggers.
    ch.ctrl = false;
    assert!(!triggers_pass(ctrl, &ch).unwrap());
}

#[test]
fn change_state_is_applied_at_end_of_tick() {
    let ctrl = &controllers(STATE_SWITCH)[0];
    let mut ch = CharState {
        ctrl: true,
        power: 1, // lets trigger2 pass while time is not 0
        ..CharState::default()
    };
    ch.state.no = 5;
    ch.state.time = 7;

    let res = execute(ctrl, &mut ch).unwrap();
    assert_eq!(res, ExecResult::Executed);
    assert_eq!(ch.pending_state, Some(200));
    assert_eq!(ch.state.no, 5); // still the old state until the tick ends

    ch.apply_pending_state();
    assert_eq!(ch.state.no, 200);
    assert_eq!(ch.state.prev_no, 5);
    assert_eq!(ch.state.time, 0);
    assert_eq!(ch.pending_state, None);
}

#[test]
fn var_set_vel_set_and_pos_add_execute() {
    let text = "\
[Statedef 10]
[State 10, a]
type = VarSet
v = 2
value = time + 10
trigger1 = 1
[State 10, b]
type = VelSet
x = 3.5
y = -1
trigger1 = 1
[State 10, c]
type = PosAdd
x = 1
y = 2
trigger1 = 1
[State 10, d]
type = PowerAdd
value = 50
trigger1 = 1
";
    let ctrls = controllers(text);
    assert_eq!(ctrls.len(), 4);
    let mut ch = CharState::default();
    ch.state.time = 5;
    for c in &ctrls {
        assert_eq!(execute(c, &mut ch).unwrap(), ExecResult::Executed);
    }
    assert_eq!(ch.vars[2], 15);
    assert_eq!(ch.vel, [3.5, -1.0]);
    assert_eq!(ch.pos, [1.0, 2.0]);
    assert_eq!(ch.power, 50);
}

#[test]
fn unknown_controller_is_reported_not_executed() {
    let text = "[Statedef 1]\n[State 1, x]\ntype = HitDef\ntrigger1 = 1\n";
    let ctrl = &controllers(text)[0];
    let mut ch = CharState::default();
    assert_eq!(execute(ctrl, &mut ch).unwrap(), ExecResult::Unsupported);
}
