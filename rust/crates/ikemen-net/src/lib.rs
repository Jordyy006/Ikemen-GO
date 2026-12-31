//! Rollback netcode scaffolding (M7).
//!
//! Reduced port of the save-state ring used by `src/rollback.go` (replay-v100):
//! a fixed-size ring of `GameState` snapshots keyed by frame number, used to
//! roll back, invalidate speculative states and resimulate. The actual GGPO
//! session (packet exchange, input prediction) is not wired yet; this crate
//! holds the deterministic part that can be tested locally.

use ikemen_state::GameState;

/// Fixed-size ring of rollback snapshots (one per frame).
#[derive(Debug, Clone)]
pub struct RollbackBuffer {
    capacity: usize,
    states: Vec<Option<GameState>>,
    latest: Option<i32>,
}

impl RollbackBuffer {
    /// A buffer of `capacity` frames (panics if `capacity == 0`).
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "rollback capacity must be > 0");
        Self {
            capacity,
            states: vec![None; capacity],
            latest: None,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Stores the snapshot of `frame` (`GameState::frame` must match).
    pub fn save(&mut self, frame: i32, state: GameState) {
        debug_assert_eq!(state.frame, frame);
        let idx = frame.rem_euclid(self.capacity as i32) as usize;
        self.states[idx] = Some(state);
        self.latest = Some(frame);
    }

    /// Returns the snapshot of `frame` if it is still in the ring.
    pub fn load(&self, frame: i32) -> Option<&GameState> {
        let idx = frame.rem_euclid(self.capacity as i32) as usize;
        self.states[idx].as_ref().filter(|s| s.frame == frame)
    }

    /// Most recent frame stored (`None` before the first save).
    pub fn latest_frame(&self) -> Option<i32> {
        self.latest
    }

    /// Drops every snapshot newer than `frame` (called after a rollback so
    /// speculative states are not reused).
    pub fn invalidate_after(&mut self, frame: i32) {
        for slot in &mut self.states {
            if let Some(state) = slot {
                if state.frame > frame {
                    *slot = None;
                }
            }
        }
        let idx = frame.rem_euclid(self.capacity as i32) as usize;
        self.latest = if self.states[idx].is_some() {
            Some(frame)
        } else {
            None
        };
    }

    /// Clears the ring (e.g. on a new round).
    pub fn clear(&mut self) {
        self.states.fill(None);
        self.latest = None;
    }

    /// Number of snapshots currently held.
    pub fn len(&self) -> usize {
        self.states.iter().filter(|s| s.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Game driven by a [`RollbackSession`]: a snapshot/restore pair and a `step`
/// that advances the simulation by one tick for the given inputs.
pub trait RollbackGame {
    type Input: Copy + Default + PartialEq;
    fn snapshot(&self) -> GameState;
    fn restore(&mut self, state: &GameState);
    fn step(&mut self, inputs: [Self::Input; 2]);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    /// The snapshot needed to roll back to `frame` is not in the ring.
    MissingSnapshot(i32),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::MissingSnapshot(frame) => {
                write!(f, "no rollback snapshot for frame {frame}")
            }
        }
    }
}

impl std::error::Error for SessionError {}

/// Deterministic rollback session: local inputs are applied immediately, the
/// remote player is predicted from its last confirmed input, and a late
/// confirmed input that differs triggers a rollback + resimulation from the
/// saved snapshot (`rollback.go` loop, without the actual packet transport).
#[derive(Debug)]
pub struct RollbackSession<G: RollbackGame> {
    pub game: G,
    pub local_player: usize,
    pub frame: i32,
    pub mispredictions: u32,
    buffer: RollbackBuffer,
    local_log: std::collections::BTreeMap<i32, G::Input>,
    remote_log: std::collections::BTreeMap<i32, G::Input>,
    used: std::collections::BTreeMap<i32, [G::Input; 2]>,
}

impl<G: RollbackGame> RollbackSession<G> {
    /// Creates a session; `capacity` is the rollback window in frames.
    pub fn new(game: G, local_player: usize, capacity: usize) -> Self {
        Self {
            game,
            local_player: local_player % 2,
            frame: 0,
            mispredictions: 0,
            buffer: RollbackBuffer::new(capacity),
            local_log: std::collections::BTreeMap::new(),
            remote_log: std::collections::BTreeMap::new(),
            used: std::collections::BTreeMap::new(),
        }
    }

    /// Inputs used for frame `f`: local inputs from the local log, remote
    /// inputs from the confirmed log, predicted with the last confirmed
    /// remote input when missing.
    fn inputs_for(&self, f: i32) -> [G::Input; 2] {
        let mut inputs = [G::Input::default(); 2];
        let opp = 1 - self.local_player;
        inputs[self.local_player] = self.local_log.get(&f).copied().unwrap_or_default();
        inputs[opp] = match self.remote_log.get(&f) {
            Some(v) => *v,
            None => self
                .remote_log
                .range(..f)
                .next_back()
                .map(|(_, v)| *v)
                .unwrap_or_default(),
        };
        inputs
    }

    /// Simulates one frame with `local_input`; remote input is predicted.
    pub fn advance(&mut self, local_input: G::Input) {
        let f = self.frame;
        self.local_log.insert(f, local_input);
        let inputs = self.inputs_for(f);
        self.buffer.save(f, self.game.snapshot());
        self.game.step(inputs);
        self.used.insert(f, inputs);
        self.frame += 1;
    }

    /// Confirms the remote input of `frame`. When it differs from what was
    /// simulated, the session rolls back to that frame and resimulates every
    /// frame up to the present. Returns `true` on a rollback.
    pub fn receive_remote(&mut self, frame: i32, input: G::Input) -> Result<bool, SessionError> {
        self.remote_log.insert(frame, input);
        let start = frame.max(0);
        let mut mismatch = None;
        for k in start..self.frame {
            let want = self.inputs_for(k);
            if self.used.get(&k) != Some(&want) {
                mismatch = Some(k);
                break;
            }
        }
        let Some(start) = mismatch else {
            return Ok(false);
        };
        let snapshot = self
            .buffer
            .load(start)
            .ok_or(SessionError::MissingSnapshot(start))?
            .clone();
        self.game.restore(&snapshot);
        for k in start..self.frame {
            let inputs = self.inputs_for(k);
            self.buffer.save(k, self.game.snapshot());
            self.game.step(inputs);
            self.used.insert(k, inputs);
        }
        self.mispredictions += 1;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ikemen_state::{CharState, GameState};

    fn snapshot(frame: i32) -> GameState {
        let mut ch = CharState::default();
        ch.state.time = frame;
        GameState {
            frame,
            chars: vec![ch],
            ..GameState::default()
        }
    }

    #[test]
    fn saves_and_loads_snapshots_by_frame() {
        let mut buf = RollbackBuffer::new(8);
        for f in 0..5 {
            buf.save(f, snapshot(f));
        }
        assert_eq!(buf.len(), 5);
        assert_eq!(buf.latest_frame(), Some(4));
        let s = buf.load(3).unwrap();
        assert_eq!(s.frame, 3);
        assert_eq!(s.chars[0].state.time, 3);
        assert!(buf.load(5).is_none());
    }

    #[test]
    fn ring_overwrites_oldest_frames() {
        let mut buf = RollbackBuffer::new(4);
        for f in 0..8 {
            buf.save(f, snapshot(f));
        }
        // Frames 0..3 were overwritten by 4..7.
        assert!(buf.load(0).is_none());
        assert!(buf.load(3).is_none());
        assert!(buf.load(4).is_some());
        assert_eq!(buf.load(7).unwrap().frame, 7);
    }

    #[test]
    fn invalidation_drops_newer_speculative_states() {
        let mut buf = RollbackBuffer::new(8);
        for f in 0..6 {
            buf.save(f, snapshot(f));
        }
        buf.invalidate_after(2);
        assert!(buf.load(0).is_some());
        assert!(buf.load(2).is_some());
        assert!(buf.load(3).is_none());
        assert!(buf.load(5).is_none());
        assert_eq!(buf.latest_frame(), Some(2));
        assert_eq!(buf.len(), 3);
    }
}
