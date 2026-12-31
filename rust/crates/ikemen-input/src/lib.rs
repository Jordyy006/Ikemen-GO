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
                .map(|t| t.trim().to_lowercase())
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
}
