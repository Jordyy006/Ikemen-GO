use ikemen_vm::zss::ZssCompiler;
use ikemen_vm::{parse_constants, CnsFile};
use std::collections::BTreeMap;

fn data(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/../../../data/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("data file")
}

#[test]
fn compiles_real_common1_zss_with_functions() {
    let mut constants: BTreeMap<String, f32> = BTreeMap::new();
    constants.extend(parse_constants(&data("common.const")));
    let mut zss = ZssCompiler::new();
    let funcs = zss
        .compile_file(&data("functions.zss"), &constants)
        .unwrap();
    assert_eq!(funcs.states.len(), 1);
    assert_eq!(funcs.states[0].def.number, -4);
    assert!(zss.functions.len() > 10);
    let common = zss
        .compile_file(&data("common1.cns.zss"), &constants)
        .unwrap();
    assert!(common.states.len() > 50, "states: {}", common.states.len());
    let walk = common.states.iter().find(|s| s.def.number == 20).unwrap();
    assert!(!walk.controllers.is_empty());
    assert!(walk
        .controllers
        .iter()
        .any(|c| c.name == "velset" && c.params.get("x").unwrap().contains("velocity.walk.fwd.x")));
    // StateDef +1 maps to the internal state -10.
    let demo = std::fs::read_to_string(format!(
        "{}/../../../data/demo.zss",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let parsed = zss.compile_file(&demo, &constants).unwrap();
    assert!(parsed.states.iter().all(|s| s.def.number != 1));
    eprintln!("ZSS warnings: {}", zss.warnings.len());
    for w in zss.warnings.iter().take(15) {
        eprintln!("  {w}");
    }
}

#[test]
fn all_common_states_files_compile() {
    let constants = parse_constants(&data("common.const"));
    let mut zss = ZssCompiler::new();
    let names = [
        "functions.zss",
        "action.zss",
        "demo.zss",
        "dizzy.zss",
        "guardbreak.zss",
        "score.zss",
        "system.zss",
        "tag.zss",
        "training.zss",
    ];
    for name in names {
        let text = data(name);
        let start = zss.warnings.len();
        zss.compile_file(&text, &constants)
            .unwrap_or_else(|e| panic!("{name} failed: {e}"));
        let added: Vec<String> = zss.warnings[start..].to_vec();
        eprintln!(
            "{name}: {} warnings {:?}",
            added.len(),
            &added[..added.len().min(4)]
        );
    }
}

#[test]
fn resolves_all_const_statedefs_in_real_common_files() {
    let constants = parse_constants(&data("common.const"));
    let mut zss = ZssCompiler::new();
    let mut found = 0;
    for name in ["dizzy.zss", "guardbreak.zss", "tag.zss"] {
        let text = data(name);
        let cns = zss.compile_file(&text, &constants).unwrap();
        for line in text.lines() {
            let Some(rest) = line.trim().strip_prefix("[StateDef const(") else {
                continue;
            };
            let key = rest.split(')').next().unwrap().trim().to_ascii_lowercase();
            let expected = constants[&key] as i32;
            assert!(
                cns.states.iter().any(|s| s.def.number == expected),
                "{name}: missing state {expected} from const({key})"
            );
            found += 1;
        }
    }
    assert_eq!(found, 12);
}

#[test]
fn core_common_zss_files_compile_with_zero_warnings() {
    let constants = parse_constants(&data("common.const"));
    let mut zss = ZssCompiler::new();
    assert!(
        zss.compile_file(&data("functions.zss"), &constants)
            .unwrap()
            .states
            .len()
            == 1
    );
    assert!(
        zss.compile_file(&data("common1.cns.zss"), &constants)
            .unwrap()
            .states
            .len()
            > 50
    );
    assert!(
        zss.compile_file(&data("demo.zss"), &constants)
            .unwrap()
            .states
            .len()
            == 1
    );
    assert!(zss.warnings.is_empty(), "warnings: {:?}", zss.warnings);
}

#[test]
fn ignore_hit_pause_block_sets_flag_on_controllers() {
    let mut zss = ZssCompiler::new();
    let cns = zss
        .compile_file(
            "[StateDef 0;]\nignoreHitPause{\n\tnull{}\n}\n",
            &BTreeMap::new(),
        )
        .unwrap();
    assert_eq!(cns.states.len(), 1);
    assert_eq!(cns.states[0].controllers.len(), 1);
    assert_eq!(cns.states[0].controllers[0].ignore_hit_pause, Some(true));
}

#[test]
fn lowers_if_else_and_zss_locals_to_controllers() {
    let mut zss = ZssCompiler::new();
    let src = "\
[Function SetSpeed(x) ret]
let ret = $x + 1;

[StateDef 20; type: S; physics: S;]
if command = \"holdfwd\" {
	let spd = call SetSpeed(2);
	velSet{x: $spd;}
} else if command = \"holdback\" {
	sysVar(1) := -1;
} else {
	velSet{x: 0;}
}
";
    let cns = zss.compile_file(src, &BTreeMap::new()).unwrap();
    assert_eq!(cns.states.len(), 1);
    let ctrls = &cns.states[0].controllers;
    assert!(ctrls.len() >= 4, "controllers: {ctrls:?}");
    assert!(ctrls.iter().any(|c| c.name == "zsslet"));
    assert!(ctrls.iter().any(|c| c.name == "velset"));
    assert!(ctrls.iter().any(|c| c.name == "zsssysvarset"));
    assert!(zss.warnings.is_empty(), "warnings: {:?}", zss.warnings);
    let _ = CnsFile::default();
}
