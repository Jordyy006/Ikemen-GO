use ikemen_air::AnimationTable;
use ikemen_net::{RollbackGame, RollbackSession};
use ikemen_sim::machine::{Sim, StateTable};
use ikemen_state::{CharState, GameState};
use ikemen_vm::CnsFile;

const CNS: &str = "\
[Statedef 0]
type = S
physics = S
anim = 0

[Statedef 200]
type = S
movetype = A
physics = S
anim = 200

[State 200, hit]
type = HitDef
damage = 10
trigger1 = time = 2

[State 200, end]
type = ChangeState
value = 0
ctrl = 1
trigger1 = time = 12
";

const AIR: &str = "\
[Begin Action 0]
Clsn2: 1
 Clsn2[0] = -16,-60,16,0
0,0, 0,0, -1

[Begin Action 200]
Clsn2: 1
 Clsn2[0] = -16,-60,16,0
Clsn1: 1
 Clsn1[0] = 10,-50,48,-35
0,0, 0,0, 5
";

struct TestGame {
    sim: Sim,
}

impl TestGame {
    fn new() -> Self {
        let file = CnsFile::parse(CNS).unwrap();
        let table = StateTable::from_cns(&file).unwrap();
        let (anims, warnings) = AnimationTable::from_text("t.air", AIR, false);
        assert!(warnings.is_empty(), "{warnings:?}");
        let mut sim = Sim::new(table);
        sim.anims = anims;
        let a = CharState {
            life: 100,
            pos: [-40.0, 0.0],
            ..CharState::default()
        };
        sim.add_char(a);
        let b = CharState {
            life: 100,
            pos: [40.0, 0.0],
            facing: -1.0,
            ..CharState::default()
        };
        sim.add_char(b);
        Self { sim }
    }
}

/// Input bits: 1 = walk forward, 2 = attack.
impl RollbackGame for TestGame {
    type Input = u32;

    fn snapshot(&self) -> GameState {
        self.sim.snapshot()
    }

    fn restore(&mut self, state: &GameState) {
        self.sim.restore(state);
    }

    fn step(&mut self, inputs: [u32; 2]) {
        for (i, inp) in inputs.iter().enumerate() {
            if let Some(ch) = self.sim.chars.get_mut(i) {
                if ch.ctrl && ch.state.no == 0 && ch.hitstun == 0 && !self.sim.round_over {
                    ch.vel[0] = if inp & 1 != 0 { 2.0 * ch.facing } else { 0.0 };
                    if inp & 2 != 0 {
                        ch.vel[0] = 0.0;
                        ch.ctrl = false;
                        ch.pending_state = Some(200);
                    }
                }
            }
        }
        let _ = self.sim.tick();
    }
}

fn input_sequences() -> (Vec<u32>, Vec<u32>) {
    let p0: Vec<u32> = (0..60)
        .map(|f| match f % 12 {
            2 => 2,
            3..=8 => 1,
            _ => 0,
        })
        .collect();
    let p1: Vec<u32> = (0..60)
        .map(|f| match f % 15 {
            4 => 2,
            5..=9 => 1,
            _ => 0,
        })
        .collect();
    (p0, p1)
}

#[test]
fn predicted_rollback_converges_to_the_authoritative_run() {
    let (p0, p1) = input_sequences();
    let n = p0.len() as i32;

    // Reference: both inputs known for every frame.
    let mut reference = TestGame::new();
    for f in 0..n {
        reference.step([p0[f as usize], p1[f as usize]]);
    }
    let expected = reference.snapshot().checksum();

    // Peer 0: remote inputs arrive 4 frames late (predicted in the meantime).
    let mut session = RollbackSession::new(TestGame::new(), 0, 32);
    for f in 0..n {
        session.advance(p0[f as usize]);
        let confirmed = f - 4;
        if confirmed >= 0 {
            session
                .receive_remote(confirmed, p1[confirmed as usize])
                .unwrap();
        }
    }
    // Deliver the remaining remote inputs.
    for f in (n - 4).max(0)..n {
        session.receive_remote(f, p1[f as usize]).unwrap();
    }

    assert!(
        session.mispredictions > 0,
        "the test must exercise rollback"
    );
    assert_eq!(session.game.snapshot().checksum(), expected);
}
