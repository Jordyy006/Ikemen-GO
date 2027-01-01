use ikemen_vm::{
    parse_constants, parse_expression, parse_trigger_number, BinOp, CnsError, CnsFile, Expr,
    ExprError, MoveType, Physics, StateType, UnaryOp,
};

#[test]
fn normalizes_vel_x_in_parameter_expressions() {
    let normalized = ikemen_vm::normalize_expr("ifelse((vel x)=0, 41, ifelse((vel x)>0, 42, 43))");
    assert!(parse_expression(&normalized).is_ok());
}

#[test]
fn parses_kfm_velmul_ifelse_expression() {
    let src = ".85 * ifelse (AnimElemTime(6) < 0, 1, .8)";
    assert!(parse_expression(src).is_ok(), "{:?}", parse_expression(src));
}

#[test]
fn parses_const_references_and_cns_constants() {
    assert_eq!(
        parse_expression("const(velocity.walk.fwd.x)").unwrap(),
        Expr::Const("velocity.walk.fwd.x".into())
    );
    let map = parse_constants(
        "[Velocity]\nwalk.fwd = 2.4\njump.neu = 0,-8.4\n[Data]\nlife = 1000\n[Movement]\nyaccel = .44\n",
    );
    assert_eq!(map["velocity.walk.fwd.x"], 2.4);
    assert_eq!(map["velocity.jump.neu.y"], -8.4);
    assert_eq!(map["data.life"], 1000.0);
    assert_eq!(map["movement.yaccel"], 0.44);
}

#[test]
fn parses_arithmetic_with_precedence() {
    let e = parse_expression("1 + 2 * 3").unwrap();
    assert_eq!(
        e,
        Expr::Binary {
            op: BinOp::Add,
            left: Box::new(Expr::Int(1)),
            right: Box::new(Expr::Binary {
                op: BinOp::Mul,
                left: Box::new(Expr::Int(2)),
                right: Box::new(Expr::Int(3)),
            }),
        }
    );
}

#[test]
fn power_is_right_associative_and_binds_tighter_than_unary_minus() {
    let e = parse_expression("2 ** 3 ** 2").unwrap();
    assert_eq!(
        e,
        Expr::Binary {
            op: BinOp::Pow,
            left: Box::new(Expr::Int(2)),
            right: Box::new(Expr::Binary {
                op: BinOp::Pow,
                left: Box::new(Expr::Int(3)),
                right: Box::new(Expr::Int(2)),
            }),
        }
    );
    let e = parse_expression("-2 ** 2").unwrap();
    assert_eq!(
        e,
        Expr::Unary {
            op: UnaryOp::Neg,
            expr: Box::new(Expr::Binary {
                op: BinOp::Pow,
                left: Box::new(Expr::Int(2)),
                right: Box::new(Expr::Int(2)),
            }),
        }
    );
}

#[test]
fn parses_boolean_expression_from_mugen_trigger() {
    let e = parse_expression("(p2life <= 0) || (time > 100 && state = 0)").unwrap();
    let Expr::Binary {
        op: BinOp::LogicalOr,
        left,
        right,
    } = e
    else {
        panic!("expected || at the top");
    };
    assert!(matches!(*left, Expr::Binary { op: BinOp::Le, .. }));
    assert!(matches!(
        *right,
        Expr::Binary {
            op: BinOp::LogicalAnd,
            ..
        }
    ));
}

#[test]
fn parses_strings_calls_and_unary_ops() {
    let e = parse_expression("command = \"holdfwd\"").unwrap();
    assert_eq!(
        e,
        Expr::Binary {
            op: BinOp::Eq,
            left: Box::new(Expr::Ident("command".into())),
            right: Box::new(Expr::Str("holdfwd".into())),
        }
    );
    let e = parse_expression("var(1 + 2) + sin(time)").unwrap();
    let Expr::Binary { op, left, right } = e else {
        panic!("expected binary");
    };
    assert_eq!(op, BinOp::Add);
    assert!(matches!(*left, Expr::Call { ref name, .. } if name == "var"));
    assert!(matches!(*right, Expr::Call { ref name, .. } if name == "sin"));
    let e = parse_expression("!hitdefattr").unwrap();
    assert!(matches!(
        e,
        Expr::Unary {
            op: UnaryOp::Not,
            ..
        }
    ));
}

#[test]
fn parses_leading_and_trailing_dot_floats() {
    assert_eq!(parse_expression(".85").unwrap(), Expr::Float(0.85));
    assert_eq!(parse_expression("1.").unwrap(), Expr::Float(1.0));
    assert_eq!(
        parse_expression("x = -.5").unwrap(),
        Expr::Binary {
            op: BinOp::Eq,
            left: Box::new(Expr::Ident("x".into())),
            right: Box::new(Expr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(Expr::Float(0.5)),
            }),
        }
    );
}

#[test]
fn reports_expression_errors() {
    assert_eq!(parse_expression("").err(), Some(ExprError::Empty));
    assert_eq!(
        parse_expression("1 +").err(),
        Some(ExprError::UnexpectedEnd)
    );
    assert!(matches!(
        parse_expression("1 2").err(),
        Some(ExprError::TrailingInput(_))
    ));
    assert_eq!(
        parse_expression("1 $ 2").err(),
        Some(ExprError::TrailingInput("$".to_string()))
    );
}

const SAMPLE_CNS: &str = "\
[Statedef 0]
type = S
movetype = I
physics = S
anim = 0
ctrl = 1
juggle = 5

[State 0, 1]
type = ChangeState
value = 10
persistent = 2
triggerall = time >= 0
trigger1 = command = \"holdfwd\"
trigger2 = p2life <= 0 || state = 0

[Statedef 200]
type = C
movetype = A
physics = N

[State 200, Attack]
type = HitDef
attr = S, NA
damage = 20, 5
persistent = 0
trigger1 = animtime = 0
";

#[test]
fn parses_cns_statedefs_and_controllers() {
    let file = CnsFile::parse(SAMPLE_CNS).unwrap();
    assert_eq!(file.states.len(), 2);
    assert_eq!(file.controller_count(), 2);

    let s0 = &file.states[0];
    assert_eq!(s0.def.number, 0);
    assert_eq!(s0.def.state_type, Some(StateType::S));
    assert_eq!(s0.def.move_type, Some(MoveType::I));
    assert_eq!(s0.def.physics, Some(Physics::S));
    assert_eq!(s0.def.anim, Some(Expr::Int(0)));
    assert_eq!(s0.def.ctrl, Some(Expr::Int(1)));
    assert_eq!(s0.def.juggle, Some(5));

    let c = &s0.controllers[0];
    assert_eq!(c.name, "changestate");
    assert_eq!(c.source, "state 0, 1");
    assert_eq!(c.persistent, 2);
    assert_eq!(c.params.get("value"), Some("10"));
    assert_eq!(c.triggers.len(), 3);
    assert_eq!(c.triggers[0].number, 0); // triggerall first
    assert_eq!(c.triggers[1].number, 1);
    assert_eq!(c.triggers[2].number, 2);
    assert_eq!(
        c.triggers[1].expr,
        Expr::Call {
            name: "command".into(),
            args: vec![Expr::Str("holdfwd".into())],
        }
    );

    let s200 = file.state_def(200).unwrap();
    assert_eq!(s200.state_type, Some(StateType::C));
    assert_eq!(s200.move_type, Some(MoveType::A));
    assert_eq!(s200.physics, Some(Physics::N));
    let hit = &file.states[1].controllers[0];
    assert_eq!(hit.name, "hitdef");
    assert_eq!(hit.persistent, i32::MAX);
    assert_eq!(hit.params.get("damage"), Some("20, 5"));
    assert_eq!(hit.triggers[0].number, 1);
}

#[test]
fn rejects_invalid_state_type_and_trigger_names() {
    let err = CnsFile::parse("[Statedef 1]\ntype = X\n").err().unwrap();
    assert_eq!(err, CnsError::Message("Invalid statetype: X".into()));

    let text = "[Statedef 1]\n[State 1]\ntype = VarSet\ntriggerx = 1\n";
    let err = CnsFile::parse(text).err().unwrap();
    assert_eq!(
        err,
        CnsError::Message("Invalid trigger name: triggerx".into())
    );
}

#[test]
fn trigger_number_rules() {
    assert_eq!(parse_trigger_number("triggerall"), Some((0, true)));
    assert_eq!(parse_trigger_number("trigger12"), Some((12, false)));
    assert_eq!(parse_trigger_number("trigger0"), None);
    assert_eq!(parse_trigger_number("trigger65537"), None);
    assert_eq!(parse_trigger_number("triggerx"), None);
    assert_eq!(parse_trigger_number("trigger"), None);
}
