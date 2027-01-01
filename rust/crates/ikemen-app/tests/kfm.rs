//! Optional integration check against a real Kung Fu Man install.
//! Run locally with: `KFM_DEF=<path to kfm.def> cargo test -p ikemen-app --test kfm -- --nocapture`

use ikemen_content::LoadedChar;
use ikemen_sim::machine::{Sim, StateTable};
use ikemen_state::CharState;

#[test]
fn loads_real_kfm_with_common1_zss() {
    let Ok(def) = std::env::var("KFM_DEF") else {
        return;
    };
    let loaded = LoadedChar::load(std::path::Path::new(&def)).expect("load kfm.def");
    assert!(loaded.sff.is_some(), "SFF v1 must decode");
    assert!((loaded.constants["velocity.walk.fwd.x"] - 2.4).abs() < 1e-6);
    let table = StateTable::from_cns(&loaded.cns).expect("compile all CNS + ZSS states");
    assert!(table.get(200).is_some(), "KFM state 200");
    assert!(table.get(20).is_some(), "common1.cns.zss walk state 20");

    // Walking forward in ZSS state 20 sets vel.x = const(velocity.walk.fwd.x).
    let mut sim = Sim::new(table);
    let mut ch = CharState {
        pos: [0.0, 0.0],
        commands: vec!["holdfwd".to_string()],
        ..CharState::default()
    };
    ch.state.no = 20;
    ch.constants = loaded.constants.clone();
    ch.localcoord = [
        loaded.def.localcoord[0] as f32,
        loaded.def.localcoord[1] as f32,
    ];
    let idx = sim.add_char(ch);
    sim.tick().expect("tick");
    // VelSet sets 2.4; standing friction (0.85) is applied at the end of the tick.
    assert!(
        (sim.chars[idx].vel[0] - 2.04).abs() < 1e-5,
        "walk velocity after friction: {}",
        sim.chars[idx].vel[0]
    );
}
