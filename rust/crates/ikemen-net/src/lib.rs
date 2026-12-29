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
