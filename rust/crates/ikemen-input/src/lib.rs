//! Input command definitions from M.U.G.E.N `.cmd` files (M6).
//!
//! Parses character command definitions and matches their directional/button
//! tokens against a rolling per-player input history.

use ikemen_core::atoi;
use ikemen_def::IniDocument;

/// One `[Command]` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandDef {
    pub name: String,
    /// Normalized command tokens, e.g. `["D", "DF", "F", "a"]`.
    pub tokens: Vec<String>,
    pub time: i32,
    pub buffer_time: i32,
}

/// Parses the `[Command]` blocks of a `.cmd` file (case-insensitive).
fn is_plain_direction(token: &str) -> bool {
    matches!(
        token,
        "U" | "D" | "B" | "F" | "L" | "R" | "N" | "UF" | "UB" | "DF" | "DB" | "UL"
            | "UR" | "DL" | "DR"
    )
}

fn expand_auto_greater(tokens: Vec<String>) -> Vec<String> {
    if tokens.len() < 2 {
        return tokens;
    }
    let mut expanded = Vec::with_capacity(tokens.len() * 2);
    expanded.push(tokens[0].clone());
    for index in 1..tokens.len() {
        if tokens[index] == tokens[index - 1] && is_plain_direction(&tokens[index]) {
            expanded.push(format!(">~{}", tokens[index]));
            expanded.push(format!(">{}", tokens[index]));
        } else {
            expanded.push(tokens[index].clone());
        }
    }
    expanded
}

pub fn parse_cmd(text: &str) -> Vec<CommandDef> {
    let doc = IniDocument::parse(text);
    doc.blocks
        .iter()
        .filter(|b| b.name == "command")
        .filter_map(|b| {
            let section = &b.section;
            let name = section.get("name")?.trim().trim_matches('"').to_string();
            let tokens = expand_auto_greater(
                section
                    .get("command")
                    .unwrap_or("")
                    .split(',')
                    .map(|token| token.trim().to_string())
                    .filter(|token| !token.is_empty())
                    .collect(),
            );
            let time = atoi(section.get("time").unwrap_or("15"));
            Some(CommandDef {
                name,
                tokens,
                time,
                step_time: section.get("step.time").map(|value| atoi(value)).unwrap_or(time),
                buffer_time: atoi(section.get("buffer.time").unwrap_or("1")),
            })
        })
        .collect()
}

/// One player's physical pad state. Directions are screen-relative; the
/// game converts them to forward/back relative to that fighter's facing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PadState {
    /// Screen-relative horizontal directions (MUGEN L/R).
    pub left: bool,
    pub right: bool,
    /// Facing-relative directions (MUGEN B/F), populated by the game.
    pub back: bool,
    pub forward: bool,
    pub up: bool,
    pub down: bool,
    pub a: bool,
    pub b: bool,
    pub c: bool,
    pub x: bool,
    pub y: bool,
    pub z: bool,
    pub start: bool,
    pub d: bool,
    pub w: bool,
    pub m: bool,
}

/// Returns whether a case-sensitive M.U.G.E.N command token is held.
/// Uppercase directions (`F`, `B`, `U`, `D`, `DF`, etc.) are distinct
/// from lowercase buttons (`a` through `m`).
pub fn token_held(tok: &str, pad: &PadState) -> bool {
    if let Some(inner) = tok.strip_prefix('/') {
        return token_held(inner, pad);
    }
    if let Some(inner) = tok.strip_prefix(char::from(36)) {
        return token_held_relaxed(inner, pad);
    }
    if tok.contains('|') {
        return tok.split('|').any(|part| token_held(part, pad));
    }
    if tok.contains('+') {
        return tok.split('+').all(|part| token_held(part, pad));
    }
    match tok {
        "a" => pad.a,
        "b" => pad.b,
        "c" => pad.c,
        "x" => pad.x,
        "y" => pad.y,
        "z" => pad.z,
        "s" | "start" => pad.start,
        "d" => pad.d,
        "w" => pad.w,
        "m" | "menu" => pad.m,
        "F" => pad.forward && !pad.back && !pad.up && !pad.down,
        "B" => pad.back && !pad.forward && !pad.up && !pad.down,
        "L" => pad.left && !pad.right && !pad.up && !pad.down,
        "R" => pad.right && !pad.left && !pad.up && !pad.down,
        "U" => pad.up && !pad.down && !pad.back && !pad.forward,
        "D" => pad.down && !pad.up && !pad.back && !pad.forward,
        "DF" => pad.down && pad.forward && !pad.up && !pad.back,
        "DB" => pad.down && pad.back && !pad.up && !pad.forward,
        "UF" => pad.up && pad.forward && !pad.down && !pad.back,
        "UB" => pad.up && pad.back && !pad.down && !pad.forward,
        "DL" => pad.down && pad.left && !pad.up && !pad.right,
        "DR" => pad.down && pad.right && !pad.up && !pad.left,
        "UL" => pad.up && pad.left && !pad.down && !pad.right,
        "UR" => pad.up && pad.right && !pad.down && !pad.left,
        "N" => !pad.left && !pad.right && !pad.back && !pad.forward && !pad.up && !pad.down,
        _ => false,
    }
}

fn token_held_relaxed(tok: &str, pad: &PadState) -> bool {
    if tok.contains('|') {
        return tok.split('|').any(|part| token_held_relaxed(part, pad));
    }
    if tok.contains('+') {
        return tok.split('+').all(|part| token_held_relaxed(part, pad));
    }
    match tok {
        "U" => pad.up,
        "D" => pad.down,
        "B" => pad.back,
        "F" => pad.forward,
        "L" => pad.left,
        "R" => pad.right,
        "UF" => pad.up && pad.forward,
        "UB" => pad.up && pad.back,
        "DF" => pad.down && pad.forward,
        "DB" => pad.down && pad.back,
        "UL" => pad.up && pad.left,
        "UR" => pad.up && pad.right,
        "DL" => pad.down && pad.left,
        "DR" => pad.down && pad.right,
        _ => token_held(tok, pad),
    }
}

/// Checks whether a command step was newly pressed on this frame.
fn token_pressed_at(tok: &str, frames: &[PadState], index: usize) -> bool {
    let token = tok.strip_prefix('>').unwrap_or(tok);
    if token.contains('|') {
        return token
            .split('|')
            .any(|part| token_pressed_at(part, frames, index));
    }
    if token.contains('+') {
        return token
            .split('+')
            .all(|part| token_pressed_at(part, frames, index));
    }
    let current = token_held(token, &frames[index]);
    let previous = index
        .checked_sub(1)
        .is_some_and(|previous| token_held(token, &frames[previous]));
    current && !previous
}

/// Evaluates one command token at a specific history frame. Charge tokens such
/// as `~30a` require the button to have been held for the requested frames
/// before its release.
fn token_matches_at(tok: &str, frames: &[PadState], index: usize) -> bool {
    let token = tok.strip_prefix('>').unwrap_or(tok);
    let current = &frames[index];
    let previous = index.checked_sub(1).map(|previous| &frames[previous]);
    if let Some(release) = token.strip_prefix('~') {
        let digits = release.chars().take_while(|ch| ch.is_ascii_digit()).count();
        let (charge, inner) = release.split_at(digits);
        if inner.is_empty() || token_held(inner, current) {
            return false;
        }
        let Some(previous) = previous else {
            return false;
        };
        if !token_held(inner, previous) {
            return false;
        }
        if let Ok(required) = charge.parse::<usize>() {
            let mut held_frames = 0;
            let mut cursor = index;
            while cursor > 0 {
                cursor -= 1;
                if token_held(inner, &frames[cursor]) {
                    held_frames += 1;
                } else {
                    break;
                }
            }
            return held_frames >= required;
        }
        return true;
    }
    if let Some(hold) = token.strip_prefix('/') {
        let digits = hold.chars().take_while(|ch| ch.is_ascii_digit()).count();
        let (charge, inner) = hold.split_at(digits);
        if inner.is_empty() || !token_held(inner, current) {
            return false;
        }
        if let Ok(required) = charge.parse::<usize>() {
            if required > 1 {
                let mut held_frames = 0;
                let mut cursor = index + 1;
                while cursor > 0 {
                    cursor -= 1;
                    if token_held(inner, &frames[cursor]) {
                        held_frames += 1;
                    } else {
                        break;
                    }
                }
                return held_frames >= required;
            }
        }
        return true;
    }
    token_pressed_at(token, frames, index)
}

/// Sliding window of the most recent pad frames, used to match [`CommandDef`]
/// entries (`CommandList.Buffer` in `src/input.go`, reduced).
#[derive(Debug, Clone, Default)]
pub struct CommandBuffer {
    pub frames: Vec<PadState>,
    pub max_len: usize,
}

impl CommandBuffer {
    pub fn new(time: usize) -> Self {
        Self {
            frames: Vec::new(),
            max_len: time.max(1),
        }
    }

    /// Appends the pad state of the current frame.
    pub fn push(&mut self, pad: PadState) {
        let cap = if self.max_len == 0 { 60 } else { self.max_len };
        if self.frames.len() == cap {
            self.frames.remove(0);
        }
        self.frames.push(pad);
    }

    /// Detects a second rising edge of a direction within the given
    /// interval. Used by M.U.G.E.N's built-in double-tap run controls.
    pub fn double_tap_forward(&self, max_gap: usize) -> bool {
        self.double_tap(true, max_gap)
    }

    pub fn double_tap_back(&self, max_gap: usize) -> bool {
        self.double_tap(false, max_gap)
    }

    fn double_tap(&self, forward: bool, max_gap: usize) -> bool {
        if self.frames.len() < 3 {
            return false;
        }
        let held = |pad: &PadState| {
            if forward {
                pad.forward && !pad.back
            } else {
                pad.back && !pad.forward
            }
        };
        let last = self.frames.len() - 1;
        if !held(&self.frames[last]) || held(&self.frames[last - 1]) {
            return false;
        }
        let first = last.saturating_sub(max_gap.max(1));
        (first..last - 1)
            .rev()
            .any(|index| held(&self.frames[index]) && !held(&self.frames[index.saturating_sub(1)]))
    }

    /// Matches a command over its input-time window and keeps it available
    /// for its configured buffer.time window after completion.
    pub fn matches(&self, def: &CommandDef) -> bool {
        if def.tokens.is_empty() || self.frames.is_empty() {
            return false;
        }
        let len = self.frames.len();
        let buffer_window = (def.buffer_time.max(1) as usize).min(len);
        let first_end = len - buffer_window;
        let sequence = def.time.max(1) as usize;
        let step_window = if def.step_time > 0 {
            def.step_time as usize
        } else {
            sequence
        };
        let last = def.tokens.len() - 1;

        for end in (first_end..len).rev() {
            if !token_matches_at(&def.tokens[last], &self.frames, end) {
                continue;
            }
            let min_index = end.saturating_add(1).saturating_sub(sequence);
            let mut last_match = end;
            let mut token_index = last;
            let mut matched = true;
            while token_index > 0 {
                let strict = def.tokens[token_index].starts_with('>');
                if strict {
                    if last_match == 0 {
                        matched = false;
                        break;
                    }
                    let candidate = last_match - 1;
                    if candidate < min_index
                        || last_match - candidate > step_window
                        || !token_matches_at(&def.tokens[token_index - 1], &self.frames, candidate)
                    {
                        matched = false;
                        break;
                    }
                    if token_matches_at(&def.tokens[token_index - 1], &self.frames, candidate) {
                        last_match = candidate;
                        token_index -= 1;
                    } else {
                        matched = false;
                        break;
                    }
                } else {
                    let min_step = last_match.saturating_sub(step_window);
                    let min_candidate = min_index.max(min_step);
                    let mut candidate = last_match;
                    let mut found = None;
                    while candidate > min_candidate {
                        candidate -= 1;
                        if token_matches_at(&def.tokens[token_index - 1], &self.frames, candidate) {
                            found = Some(candidate);
                            break;
                        }
                    }
                    if let Some(candidate) = found {
                        last_match = candidate;
                        token_index -= 1;
                    } else {
                        matched = false;
                        break;
                    }
                }
            }
            if matched {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
[Command]
name = \"recovery\"
command =
time = 1
buffer.time = 1

[Command]
name = \"QCF\"
command = D, DF, F, a
time = 15
";

    #[test]
    fn parses_command_blocks() {
        let cmds = parse_cmd(SAMPLE);
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].name, "recovery");
        assert!(cmds[0].tokens.is_empty());
        assert_eq!(cmds[0].time, 1);
        assert_eq!(cmds[1].name, "QCF");
        assert_eq!(cmds[1].tokens, vec!["D", "DF", "F", "a"]);
        assert_eq!(cmds[1].time, 15);
        assert_eq!(cmds[1].step_time, 15);
        assert_eq!(cmds[1].buffer_time, 1);
    }

    #[test]
    fn expands_repeated_directions_into_release_and_press_steps() {
        let commands = parse_cmd(
            "[Command]\nname = \"double-forward\"\ncommand = F, F\ntime = 15\n",
        );
        assert_eq!(commands[0].tokens, vec!["F", ">~F", ">F"]);
        let mut buffer = CommandBuffer::new(10);
        buffer.push(PadState {
            forward: true,
            ..PadState::default()
        });
        buffer.push(PadState::default());
        buffer.push(PadState {
            forward: true,
            ..PadState::default()
        });
        assert!(buffer.matches(&commands[0]));
    }

    #[test]
    fn parses_repo_common_cmd() {
        let text = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../data/common.cmd"
        ));
        let cmds = parse_cmd(text);
        assert!(cmds.iter().any(|c| c.name == "recovery"));
        let back = cmds.iter().find(|c| c.name == "TagShiftBack").unwrap();
        assert_eq!(back.tokens, vec!["d"]);
    }

    #[test]
    fn command_buffer_matches_a_qcf_motion() {
        let cmds = parse_cmd(SAMPLE);
        let qcf = cmds.iter().find(|c| c.name == "QCF").unwrap();
        let mut buf = CommandBuffer::new(60);
        buf.push(PadState {
            down: true,
            ..PadState::default()
        });
        buf.push(PadState {
            down: true,
            forward: true,
            ..PadState::default()
        });
        buf.push(PadState {
            forward: true,
            ..PadState::default()
        });
        buf.push(PadState {
            forward: true,
            a: true,
            ..PadState::default()
        });
        assert!(buf.matches(qcf));

        // Without the button press the motion does not match.
        let mut buf2 = CommandBuffer::new(60);
        buf2.push(PadState {
            down: true,
            ..PadState::default()
        });
        buf2.push(PadState {
            down: true,
            forward: true,
            ..PadState::default()
        });
        buf2.push(PadState {
            right: true,
            ..PadState::default()
        });
        assert!(!buf2.matches(qcf));
    }

    #[test]
    fn distinguishes_direction_tokens_from_button_tokens() {
        let mut pad = PadState {
            down: true,
            d: false,
            ..PadState::default()
        };
        assert!(token_held("D", &pad));
        assert!(!token_held("d", &pad));
        pad.d = true;
        assert!(token_held("d", &pad));
        assert!(token_held("D", &pad));
    }

    #[test]
    fn supports_dollar_directions_and_simultaneous_button_chords() {
        let pad = PadState {
            down: true,
            forward: true,
            a: true,
            b: true,
            ..PadState::default()
        };
        assert!(token_held("$D", &pad));
        assert!(token_held("DF", &pad));
        assert!(token_held("a+b", &pad));
        assert!(!token_held("a+x", &pad));
    }

    #[test]
    fn keeps_screen_left_right_distinct_from_forward_back() {
        let pad = PadState {
            left: true,
            forward: true,
            ..PadState::default()
        };
        assert!(token_held("L", &pad));
        assert!(token_held("F", &pad));
        assert!(!token_held("B", &pad));
        assert!(!token_held("R", &pad));
    }

    #[test]
    fn exposes_all_six_attack_buttons_and_extra_buttons() {
        let pad = PadState {
            a: true,
            b: true,
            c: true,
            x: true,
            y: true,
            z: true,
            start: true,
            d: true,
            w: true,
            m: true,
            ..PadState::default()
        };
        for token in ["a", "b", "c", "x", "y", "z", "s", "d", "w", "m"] {
            assert!(token_held(token, &pad), "token {token}");
        }
    }

    #[test]
    fn detects_double_tap_forward_and_back() {
        let mut buf = CommandBuffer::new(30);
        buf.push(PadState::default());
        buf.push(PadState {
            forward: true,
            ..PadState::default()
        });
        buf.push(PadState::default());
        buf.push(PadState {
            forward: true,
            ..PadState::default()
        });
        assert!(buf.double_tap_forward(10));
        assert!(!buf.double_tap_back(10));
    }

    #[test]
    fn supports_or_logic_in_a_command_step() {
        let def = CommandDef {
            name: "a-or-b".into(),
            tokens: vec!["a|b".into()],
            time: 5,
            step_time: 0,
            buffer_time: 1,
        };
        let mut buf = CommandBuffer::new(10);
        buf.push(PadState {
            b: true,
            ..PadState::default()
        });
        assert!(buf.matches(&def));
    }

    #[test]
    fn slash_charge_time_requires_sustained_hold() {
        let def = CommandDef {
            name: "hold-three-a".into(),
            tokens: vec!["/3a".into()],
            time: 5,
            step_time: 0,
            buffer_time: 1,
        };
        let mut enough = CommandBuffer::new(10);
        for _ in 0..3 {
            enough.push(PadState {
                a: true,
                ..PadState::default()
            });
        }
        assert!(enough.matches(&def));

        let mut too_short = CommandBuffer::new(10);
        too_short.push(PadState {
            a: true,
            ..PadState::default()
        });
        too_short.push(PadState {
            a: true,
            ..PadState::default()
        });
        assert!(!too_short.matches(&def));
    }

    #[test]
    fn honors_command_buffer_time_after_button_release() {
        let def = CommandDef {
            name: "buffered-a".into(),
            tokens: vec!["a".into()],
            time: 5,
            step_time: 0,
            buffer_time: 2,
        };
        let mut buf = CommandBuffer::new(10);
        buf.push(PadState::default());
        buf.push(PadState {
            a: true,
            ..PadState::default()
        });
        buf.push(PadState::default());
        assert!(buf.matches(&def));
    }

    #[test]
    fn charge_time_requires_the_requested_hold_duration() {
        let def = CommandDef {
            name: "charged-a".into(),
            tokens: vec!["~3a".into()],
            time: 10,
            step_time: 0,
            buffer_time: 1,
        };
        let mut enough = CommandBuffer::new(20);
        for _ in 0..3 {
            enough.push(PadState {
                a: true,
                ..PadState::default()
            });
        }
        enough.push(PadState::default());
        assert!(enough.matches(&def));

        let mut too_short = CommandBuffer::new(20);
        for _ in 0..2 {
            too_short.push(PadState {
                a: true,
                ..PadState::default()
            });
        }
        too_short.push(PadState::default());
        assert!(!too_short.matches(&def));
    }

    #[test]
    fn honors_step_time_between_command_steps() {
        let def = CommandDef {
            name: "timed-qcf".into(),
            tokens: vec!["D".into(), "DF".into(), "F".into(), "a".into()],
            time: 10,
            step_time: 2,
            buffer_time: 1,
        };
        let mut too_slow = CommandBuffer::new(20);
        too_slow.push(PadState {
            down: true,
            ..PadState::default()
        });
        too_slow.push(PadState::default());
        too_slow.push(PadState::default());
        too_slow.push(PadState {
            down: true,
            forward: true,
            ..PadState::default()
        });
        too_slow.push(PadState {
            forward: true,
            ..PadState::default()
        });
        too_slow.push(PadState {
            forward: true,
            a: true,
            ..PadState::default()
        });
        assert!(!too_slow.matches(&def));
    }

    #[test]
    fn strict_step_requires_adjacent_command_frames() {
        let def = CommandDef {
            name: "strict-qcf".into(),
            tokens: vec!["D".into(), ">DF".into(), "F".into(), "a".into()],
            time: 10,
            step_time: 0,
            buffer_time: 1,
        };
        let mut exact = CommandBuffer::new(20);
        exact.push(PadState {
            down: true,
            ..PadState::default()
        });
        exact.push(PadState {
            down: true,
            forward: true,
            ..PadState::default()
        });
        exact.push(PadState {
            forward: true,
            ..PadState::default()
        });
        exact.push(PadState {
            forward: true,
            a: true,
            ..PadState::default()
        });
        assert!(exact.matches(&def));

        let mut with_gap = CommandBuffer::new(20);
        with_gap.push(PadState {
            down: true,
            ..PadState::default()
        });
        with_gap.push(PadState::default());
        with_gap.push(PadState {
            down: true,
            forward: true,
            ..PadState::default()
        });
        with_gap.push(PadState {
            forward: true,
            ..PadState::default()
        });
        with_gap.push(PadState {
            forward: true,
            a: true,
            ..PadState::default()
        });
        assert!(!with_gap.matches(&def));
    }

    #[test]
    fn matches_release_tokens_inside_motion_sequences() {
        let def = CommandDef {
            name: "release-motion".into(),
            tokens: vec!["~D".into(), "DF".into(), "F".into(), "a".into()],
            time: 10,
            step_time: 0,
            buffer_time: 1,
        };
        let mut buf = CommandBuffer::new(20);
        buf.push(PadState {
            down: true,
            ..PadState::default()
        });
        buf.push(PadState::default());
        buf.push(PadState {
            down: true,
            forward: true,
            ..PadState::default()
        });
        buf.push(PadState {
            forward: true,
            ..PadState::default()
        });
        buf.push(PadState {
            forward: true,
            a: true,
            ..PadState::default()
        });
        assert!(buf.matches(&def));
    }

    #[test]
    fn supports_release_and_hold_command_modifiers() {
        let release = CommandDef {
            name: "release".into(),
            tokens: vec!["~D".into()],
            time: 5,
            step_time: 0,
            buffer_time: 1,
        };
        let hold = CommandDef {
            name: "hold".into(),
            tokens: vec!["/a".into()],
            time: 5,
            step_time: 0,
            buffer_time: 1,
        };
        let mut buf = CommandBuffer::new(10);
        buf.push(PadState {
            down: true,
            ..PadState::default()
        });
        buf.push(PadState::default());
        assert!(buf.matches(&release));

        let mut held = CommandBuffer::new(10);
        held.push(PadState {
            a: true,
            ..PadState::default()
        });
        held.push(PadState {
            a: true,
            ..PadState::default()
        });
        assert!(held.matches(&hold));
    }

    #[test]
    fn button_command_is_not_retriggered_while_held() {
        let def = CommandDef {
            name: "a".into(),
            tokens: vec!["a".into()],
            time: 15,
            step_time: 0,
            buffer_time: 1,
        };
        let mut buf = CommandBuffer::new(60);
        buf.push(PadState::default());
        buf.push(PadState {
            a: true,
            ..PadState::default()
        });
        assert!(buf.matches(&def));
        buf.push(PadState {
            a: true,
            ..PadState::default()
        });
        assert!(!buf.matches(&def));
        buf.push(PadState::default());
        buf.push(PadState {
            a: true,
            ..PadState::default()
        });
        assert!(buf.matches(&def));
    }

    #[test]
    fn empty_command_never_matches() {
        let cmds = parse_cmd(SAMPLE);
        let recovery = cmds.iter().find(|c| c.name == "recovery").unwrap();
        let mut buf = CommandBuffer::new(60);
        buf.push(PadState {
            a: true,
            ..PadState::default()
        });
        assert!(!buf.matches(recovery));
    }
}
