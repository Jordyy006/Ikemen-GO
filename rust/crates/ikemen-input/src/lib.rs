//! Input command definitions from M.U.G.E.N `.cmd` files (M6).
//!
//! Parses the `[Command]` blocks (`name`, `command`, `time`, `buffer.time`)
//! used by the command buffer in `src/input.go` (replay-v100). The command
//! buffer matching itself is not ported yet.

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

/// Minimal attack pad state (used by the test window direct control).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PadState {
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
    pub a: bool,
    pub b: bool,
    pub c: bool,
}

/// Returns whether one `.cmd` token is held in `pad`.
///
/// M.U.G.E.N syntax: directions are uppercase (`F`, `B`, `U`, `D`, `DF`, `DB`,
/// `UF`, `UB`) and buttons lowercase (`a`, `b`, `c`, ...); `B` and `b` are
/// therefore distinct. Lowercase `f`/`u`/`d` are accepted as directions too
/// (used by `data/common.cmd`).
pub fn token_held(tok: &str, pad: &PadState) -> bool {
    // Lowercase single letters are buttons; `B` (uppercase) is "back".
    match tok {
        "a" => return pad.a,
        "b" => return pad.b,
        "c" => return pad.c,
        _ => {}
    }
    match tok.to_ascii_uppercase().as_str() {
        "F" => pad.right,
        "B" => pad.left,
        "U" => pad.up,
        "D" => pad.down,
        "DF" => pad.down && pad.right,
        "DB" => pad.down && pad.left,
        "UF" => pad.up && pad.right,
        "UB" => pad.up && pad.left,
        _ => false,
    }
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

    /// Greedy backwards match: the command tokens must appear in order inside
    /// the last `def.time` frames (repeated frames are allowed).
    pub fn matches(&self, def: &CommandDef) -> bool {
        if def.tokens.is_empty() || self.frames.is_empty() {
            return false;
        }
        let len = self.frames.len();
        let window = (def.time.max(1) as usize).min(len);
        let min_fi = len - window;
        let mut fi = len - 1;
        let mut ti = def.tokens.len() - 1;
        loop {
            if token_held(&def.tokens[ti], &self.frames[fi]) {
                if ti == 0 {
                    return true;
                }
                ti -= 1;
            }
            if fi == min_fi {
                return false;
            }
            fi -= 1;
        }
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
            right: true,
            ..PadState::default()
        });
        buf.push(PadState {
            right: true,
            ..PadState::default()
        });
        buf.push(PadState {
            right: true,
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
            right: true,
            ..PadState::default()
        });
        buf2.push(PadState {
            right: true,
            ..PadState::default()
        });
        assert!(!buf2.matches(qcf));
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
