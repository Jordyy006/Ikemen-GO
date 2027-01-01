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
    /// Normalized command tokens, e.g. `["d", "df", "f", "a"]`.
    pub tokens: Vec<String>,
    pub time: i32,
    pub buffer_time: i32,
}

/// Parses the `[Command]` blocks of a `.cmd` file (case-insensitive).
pub fn parse_cmd(text: &str) -> Vec<CommandDef> {
    let doc = IniDocument::parse(text);
    doc.blocks
        .iter()
        .filter(|b| b.name == "command")
        .filter_map(|b| {
            let section = &b.section;
            let name = section.get("name")?.trim().trim_matches('"').to_string();
            let tokens = section
                .get("command")
                .unwrap_or("")
                .split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect();
            Some(CommandDef {
                name,
                tokens,
                time: atoi(section.get("time").unwrap_or("15")),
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
    if let Some(direction) = tok.strip_prefix(char::from(36)) {
        return token_held(direction, pad);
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
        "F" => pad.forward,
        "B" => pad.back,
        "L" => pad.left,
        "R" => pad.right,
        "U" => pad.up,
        "D" => pad.down,
        "DF" => pad.down && pad.forward,
        "DB" => pad.down && pad.back,
        "UF" => pad.up && pad.forward,
        "UB" => pad.up && pad.back,
        "DL" => pad.down && pad.left,
        "DR" => pad.down && pad.right,
        "UL" => pad.up && pad.left,
        "UR" => pad.up && pad.right,
        "N" => !pad.left && !pad.right && !pad.back && !pad.forward && !pad.up && !pad.down,
        _ => false,
    }
}

fn is_button_token(tok: &str) -> bool {
    let token = tok
        .strip_prefix('/')
        .or_else(|| tok.strip_prefix('~'))
        .unwrap_or(tok);
    if token.contains('+') {
        return token.split('+').all(is_button_token);
    }
    matches!(
        token,
        "a" | "b" | "c" | "x" | "y" | "z" | "s" | "d" | "w" | "m"
    )
}

/// Evaluates release (`~`) and held (`/`) modifiers using adjacent frames.
fn token_matches(tok: &str, current: &PadState, previous: Option<&PadState>) -> bool {
    if let Some(inner) = tok.strip_prefix('~') {
        return !token_held(inner, current) && previous.is_some_and(|pad| token_held(inner, pad));
    }
    if let Some(inner) = tok.strip_prefix('/') {
        return token_held(inner, current) && previous.is_some_and(|pad| token_held(inner, pad));
    }
    token_held(tok, current)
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
        let held = |pad: &PadState| if forward { pad.forward } else { pad.back };
        let last = self.frames.len() - 1;
        if !held(&self.frames[last]) || held(&self.frames[last - 1]) {
            return false;
        }
        let first = last.saturating_sub(max_gap.max(1));
        (first..last - 1)
            .rev()
            .any(|index| held(&self.frames[index]) && !held(&self.frames[index.saturating_sub(1)]))
    }

    /// Greedy backwards match: the command tokens must appear in order inside
    /// the last `def.time` frames (repeated frames are allowed).
    pub fn matches(&self, def: &CommandDef) -> bool {
        if def.tokens.is_empty() || self.frames.is_empty() {
            return false;
        }
        let len = self.frames.len();
        let window = (def.time.max(1) as usize).min(len);
        let min_fi = len - window;
        let last = def.tokens.last().expect("non-empty command");
        let previous = len.checked_sub(2).map(|index| &self.frames[index]);
        // A command is not allowed to remain latched from an old direction or
        // button sequence after the final token has been released.
        if !token_matches(last, &self.frames[len - 1], previous) {
            return false;
        }
        if is_button_token(last)
            && !last.starts_with('/')
            && !last.starts_with('~')
            && previous.is_some_and(|pad| token_held(last, pad))
        {
            return false;
        }
        let mut fi = len - 1;
        let mut ti = def.tokens.len() - 1;
        while ti > 0 {
            if fi == min_fi {
                return false;
            }
            let previous = fi.checked_sub(1).map(|index| &self.frames[index]);
            fi -= 1;
            if token_matches(&def.tokens[ti - 1], &self.frames[fi], previous) {
                ti -= 1;
            }
        }
        true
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
command = d, df, f, a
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
        assert_eq!(cmds[1].tokens, vec!["d", "df", "f", "a"]);
        assert_eq!(cmds[1].time, 15);
        assert_eq!(cmds[1].buffer_time, 1);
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
    fn supports_release_and_hold_command_modifiers() {
        let release = CommandDef {
            name: "release".into(),
            tokens: vec!["~D".into()],
            time: 5,
            buffer_time: 1,
        };
        let hold = CommandDef {
            name: "hold".into(),
            tokens: vec!["/a".into()],
            time: 5,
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
) {
        return token_held(direction, pad);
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
        "F" => pad.forward,
        "B" => pad.back,
        "L" => pad.left,
        "R" => pad.right,
        "U" => pad.up,
        "D" => pad.down,
        "DF" => pad.down && pad.forward,
        "DB" => pad.down && pad.back,
        "UF" => pad.up && pad.forward,
        "UB" => pad.up && pad.back,
        "DL" => pad.down && pad.left,
        "DR" => pad.down && pad.right,
        "UL" => pad.up && pad.left,
        "UR" => pad.up && pad.right,
        "N" => !pad.left && !pad.right && !pad.back && !pad.forward && !pad.up && !pad.down,
        _ => false,
    }
}

fn is_button_token(tok: &str) -> bool {
    matches!(
        tok.strip_prefix('/')
            .or_else(|| tok.strip_prefix('~'))
            .unwrap_or(tok),
        "a" | "b" | "c" | "x" | "y" | "z" | "s" | "d" | "w" | "m"
    )
}

/// Evaluates release (`~`) and held (`/`) modifiers using adjacent frames.
fn token_matches(tok: &str, current: &PadState, previous: Option<&PadState>) -> bool {
    if let Some(inner) = tok.strip_prefix('~') {
        return !token_held(inner, current) && previous.is_some_and(|pad| token_held(inner, pad));
    }
    if let Some(inner) = tok.strip_prefix('/') {
        return token_held(inner, current) && previous.is_some_and(|pad| token_held(inner, pad));
    }
    token_held(tok, current)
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
        let held = |pad: &PadState| if forward { pad.forward } else { pad.back };
        let last = self.frames.len() - 1;
        if !held(&self.frames[last]) || held(&self.frames[last - 1]) {
            return false;
        }
        let first = last.saturating_sub(max_gap.max(1));
        (first..last - 1)
            .rev()
            .any(|index| held(&self.frames[index]) && !held(&self.frames[index.saturating_sub(1)]))
    }

    /// Greedy backwards match: the command tokens must appear in order inside
    /// the last `def.time` frames (repeated frames are allowed).
    pub fn matches(&self, def: &CommandDef) -> bool {
        if def.tokens.is_empty() || self.frames.is_empty() {
            return false;
        }
        let len = self.frames.len();
        let window = (def.time.max(1) as usize).min(len);
        let min_fi = len - window;
        let last = def.tokens.last().expect("non-empty command");
        let previous = len.checked_sub(2).map(|index| &self.frames[index]);
        // A command is not allowed to remain latched from an old direction or
        // button sequence after the final token has been released.
        if !token_matches(last, &self.frames[len - 1], previous) {
            return false;
        }
        if is_button_token(last)
            && !last.starts_with('/')
            && !last.starts_with('~')
            && previous.is_some_and(|pad| token_held(last, pad))
        {
            return false;
        }
        let mut fi = len - 1;
        let mut ti = def.tokens.len() - 1;
        while ti > 0 {
            if fi == min_fi {
                return false;
            }
            let previous = fi.checked_sub(1).map(|index| &self.frames[index]);
            fi -= 1;
            if token_matches(&def.tokens[ti - 1], &self.frames[fi], previous) {
                ti -= 1;
            }
        }
        true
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
command = d, df, f, a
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
        assert_eq!(cmds[1].tokens, vec!["d", "df", "f", "a"]);
        assert_eq!(cmds[1].time, 15);
        assert_eq!(cmds[1].buffer_time, 1);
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
    fn supports_release_and_hold_command_modifiers() {
        let release = CommandDef {
            name: "release".into(),
            tokens: vec!["~D".into()],
            time: 5,
            buffer_time: 1,
        };
        let hold = CommandDef {
            name: "hold".into(),
            tokens: vec!["/a".into()],
            time: 5,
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
