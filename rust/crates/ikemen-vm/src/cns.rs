//! CNS state file parser: `[Statedef N]` blocks and their `[State N, label]`
//! controllers, ported from `stateCompileCNS`, `stateDef`, `parseSection` and
//! `parseTriggerNumber` in `src/compiler.go` (replay-v100 branch).

use ikemen_core::atoi;
use ikemen_def::IniSection;
use std::collections::HashSet;

use thiserror::Error;

use crate::expr::{parse_expression, Expr, ExprError};

/// State type (`type` in a StateDef).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateType {
    S,
    C,
    A,
    L,
    N,
    U,
}

impl StateType {
    fn parse(data: &str) -> Result<Self, CnsError> {
        if data.is_empty() {
            return Err(CnsError::Message("statetype not specified".into()));
        }
        match data.as_bytes()[0].to_ascii_lowercase() {
            b's' => Ok(Self::S),
            b'c' => Ok(Self::C),
            b'a' => Ok(Self::A),
            b'l' => Ok(Self::L),
            b'u' => Ok(Self::U),
            _ => Err(CnsError::Message(format!("Invalid statetype: {data}"))),
        }
    }
}

/// Move type (`movetype`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveType {
    I,
    A,
    H,
    U,
}

impl MoveType {
    fn parse(data: &str) -> Result<Self, CnsError> {
        if data.is_empty() {
            return Err(CnsError::Message("movetype not specified".into()));
        }
        match data.as_bytes()[0].to_ascii_lowercase() {
            b'i' => Ok(Self::I),
            b'a' => Ok(Self::A),
            b'h' => Ok(Self::H),
            b'u' => Ok(Self::U),
            _ => Err(CnsError::Message(format!("Invalid movetype: {data}"))),
        }
    }
}

/// Physics mode (`physics`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Physics {
    S,
    C,
    A,
    N,
    U,
}

impl Physics {
    fn parse(data: &str) -> Result<Self, CnsError> {
        if data.is_empty() {
            return Err(CnsError::Message("physics not specified".into()));
        }
        match data.as_bytes()[0].to_ascii_lowercase() {
            b's' => Ok(Self::S),
            b'c' => Ok(Self::C),
            b'a' => Ok(Self::A),
            b'n' => Ok(Self::N),
            b'u' => Ok(Self::U),
            _ => Err(CnsError::Message(format!("Invalid physics type: {data}"))),
        }
    }
}

/// One `[Statedef N]` block.
#[derive(Debug, Clone, PartialEq)]
pub struct StateDef {
    pub number: i32,
    pub state_type: Option<StateType>,
    pub move_type: Option<MoveType>,
    pub physics: Option<Physics>,
    /// `anim` expression, if present.
    pub anim: Option<Expr>,
    /// `ctrl` expression, if present.
    pub ctrl: Option<Expr>,
    pub juggle: Option<i32>,
    /// All raw parameters of the block.
    pub params: IniSection,
}

impl StateDef {
    /// Builds a StateDef from its header parameters (CNS or lowered ZSS).
    pub fn from_params(number: i32, params: IniSection) -> Result<Self, CnsError> {
        let state_type = match params.get("type") {
            Some(d) => Some(StateType::parse(d)?),
            None => None,
        };
        let move_type = match params.get("movetype") {
            Some(d) => Some(MoveType::parse(d)?),
            None => None,
        };
        let physics = match params.get("physics") {
            Some(d) => Some(Physics::parse(d)?),
            None => None,
        };
        let anim = parse_opt_expr(params.get("anim"))?;
        let ctrl = parse_opt_expr(params.get("ctrl"))?;
        let juggle = params.get("juggle").map(atoi);
        Ok(Self {
            number,
            state_type,
            move_type,
            physics,
            anim,
            ctrl,
            juggle,
            params,
        })
    }
}

fn parse_opt_expr(data: Option<&str>) -> Result<Option<Expr>, CnsError> {
    match data {
        Some(d) if !d.is_empty() => Ok(Some(parse_expression(d)?)),
        _ => Ok(None),
    }
}

/// One trigger line. `number == 0` means `triggerall`.
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub number: i32,
    pub expr: Expr,
    pub source: String,
}

/// One `[State N, label]` controller block.
#[derive(Debug, Clone, PartialEq)]
pub struct Controller {
    pub name: String,
    pub triggers: Vec<Trigger>,
    pub params: IniSection,
    pub persistent: i32,
    pub ignore_hit_pause: Option<bool>,
    /// Original header text, e.g. `state 200, 1`.
    pub source: String,
}

/// A StateDef and all the controllers that belong to it.
#[derive(Debug, Clone, PartialEq)]
pub struct StateEntry {
    pub def: StateDef,
    pub controllers: Vec<Controller>,
}

/// A parsed `.cns` file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CnsFile {
    pub states: Vec<StateEntry>,
}

/// CNS syntax error.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CnsError {
    #[error("{0}")]
    Message(String),
    #[error("expression error: {0}")]
    Expr(#[from] ExprError),
}

impl CnsFile {
    /// Parses a complete CNS text.
    pub fn parse(text: &str) -> Result<CnsFile, CnsError> {
        let lines: Vec<String> = text.split('\n').map(|s| s.trim().to_string()).collect();
        let mut out = CnsFile::default();
        let mut i = 0usize;

        while i < lines.len() {
            let header = stripped_lower(&lines[i]);
            let Some(number) = parse_statedef_header(&header) else {
                i += 1;
                continue;
            };
            i += 1;
            let pairs = parse_kv_section(&lines, &mut i);
            let params = section_from_pairs(&pairs);
            let def = StateDef::from_params(number, params)?;
            let mut controllers = Vec::new();

            while i < lines.len() {
                let h = stripped_lower(&lines[i]);
                if !h.starts_with('[') {
                    i += 1;
                    continue;
                }
                if !(h.len() >= 7 && h.starts_with("[state ")) {
                    break;
                }
                let source = h[1..h.len() - 1].trim().to_string();
                i += 1;
                let pairs = parse_kv_section(&lines, &mut i);
                controllers.push(build_controller(&source, pairs)?);
            }

            out.states.push(StateEntry { def, controllers });
        }
        Ok(out)
    }

    /// Finds the first StateDef with the given state number.
    pub fn state_def(&self, number: i32) -> Option<&StateDef> {
        self.states
            .iter()
            .map(|s| &s.def)
            .find(|d| d.number == number)
    }

    /// Total number of controllers across all blocks.
    pub fn controller_count(&self) -> usize {
        self.states.iter().map(|s| s.controllers.len()).sum()
    }

    /// Adds one separately compiled state file using Go's CNS precedence.
    /// Duplicate StateDefs inside the incoming file are skipped. Across files,
    /// the first positive state wins, while negative states accumulate
    /// controllers and ignore all StateDef header parameters.
    pub fn merge_file(&mut self, file: CnsFile) {
        let mut seen = HashSet::new();
        for mut incoming in file.states {
            let number = incoming.def.number;
            if !seen.insert(number) {
                continue;
            }

            if number < 0 {
                incoming.def.state_type = None;
                incoming.def.move_type = None;
                incoming.def.physics = None;
                incoming.def.anim = None;
                incoming.def.ctrl = None;
                incoming.def.juggle = None;
                incoming.def.params = IniSection::new();
            }

            if let Some(existing) = self
                .states
                .iter_mut()
                .find(|entry| entry.def.number == number)
            {
                if number < 0 {
                    existing.controllers.extend(incoming.controllers);
                }
                continue;
            }
            self.states.push(incoming);
        }
    }
}

fn stripped_lower(line: &str) -> String {
    line.split(';').next().unwrap_or("").trim().to_lowercase()
}

/// `[Statedef N]` -> N (the header must end with `]`).
fn parse_statedef_header(header: &str) -> Option<i32> {
    let bytes = header.as_bytes();
    if bytes.len() < 11 || bytes[0] != b'[' || !header.ends_with(']') {
        return None;
    }
    if &header[1..10] != "statedef " {
        return None;
    }
    let rest = &header[10..header.len() - 1];
    let token = rest
        .split(|c: char| c == ',' || c.is_whitespace())
        .find(|t| !t.is_empty())?;
    Some(atoi(token))
}

/// Finds '=' outside parentheses (`findTopLevelEqual` in `parseSection`).
fn find_top_level_equal(s: &str) -> Option<usize> {
    let mut uneven = 0i32;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => uneven += 1,
            ')' => {
                if uneven > 0 {
                    uneven -= 1;
                }
            }
            '=' if uneven == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

/// Collects `key = value` pairs until the next `[` header. First key wins,
/// keys are lowercased and comments (`;`) stripped, like `IniSection.Parse`.
fn parse_kv_section(lines: &[String], i: &mut usize) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    while *i < lines.len() {
        if lines[*i].starts_with('[') {
            break;
        }
        let line = lines[*i].split(';').next().unwrap_or("").trim();
        if let Some(eq) = find_top_level_equal(line) {
            if eq > 0 {
                let name = line[..eq].trim().to_lowercase();
                let data = line[eq + 1..].trim().to_string();
                // Duplicates are kept: repeated triggerN lines are ANDed.
                pairs.push((name, data));
            }
        }
        *i += 1;
    }
    pairs
}

/// Builds an `IniSection` with the first occurrence of each key winning.
fn section_from_pairs(pairs: &[(String, String)]) -> IniSection {
    let mut section = IniSection::new();
    for (k, v) in pairs {
        if section.get(k).is_none() {
            section.insert(k, v.clone());
        }
    }
    section
}

/// M.U.G.E.N two-word trigger names (`vel x`, `vel y`, `pos x`, `pos y`) are
/// folded to single identifiers the expression parser accepts.
/// Normalizes MUGEN expression idioms (`vel x` → `velx`,
/// `command = "x"` → `command("x")`, ...) for both triggers and the
/// expression-valued parameters of controllers.
pub fn normalize_expr(src: &str) -> String {
    normalize_trigger_names(src)
}

fn normalize_trigger_names(src: &str) -> String {
    let mut s = src.to_string();
    for (from, to) in [
        ("vel x", "velx"),
        ("vel y", "vely"),
        ("pos x", "posx"),
        ("pos y", "posy"),
        ("pos z", "posz"),
        ("p2dist x", "p2distx"),
        ("p2dist y", "p2disty"),
        ("p2Dist x", "p2distx"),
        ("p2Dist y", "p2disty"),
        ("p2BodyDist x", "p2bodydistx"),
        ("p2BodyDist y", "p2bodydisty"),
        ("p2bodydist x", "p2bodydistx"),
        ("p2bodydist y", "p2bodydisty"),
        ("p2bodydist X", "p2bodydistx"),
        ("p2BodyDist X", "p2bodydistx"),
        ("parentDist x", "parentdistx"),
        ("parentDist y", "parentdisty"),
        ("parentdist x", "parentdistx"),
        ("parentdist y", "parentdisty"),
        ("cameraPos x", "cameraposx"),
        ("cameraPos y", "cameraposy"),
        ("camerapos x", "cameraposx"),
        ("camerapos y", "cameraposy"),
        ("backEdgeBodyDist", "backedgebodydist"),
        ("backEdgeBodydist", "backedgebodydist"),
        ("enemy ,", "1 &&"),
    ] {
        s = s.replace(from, to);
    }
    let s = rewrite_command_compares(&s);
    rewrite_hitdefattr(&s)
}

/// `hitdefattr = S, NA` becomes `hitdefattr("S, NA")` (attributes are not
/// expressions): the rest of the trigger line is taken as the argument.
fn rewrite_hitdefattr(src: &str) -> String {
    let lower = src.to_ascii_lowercase();
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if lower[i..].starts_with("hitdefattr") {
            let prev_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let mut j = i + "hitdefattr".len();
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            if prev_ok && j < bytes.len() && bytes[j] == b'=' {
                j += 1;
                while j < bytes.len() && bytes[j] == b' ' {
                    j += 1;
                }
                let rest = src[j..].trim();
                if !rest.is_empty()
                    && rest
                        .chars()
                        .all(|c| c.is_ascii_alphabetic() || c == ',' || c == ' ')
                {
                    out.push_str("hitdefattr(\"");
                    out.push_str(rest);
                    out.push_str("\")");
                    return out;
                }
            }
        }
        let Some(ch) = src[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// `command = "name"` / `command != "name"` become `command("name")` calls so
/// the evaluator can check the active command names.
fn rewrite_command_compares(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let bytes = src.as_bytes();
    let lower = src.to_ascii_lowercase();
    let lbytes = lower.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if lbytes[i..].starts_with(b"command") {
            let prev_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let mut j = i + 7;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            let mut negated = false;
            if prev_ok && j < bytes.len() && bytes[j] == b'!' {
                negated = true;
                j += 1;
            }
            if prev_ok && j < bytes.len() && bytes[j] == b'=' {
                j += 1;
                while j < bytes.len() && bytes[j] == b' ' {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'"' {
                    if let Some(rel) = src[j + 1..].find('"') {
                        let end = j + 1 + rel;
                        if negated {
                            out.push_str("!command(\"");
                        } else {
                            out.push_str("command(\"");
                        }
                        out.push_str(&src[j + 1..end]);
                        out.push_str("\")");
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        let Some(ch) = src[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Extracts numeric character constants (`[Data]`, `[Size]`, `[Velocity]`,
/// `[Movement]`, `[Constants]`) keyed like the names accepted by `const(...)`
/// in `src/compiler.go` (`velocity.walk.fwd.x`, `movement.yaccel`, ...).
pub fn parse_constants(cns: &str) -> std::collections::BTreeMap<String, f32> {
    let mut out = std::collections::BTreeMap::new();
    let mut section = String::new();
    for raw in cns.lines() {
        let line = raw.split(';').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let nums: Vec<f32> = value
            .split(',')
            .filter_map(|p| p.trim().parse::<f32>().ok())
            .collect();
        let Some(&first) = nums.first() else {
            continue;
        };
        match section.as_str() {
            "constants" => {
                out.insert(key, first);
            }
            "data" => {
                out.insert(format!("data.{key}"), first);
            }
            "velocity" => {
                let base = format!("velocity.{key}");
                if nums.len() >= 2 {
                    out.insert(format!("{base}.x"), nums[0]);
                    out.insert(format!("{base}.y"), nums[1]);
                    if key == "jump.neu" {
                        out.insert("velocity.jump.y".to_string(), nums[1]);
                    }
                } else {
                    out.insert(format!("{base}.x"), first);
                    out.insert(base, first);
                }
            }
            "movement" | "size" => {
                let base = format!("{section}.{key}");
                out.insert(base.clone(), first);
                if nums.len() >= 2 {
                    out.insert(format!("{base}.x"), nums[0]);
                    out.insert(format!("{base}.y"), nums[1]);
                }
                if nums.len() >= 3 {
                    out.insert(format!("{base}.z"), nums[2]);
                }
            }
            _ => {}
        }
    }
    out
}

/// Parses `triggerall` / `triggerN` (`parseTriggerNumber`).
pub fn parse_trigger_number(name: &str) -> Option<(i32, bool)> {
    let suffix = name.strip_prefix("trigger")?;
    if suffix == "all" {
        return Some((0, true));
    }
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = suffix.parse().ok()?;
    if !(1..=65536).contains(&n) {
        return None;
    }
    Some((n as i32, false))
}

fn build_controller(source: &str, pairs: Vec<(String, String)>) -> Result<Controller, CnsError> {
    let mut name = String::new();
    let mut triggers: Vec<Trigger> = Vec::new();
    let mut params = IniSection::new();
    let mut persistent: i32 = 1;
    let mut ignore_hit_pause = None;

    let mut seen_keys: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (key, data) in pairs {
        if key.starts_with("trigger") {
            let Some((number, is_all)) = parse_trigger_number(&key) else {
                return Err(CnsError::Message(format!("Invalid trigger name: {key}")));
            };
            let normalized = normalize_trigger_names(&data);
            // Syntax that is not ported yet must not reject the whole file:
            // the line becomes an unknown identifier, which evaluates to false
            // and is listed in `Sim::warnings`.
            let expr = parse_expression(&normalized)
                .unwrap_or_else(|_| Expr::Ident(format!("unsupported `{data}`")));
            triggers.push(Trigger {
                number: if is_all { 0 } else { number },
                expr,
                source: data,
            });
            continue;
        }
        // Non-trigger keys follow `IniSection.Parse`: first occurrence wins.
        if !seen_keys.insert(key.clone()) {
            continue;
        }
        match key.as_str() {
            "type" => name = data.trim().to_lowercase(),
            "persistent" => {
                let p = atoi(&data);
                persistent = if p > 128 {
                    1
                } else if p != 1 {
                    if p <= 0 {
                        i32::MAX
                    } else {
                        p
                    }
                } else {
                    1
                };
            }
            "ignorehitpause" => ignore_hit_pause = Some(atoi(&data) != 0),
            _ => params.insert(&key, data),
        }
    }
    triggers.sort_by_key(|t| t.number);
    // `trigger1` is mandatory in the Go compiler ("Missing trigger1").
    if !triggers.iter().any(|t| t.number >= 1) {
        return Err(CnsError::Message("Missing trigger1".into()));
    }
    Ok(Controller {
        name,
        triggers,
        params,
        persistent,
        ignore_hit_pause,
        source: source.to_string(),
    })
}

#[cfg(test)]
mod merge_tests {
    use super::{CnsFile, StateType};

    fn parse(source: &str) -> CnsFile {
        CnsFile::parse(source).expect("valid CNS fixture")
    }

    #[test]
    fn duplicate_state_defs_inside_one_file_are_skipped() {
        let mut combined = CnsFile::default();
        combined.merge_file(parse(
            r#"[Statedef 200]
type = S
[State 200, first]
type = Null
trigger1 = 1
[Statedef 200]
type = A
[State 200, duplicate]
type = Null
trigger1 = 1
"#,
        ));

        assert_eq!(combined.states.len(), 1);
        assert_eq!(combined.states[0].def.state_type, Some(StateType::S));
        assert_eq!(combined.states[0].controllers.len(), 1);
    }

    #[test]
    fn negative_states_merge_controllers_across_files_but_ignore_header_params() {
        let mut combined = CnsFile::default();
        combined.merge_file(parse(
            r#"[Statedef -1]
type = A
movetype = A
[State -1, first]
type = Null
trigger1 = 1
"#,
        ));
        combined.merge_file(parse(
            r#"[Statedef -1]
type = C
movetype = H
[State -1, second]
type = Null
trigger1 = 1
"#,
        ));

        assert_eq!(combined.states.len(), 1);
        let state = &combined.states[0];
        assert_eq!(state.def.state_type, None);
        assert_eq!(state.def.move_type, None);
        assert!(state.def.params.entries.is_empty());
        assert_eq!(state.controllers.len(), 2);
    }

    #[test]
    fn positive_states_keep_the_first_definition_across_files() {
        let mut combined = CnsFile::default();
        combined.merge_file(parse(
            r#"[Statedef 200]
type = S
[State 200, first]
type = Null
trigger1 = 1
"#,
        ));
        combined.merge_file(parse(
            r#"[Statedef 200]
type = A
[State 200, second]
type = Null
trigger1 = 1
"#,
        ));

        assert_eq!(combined.states.len(), 1);
        assert_eq!(combined.states[0].def.state_type, Some(StateType::S));
        assert_eq!(combined.states[0].controllers.len(), 1);
    }
}
