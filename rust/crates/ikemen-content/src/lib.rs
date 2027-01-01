//! Character and stage loading from M.U.G.E.N / Ikemen `.def` files.
//!
//! Replaces the hardcoded demo: a character comes from its `.def`
//! (`[Files] cmd/cns/sff/anim/sound`), a stage from its `.def` (`[StageInfo]`
//! and `[BGdef]` + background layers). Paths are resolved relative to the
//! `.def` file.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use ikemen_air::AnimationTable;
use ikemen_core::atoi;
use ikemen_def::IniDocument;
use ikemen_input::{parse_cmd, CommandDef};
use ikemen_sff::{Sff, SffKind};
use ikemen_snd::Snd;
use ikemen_vm::CnsFile;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ContentError {
    #[error("io: {0}")]
    Io(String),
    #[error("sff: {0}")]
    Sff(String),
    #[error("cns: {0}")]
    Cns(String),
    #[error("snd: {0}")]
    Snd(String),
}

/// M.U.G.E.N content is often Shift-JIS or Latin-1. The syntax is ASCII, so
/// non UTF-8 bytes (names, comments) are kept byte for byte.
fn read_text(path: &Path) -> Result<String, ContentError> {
    let bytes = read_bytes(path)?;
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect());
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, ContentError> {
    fs::read(path).map_err(|e| ContentError::Io(format!("{}: {e}", path.display())))
}

fn unquote(s: &str) -> String {
    s.trim()
        .trim_matches(|ch| ch == '"' || ch == '\'')
        .to_string()
}

/// `[Common] States` from `src/resources/defaultConfig.ini`.
const COMMON_STATES: &[&str] = &[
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

/// Finds the shared `data/` directory of an Ikemen install.
fn find_data_dir(dir: &Path) -> PathBuf {
    let mut cur = Some(dir);
    while let Some(d) = cur {
        let candidate = d.join("data");
        if ["common.const", "common1.cns", "common1.cns.zss"]
            .iter()
            .any(|marker| candidate.join(marker).exists())
        {
            return candidate;
        }
        cur = d.parent();
    }
    PathBuf::from("data")
}

/// Resolves `[Common] States0..N` from the active config, in Go's sorted-key
/// order (`sys.cfg.Common.States`). Falls back to the default file list.
fn common_states_files(data_dir: &Path) -> Vec<PathBuf> {
    let root = data_dir.parent().unwrap_or_else(|| Path::new("."));
    let fallback = || COMMON_STATES.iter().map(|s| data_dir.join(s)).collect();
    let config = [
        root.join("save/config.ini"),
        PathBuf::from("save/config.ini"),
        root.join("src/resources/defaultConfig.ini"),
        PathBuf::from("src/resources/defaultConfig.ini"),
    ]
    .into_iter()
    .find(|p| p.exists());
    let Some(config) = config else {
        return fallback();
    };
    let Ok(text) = read_text(&config) else {
        return fallback();
    };
    parse_common_states(&text, root, data_dir)
}

/// Resolves configured `[Common] Cmd[0-9]*` files in the same order
/// as the active defaultConfig.ini. The standard common.cmd is the fallback.
fn common_cmd_files(data_dir: &Path) -> Vec<PathBuf> {
    let root = data_dir.parent().unwrap_or_else(|| Path::new("."));
    let config = [
        root.join("save/config.ini"),
        PathBuf::from("save/config.ini"),
        root.join("src/resources/defaultConfig.ini"),
        PathBuf::from("src/resources/defaultConfig.ini"),
    ]
    .into_iter()
    .find(|path| path.exists());
    let Some(config) = config else {
        return vec![data_dir.join("common.cmd")];
    };
    let Ok(text) = read_text(&config) else {
        return vec![data_dir.join("common.cmd")];
    };
    let doc = IniDocument::parse(&text);
    let Some(common) = doc.section("common") else {
        return vec![data_dir.join("common.cmd")];
    };
    let mut entries: Vec<(String, Vec<String>)> = common
        .entries
        .iter()
        .filter(|(key, _)| {
            let key = key.to_ascii_lowercase();
            key == "cmd"
                || (key.starts_with("cmd") && key[3..].bytes().all(|byte| byte.is_ascii_digit()))
        })
        .map(|(key, value)| (key.to_ascii_lowercase(), list(value)))
        .collect();
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let mut paths = Vec::new();
    for (_, files) in entries {
        for file in files {
            let candidate = root.join(&file);
            paths.push(if candidate.exists() {
                candidate
            } else {
                data_dir.join(Path::new(&file).file_name().unwrap_or_default())
            });
        }
    }
    if paths.is_empty() {
        vec![data_dir.join("common.cmd")]
    } else {
        paths
    }
}

#[cfg(test)]
mod common_cmd_tests {
    use super::*;

    #[test]
    fn resolves_common_command_files_in_sorted_config_order() {
        let root = Path::new("game");
        let data = root.join("data");
        let paths = common_cmd_paths_from_text(
            "[Common]\\nCmd2 = data/extra.cmd\\nCmd = data/common.cmd\\n",
            root,
            &data,
        );
        let names: Vec<String> = paths
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["common.cmd", "extra.cmd"]);
    }
}

/// Resolves configured common command paths from config text.
fn common_cmd_paths_from_text(text: &str, root: &Path, data_dir: &Path) -> Vec<PathBuf> {
    let doc = IniDocument::parse(text);
    let Some(common) = doc.section("common") else {
        return vec![data_dir.join("common.cmd")];
    };
    let mut entries: Vec<(String, Vec<String>)> = common
        .entries
        .iter()
        .filter(|(key, _)| {
            let key = key.to_ascii_lowercase();
            key == "cmd"
                || (key.starts_with("cmd") && key[3..].bytes().all(|byte| byte.is_ascii_digit()))
        })
        .map(|(key, value)| (key.to_ascii_lowercase(), list(value)))
        .collect();
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let paths: Vec<PathBuf> = entries
        .into_iter()
        .flat_map(|(_, files)| files)
        .map(|file| {
            let candidate = root.join(&file);
            if candidate.exists() {
                candidate
            } else {
                data_dir.join(Path::new(&file).file_name().unwrap_or_default())
            }
        })
        .collect();
    if paths.is_empty() {
        vec![data_dir.join("common.cmd")]
    } else {
        paths
    }
}

/// Parses `[Common] States[0-9]*` from a config file's text.
pub fn parse_common_states(text: &str, root: &Path, data_dir: &Path) -> Vec<PathBuf> {
    let doc = IniDocument::parse(text);
    let Some(common) = doc.section("common") else {
        return COMMON_STATES.iter().map(|s| data_dir.join(s)).collect();
    };
    let mut entries: Vec<(String, Vec<String>)> = common
        .entries
        .iter()
        .filter(|(k, _)| {
            let kl = k.to_ascii_lowercase();
            kl == "states"
                || (kl.starts_with("states") && kl[6..].bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|(k, v)| (k.to_ascii_lowercase(), list(v)))
        .collect();
    if entries.is_empty() {
        return COMMON_STATES.iter().map(|s| data_dir.join(s)).collect();
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Vec::new();
    for (_, files) in entries {
        for f in files {
            let p = root.join(&f);
            out.push(if p.exists() {
                p
            } else {
                data_dir.join(Path::new(&f).file_name().unwrap_or_default())
            });
        }
    }
    out
}

fn list(s: &str) -> Vec<String> {
    s.split(',')
        .map(unquote)
        .filter(|p| !p.is_empty())
        .collect()
}

fn first(s: &str) -> Option<String> {
    list(s).into_iter().next()
}

/// `[Files]` part of a character `.def`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharDef {
    pub name: String,
    pub display_name: String,
    pub author: String,
    /// `[Info] localcoord`, the character's coordinate space.
    pub localcoord: [i32; 2],
    pub cmd: Vec<String>,
    pub cns: Vec<String>,
    /// State file loaded after the command file, matching Go's compiler order.
    pub stcommon: Vec<String>,
    pub sff: Option<String>,
    pub air: Vec<String>,
    pub snd: Option<String>,
}

impl Default for CharDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            display_name: String::new(),
            author: String::new(),
            localcoord: [320, 240],
            cmd: Vec::new(),
            cns: Vec::new(),
            stcommon: Vec::new(),
            sff: None,
            air: Vec::new(),
            snd: None,
        }
    }
}

impl CharDef {
    pub fn parse(text: &str) -> Self {
        let doc = IniDocument::parse(text);
        let mut def = CharDef::default();
        if let Some(info) = doc.section("info") {
            def.name = unquote(info.get("name").unwrap_or(""));
            def.display_name = unquote(info.get("displayname").unwrap_or(""));
            def.author = unquote(info.get("author").unwrap_or(""));
            if let Some(v) = info.get("localcoord") {
                let mut it = list(v).into_iter().filter_map(|p| p.parse::<i32>().ok());
                if let (Some(x), Some(y)) = (it.next(), it.next()) {
                    if x > 0 && y > 0 {
                        def.localcoord = [x, y];
                    }
                }
            }
        }
        if let Some(files) = doc.section("files") {
            def.cmd = list(files.get("cmd").unwrap_or(""));
            // Go compiles character state files first, then states embedded
            // in the command file, then stcommon, and finally Common.States.
            let keys = ["cns", "st"].map(String::from);
            for key in keys.into_iter().chain((0..10).map(|n| format!("st{n}"))) {
                for file in list(files.get(&key).unwrap_or("")) {
                    def.cns.retain(|f| f != &file);
                    def.cns.push(file);
                }
            }
            def.stcommon = list(files.get("stcommon").unwrap_or(""));
            def.sff = first(
                files
                    .get("sprite")
                    .or_else(|| files.get("sff"))
                    .unwrap_or(""),
            );
            def.air = list(files.get("anim").unwrap_or(""));
            def.snd = first(files.get("sound").unwrap_or(""));
        }
        def
    }
}

/// Loaded character content.
pub struct LoadedChar {
    pub def: CharDef,
    pub sff: Option<Sff>,
    pub anims: AnimationTable,
    pub cns: CnsFile,
    /// Character constants from the CNS (`[Data]`, `[Velocity]`, ...).
    pub constants: std::collections::BTreeMap<String, f32>,
    pub snd: Option<Snd>,
    pub commands: Vec<CommandDef>,
}

impl LoadedChar {
    /// Loads a character from its `.def` path (all files relative to it).
    pub fn load(def_path: &Path) -> Result<Self, ContentError> {
        let text = read_text(def_path)?;
        Self::load_from_text(&text, def_path.parent().unwrap_or_else(|| Path::new(".")))
    }

    /// Loads a character from `.def` text; `dir` is the directory the files
    /// are resolved against.
    pub fn load_from_text(text: &str, dir: &Path) -> Result<Self, ContentError> {
        let def = CharDef::parse(text);
        let data_dir = find_data_dir(dir);
        // Next to the `.def` first, then the shared `data/` directory.
        let resolve =
            |name: &str| resolve_search_file(name, &[dir, Path::new(""), &data_dir], None);

        let mut constants: BTreeMap<String, f32> = BTreeMap::new();
        let const_path = data_dir.join("common.const");
        if let Ok(text) = read_text(&const_path) {
            constants.extend(ikemen_vm::parse_constants(&text));
        }

        let mut zss = ikemen_vm::zss::ZssCompiler::new();
        let mut cns = CnsFile::default();
        let common_states = common_states_files(&data_dir);
        // Pre-register ZSS functions from `[Common] States` so character and
        // common1 scripts can `call` them; their states are appended last,
        // matching Go's compile order and StateDef priority.
        for path in &common_states {
            // Missing optional common-state files are skipped, but a file that
            // exists and fails to compile must not silently disappear.
            if path.exists() {
                let content = read_text(path)?;
                zss.compile_file(&content, &constants)
                    .map_err(|e| ContentError::Cns(format!("{}: {e}", path.display())))?;
            }
        }
        zss.warnings.clear();
        for file in &def.cns {
            let path = resolve(file);
            // Go falls back from `common1.cns` to `common1.cns.zss`.
            let (path, is_zss) = if !path.exists() && file.eq_ignore_ascii_case("common1.cns") {
                let alt = path.with_extension("cns.zss");
                if alt.exists() {
                    (alt, true)
                } else {
                    continue;
                }
            } else {
                (path, file.to_ascii_lowercase().ends_with(".zss"))
            };
            let content = read_text(&path)?;
            constants.extend(ikemen_vm::parse_constants(&content));
            let start = zss.warnings.len();
            if is_zss {
                match zss.compile_file(&content, &constants) {
                    Ok(part) => cns.merge_file(part),
                    Err(e) => return Err(ContentError::Cns(format!("{}: {e}", path.display()))),
                }
            } else {
                let part = CnsFile::parse(&content)
                    .map_err(|e| ContentError::Cns(format!("{}: {e:?}", path.display())))?;
                cns.merge_file(part);
            }
            for w in &zss.warnings[start..] {
                eprintln!("ZSS {}: {w}", path.display());
            }
        }
        // Go compiles state sections embedded in each command file after
        // character CNS/ST files and before stcommon. Command sections are
        // ignored by the CNS parser; only StateDef/State sections are retained.
        for file in &def.cmd {
            let path = resolve(file);
            if !path.exists() {
                continue;
            }
            let content = read_text(&path)?;
            if file.to_ascii_lowercase().ends_with(".zss") {
                let start = zss.warnings.len();
                let part = zss
                    .compile_file(&content, &constants)
                    .map_err(|e| ContentError::Cns(format!("{}: {e}", path.display())))?;
                cns.merge_file(part);
                for warning in &zss.warnings[start..] {
                    eprintln!("ZSS {}: {warning}", path.display());
                }
            } else {
                let part = CnsFile::parse(&content)
                    .map_err(|e| ContentError::Cns(format!("{}: {e:?}", path.display())))?;
                cns.merge_file(part);
            }
        }

        // stcommon is compiled after command-file states, matching Go.
        for file in &def.stcommon {
            let path = resolve(file);
            let (path, is_zss) = if !path.exists() && file.eq_ignore_ascii_case("common1.cns") {
                let alt = path.with_extension("cns.zss");
                if alt.exists() {
                    (alt, true)
                } else {
                    continue;
                }
            } else {
                (path, file.to_ascii_lowercase().ends_with(".zss"))
            };
            if !path.exists() {
                continue;
            }
            let content = read_text(&path)?;
            if is_zss {
                let start = zss.warnings.len();
                let part = zss
                    .compile_file(&content, &constants)
                    .map_err(|e| ContentError::Cns(format!("{}: {e}", path.display())))?;
                cns.merge_file(part);
                for warning in &zss.warnings[start..] {
                    eprintln!("ZSS {}: {warning}", path.display());
                }
            } else {
                let part = CnsFile::parse(&content)
                    .map_err(|e| ContentError::Cns(format!("{}: {e:?}", path.display())))?;
                cns.merge_file(part);
            }
        }

        // `[Common] States` are compiled last, as in `charCompile` (compiler.go).
        for path in &common_states {
            let Ok(content) = read_text(path) else {
                continue;
            };
            let start = zss.warnings.len();
            match zss.compile_file(&content, &constants) {
                Ok(part) => cns.merge_file(part),
                Err(e) => {
                    return Err(ContentError::Cns(format!("{}: {e}", path.display())));
                }
            }
            for w in &zss.warnings[start..] {
                eprintln!("ZSS {}: {w}", path.display());
            }
        }

        let mut air_text = String::new();
        for file in &def.air {
            air_text.push_str(&read_text(&resolve(file))?);
            air_text.push('\n');
        }
        let (anims, _warnings) = AnimationTable::from_text("air", &air_text, false);

        let sff = match &def.sff {
            Some(name) => Some(
                Sff::open(&read_bytes(&resolve(name))?, SffKind::Char)
                    .map_err(|e| ContentError::Sff(e.to_string()))?,
            ),
            None => None,
        };

        let snd = match &def.snd {
            Some(name) => Some(
                Snd::open(&read_bytes(&resolve(name))?)
                    .map_err(|e| ContentError::Snd(e.to_string()))?,
            ),
            None => None,
        };

        let mut commands = Vec::new();
        for file in &def.cmd {
            commands.extend(parse_cmd(&read_text(&resolve(file))?));
        }
        // Common commands (recovery, tag shifts, default command names, etc.)
        // are appended after the character's own command definitions.
        for path in common_cmd_files(&data_dir) {
            if path.exists() {
                commands.extend(parse_cmd(&read_text(&path)?));
            }
        }

        Ok(Self {
            def,
            sff,
            anims,
            cns,
            constants,
            snd,
            commands,
        })
    }
}

/// Runtime entry points declared by a screenpack's system.def.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenpackDef {
    pub system_def: PathBuf,
    pub select_def: PathBuf,
    pub fight_def: PathBuf,
    pub characters: Vec<SelectCharEntry>,
    pub stages: Vec<SelectStageEntry>,
}

/// One entry in the screenpack's [Characters] section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectCharEntry {
    pub definition: String,
    pub options: Vec<String>,
}

/// One entry in [ExtraStages] (or [Stages]) of select.def.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectStageEntry {
    pub definition: String,
    pub options: Vec<String>,
}

/// Mirrors Ikemen's SearchFile ordering: file-relative roots first, then
/// the working directory and shared data directory. A default directory is
/// searched under each root unless the path already contains that prefix.
fn resolve_search_file(name: &str, roots: &[&Path], default_dir: Option<&str>) -> PathBuf {
    let normalized = name.trim().replace('\\', "/");
    let path = PathBuf::from(&normalized);

    if path.is_absolute() && path.exists() {
        return path;
    }

    let has_default_prefix = default_dir.is_some_and(|default| {
        normalized
            .to_ascii_lowercase()
            .starts_with(&default.to_ascii_lowercase())
    });

    let mut first_candidate = None;
    for root in roots {
        let candidate = root.join(&path);
        if first_candidate.is_none() {
            first_candidate = Some(candidate.clone());
        }
        if candidate.exists() {
            return candidate;
        }

        if let Some(default) = default_dir.filter(|_| !has_default_prefix) {
            let candidate = root.join(default).join(&path);
            if first_candidate.is_none() {
                first_candidate = Some(candidate.clone());
            }
            if candidate.exists() {
                return candidate;
            }
        }
    }

    if path.exists() {
        return path;
    }
    first_candidate.unwrap_or(path)
}

fn resolve_screenpack_file(motif_dir: &Path, name: &str) -> PathBuf {
    let data_dir = find_data_dir(motif_dir);
    resolve_search_file(name, &[motif_dir, Path::new(""), &data_dir], None)
}

/// Reads the screenpack's own file references; it does not select a built-in
/// motif or stage. All referenced files are resolved relative to system.def,
/// then relative to the game data directory.
impl ScreenpackDef {
    pub fn load(system_def: &Path) -> Result<Self, ContentError> {
        let text = read_text(system_def)?;
        let doc = IniDocument::parse(&text);
        let files = doc.section("files");
        let motif_dir = system_def.parent().unwrap_or_else(|| Path::new("."));
        let select_name = files
            .and_then(|s| s.get("select"))
            .map(unquote)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "select.def".to_string());
        let fight_name = files
            .and_then(|s| s.get("fight"))
            .map(unquote)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "fight.def".to_string());
        let select_def = resolve_screenpack_file(motif_dir, &select_name);
        let fight_def = resolve_screenpack_file(motif_dir, &fight_name);
        let select_text = read_text(&select_def)?;
        let (characters, stages) = parse_select_def(&select_text);
        Ok(Self {
            system_def: system_def.to_path_buf(),
            select_def,
            fight_def,
            characters,
            stages,
        })
    }

    /// Resolves a selected character entry with the same extension and
    /// default `chars/` rules as Ikemen's select.def loader. Special slots and
    /// ZIP packages are not yet loadable by this Rust runtime.
    pub fn character_path(&self, index: usize) -> Option<PathBuf> {
        let entry = self.characters.get(index)?;
        let raw = entry.definition.trim();
        let lower = raw.to_ascii_lowercase();
        if matches!(lower.as_str(), "randomselect" | "dummyslot" | "skipslot")
            || lower.ends_with(".zip")
        {
            return None;
        }

        let mut definition = raw.replace('\\', "/");
        if !definition.to_ascii_lowercase().ends_with(".def") {
            if !definition.contains('/') {
                let basename = Path::new(&definition)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(&definition);
                definition = format!("{definition}/{basename}.def");
            } else {
                definition.push_str(".def");
            }
        }

        let data_dir = find_data_dir(self.select_def.parent().unwrap_or_else(|| Path::new(".")));
        Some(resolve_search_file(
            &definition,
            &[Path::new(""), &data_dir],
            Some("chars/"),
        ))
    }

    /// Resolves and loads a stage using the engine's `stages/` default
    /// directory and shared `data/` search path.
    pub fn load_stage(&self, index: usize) -> Result<Stage, ContentError> {
        let entry = self
            .stages
            .get(index)
            .ok_or_else(|| ContentError::Io(format!("stage index {index} is out of range")))?;
        if entry.definition.to_ascii_lowercase().ends_with(".zip") {
            return Err(ContentError::Io(
                "stage ZIP packages are not supported by the Rust loader yet".into(),
            ));
        }
        let mut definition = entry.definition.replace('\\', "/");
        if !definition.to_ascii_lowercase().ends_with(".def") {
            definition.push_str(".def");
        }
        let data_dir = find_data_dir(self.select_def.parent().unwrap_or_else(|| Path::new(".")));
        let path = resolve_search_file(&definition, &[Path::new(""), &data_dir], Some("stages/"));
        Stage::load(&path)
    }
}

/// Parses ordered character and stage entries without relying on the INI map:
/// select.def uses free-form, comma-separated lines whose order is significant.
pub fn parse_select_def(text: &str) -> (Vec<SelectCharEntry>, Vec<SelectStageEntry>) {
    let mut section = String::new();
    let mut characters = Vec::new();
    let mut stages = Vec::new();
    for raw in text.lines() {
        let line = raw.split(';').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        let target_chars = section == "characters";
        let target_stages = section == "extrastages" || section == "stages";
        if !target_chars && !target_stages {
            continue;
        }
        let mut parts = line.split(',').map(|part| unquote(part.trim()));
        let Some(definition) = parts.next().filter(|part| !part.is_empty()) else {
            continue;
        };
        let options = parts.filter(|part| !part.is_empty()).collect();
        if target_chars {
            characters.push(SelectCharEntry {
                definition,
                options,
            });
        } else {
            stages.push(SelectStageEntry {
                definition,
                options,
            });
        }
    }
    (characters, stages)
}

/// One background layer of a stage (`[BG ...]` section).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BgLayer {
    pub name: String,
    pub sprite: Option<(u16, u16)>,
    pub start: [f32; 2],
    pub delta: [f32; 2],
    pub tile: [bool; 2],
    pub layer_no: i32,
}

/// Loaded stage content.
pub struct Stage {
    pub name: String,
    pub author: String,
    /// Coordinate space declared by [StageInfo] localcoord.
    pub localcoord: [i32; 2],
    /// Player 1 and player 2 start coordinates from [PlayerInfo].
    pub player_start: [[i32; 2]; 2],
    /// Player 1 and player 2 initial facing directions.
    pub player_facing: [i32; 2],
    pub sff: Option<Sff>,
    pub layers: Vec<BgLayer>,
}

impl Default for Stage {
    fn default() -> Self {
        Self {
            name: String::new(),
            author: String::new(),
            localcoord: [320, 240],
            player_start: [[-70, 0], [70, 0]],
            player_facing: [1, -1],
            sff: None,
            layers: Vec::new(),
        }
    }
}

impl Stage {
    /// Loads a stage from its `.def` path.
    pub fn load(def_path: &Path) -> Result<Self, ContentError> {
        let text = read_text(def_path)?;
        let dir = def_path.parent().unwrap_or_else(|| Path::new("."));
        let doc = IniDocument::parse(&text);
        let info = doc.section("info");
        let stageinfo = doc.section("stageinfo");
        let bgdef = doc.section("bgdef");
        let localcoord = stageinfo
            .and_then(|section| section.get("localcoord"))
            .map(list)
            .map(|parts| {
                [
                    parts.first().map(|value| atoi(value)).unwrap_or(320),
                    parts.get(1).map(|value| atoi(value)).unwrap_or(240),
                ]
            })
            .filter(|coord| coord[0] > 0 && coord[1] > 0)
            .unwrap_or([320, 240]);
        // Go expands the built-in -70/+70 defaults into the stage's
        // local coordinate space before reading explicit PlayerInfo overrides.
        let default_start_scale = localcoord[0] as f32 / 320.0;
        let mut player_start = [
            [(-70.0 * default_start_scale) as i32, 0],
            [(70.0 * default_start_scale) as i32, 0],
        ];
        let mut player_facing = [1, -1];
        if let Some(player_info) = doc.section("playerinfo") {
            for index in 0..2 {
                let prefix = format!("p{}", index + 1);
                if let Some(value) = player_info.get(&format!("{prefix}startx")) {
                    player_start[index][0] = atoi(value);
                }
                if let Some(value) = player_info.get(&format!("{prefix}starty")) {
                    player_start[index][1] = atoi(value);
                }
                if let Some(value) = player_info.get(&format!("{prefix}facing")) {
                    let facing = atoi(value);
                    if facing != 0 {
                        player_facing[index] = facing.signum();
                    }
                }
            }
        }
        let name = info
            .and_then(|section| section.get("displayname").or_else(|| section.get("name")))
            .or_else(|| stageinfo.and_then(|section| section.get("name")))
            .map(unquote)
            .unwrap_or_else(|| {
                def_path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("")
                    .to_string()
            });
        let author = info
            .and_then(|section| section.get("author"))
            .or_else(|| stageinfo.and_then(|section| section.get("author")))
            .map(unquote)
            .unwrap_or_default();
        let spr_name = bgdef
            .and_then(|section| section.get("spr"))
            .map(unquote)
            .filter(|name| !name.is_empty());

        let data_dir = find_data_dir(dir);
        let resolve_stage_file = |name: &str| {
            resolve_search_file(name, &[dir, Path::new(""), &data_dir], Some("stages/"))
        };
        let sff = match spr_name {
            Some(name) => Some(
                Sff::open(&read_bytes(&resolve_stage_file(&name))?, SffKind::Stage)
                    .map_err(|e| ContentError::Sff(e.to_string()))?,
            ),
            None => None,
        };

        // Stage backgrounds are declared inline as [BG ...] sections. The
        // [BGDef] section points to the sprite archive, not another .def file.
        let layers_doc = IniDocument::parse(&text);
        let mut layers = Vec::new();
        for block in &layers_doc.blocks {
            if !block.name.starts_with("bg ") {
                continue;
            }
            let s = &block.section;
            let nums = |key: &str| -> Vec<String> { list(s.get(key).unwrap_or("")) };
            let sprite = {
                let parts = nums("spriteno");
                if parts.len() >= 2 {
                    Some((atoi(&parts[0]) as u16, atoi(&parts[1]) as u16))
                } else if parts.len() == 1 {
                    Some((atoi(&parts[0]) as u16, 0))
                } else {
                    None
                }
            };
            let start = {
                let parts = nums("start");
                let x = parts
                    .first()
                    .and_then(|value| value.parse::<f32>().ok())
                    .unwrap_or(0.0);
                let y = parts
                    .get(1)
                    .and_then(|value| value.parse::<f32>().ok())
                    .unwrap_or(0.0);
                [x, y]
            };
            let delta = {
                let parts = nums("delta");
                let x = parts
                    .first()
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(1.0);
                let y = parts
                    .get(1)
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(1.0);
                [x, y]
            };
            layers.push(BgLayer {
                name: block.subname.clone(),
                sprite,
                start,
                delta,
                tile: {
                    let parts = nums("tile");
                    [
                        parts.first().map(|value| atoi(value) != 0).unwrap_or(false),
                        parts.get(1).map(|value| atoi(value) != 0).unwrap_or(false),
                    ]
                },
                layer_no: atoi(s.get("layerno").unwrap_or("0")),
            });
        }

        Ok(Self {
            name,
            author,
            localcoord,
            player_start,
            player_facing,
            sff,
            layers,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_active_common_states_in_sorted_key_order() {
        let root = Path::new("game");
        let data = root.join("data");
        let paths = parse_common_states(
            "[Common]\nStates2 = data/z.zss\nStates0 = data/a.zss, data/b.zss\nOther = x\n",
            root,
            &data,
        );
        let names: Vec<String> = paths
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["a.zss", "b.zss", "z.zss"]);
    }

    #[test]
    fn parses_char_def_files() {
        let def = CharDef::parse(
            "[Info]\nname = \"Kung Fu Man\"\ndisplayname = \"KFM\"\nauthor = \"Elecbyte\"\n\
             [Files]\ncmd = kfm.cmd\ncns = common1.cns, kfm.cns\nstcommon = common1.cns\nsff = kfm.sff\nanim = kfm.air\nsound = kfm.snd\n",
        );
        assert_eq!(def.name, "Kung Fu Man");
        assert_eq!(def.display_name, "KFM");
        assert_eq!(def.author, "Elecbyte");
        assert_eq!(def.cmd, vec!["kfm.cmd"]);
        assert_eq!(def.cns, vec!["common1.cns", "kfm.cns"]);
        assert_eq!(def.stcommon, vec!["common1.cns"]);
        assert_eq!(def.sff.as_deref(), Some("kfm.sff"));
        assert_eq!(def.air, vec!["kfm.air"]);
        assert_eq!(def.snd.as_deref(), Some("kfm.snd"));
    }

    #[test]
    fn parses_bg_layer_fields() {
        let doc = IniDocument::parse(
            "[BG 0]\ntype = normal\nspriteno = 4, 2\nstart = -10, 20\ndelta = 0.5, 1\ntile = 1, 0\nlayerno = 0\n",
        );
        let block = &doc.blocks[0];
        assert!(block.name.starts_with("bg "));
        let s = &block.section;
        assert_eq!(s.get("spriteno"), Some("4, 2"));
        assert_eq!(s.get("delta"), Some("0.5, 1"));
    }
}

#[cfg(test)]
mod real_def_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn finds_data_directory_with_plain_mugen_common1_cns() {
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "ikemen-data-dir-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let character_dir = root.join("chars/kfm");
        fs::create_dir_all(&character_dir).unwrap();
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(root.join("data/common1.cns"), "[Statedef 0]\\n").unwrap();

        assert_eq!(find_data_dir(&character_dir), root.join("data"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_the_keys_real_characters_use() {
        let def = CharDef::parse(
            "[Files]\ncns = kfm.cns\nst = kfm.cns\nst1 = extra.cns\nstcommon = common1.cns\nsprite = kfm.sff\n",
        );
        assert_eq!(def.sff.as_deref(), Some("kfm.sff"));
        assert_eq!(def.cns, vec!["kfm.cns", "extra.cns"]);
        assert_eq!(def.stcommon, vec!["common1.cns"]);
    }

    #[test]
    fn a_missing_common1_does_not_reject_the_character() {
        let dir = std::env::temp_dir();
        assert!(LoadedChar::load_from_text("[Files]\nstcommon = common1.cns\n", &dir).is_ok());
    }

    #[test]
    fn loads_non_utf8_files() {
        let dir = std::env::temp_dir().join(format!("ikemen-latin1-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.cns"), b"; Fr\xe9d\xe9ric\n[Statedef 0]\n").unwrap();
        assert!(LoadedChar::load_from_text("[Files]\ncns = a.cns\n", &dir).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod screenpack_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn select_def_preserves_character_and_stage_order_and_options() {
        let (chars, stages) = parse_select_def(
            "[Characters]\nkfm/kfm.def, stage=stages/dojo.def, order=1\nother.def\n[ExtraStages]\nstages/dojo.def, order=2\n",
        );
        assert_eq!(
            chars
                .iter()
                .map(|e| e.definition.as_str())
                .collect::<Vec<_>>(),
            vec!["kfm/kfm.def", "other.def"]
        );
        assert_eq!(chars[0].options, vec!["stage=stages/dojo.def", "order=1"]);
        assert_eq!(stages[0].definition, "stages/dojo.def");
        assert_eq!(stages[0].options, vec!["order=2"]);
    }

    #[test]
    fn stage_asset_lookup_uses_default_stages_directory() {
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "ikemen-stage-asset-search-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let motif_dir = root.join("motif");
        let data_dir = root.join("data");
        fs::create_dir_all(&motif_dir).unwrap();
        fs::create_dir_all(data_dir.join("stages")).unwrap();
        fs::write(data_dir.join("stages/background.sff"), []).unwrap();

        let path = resolve_search_file(
            "background.sff",
            &[&motif_dir, Path::new(""), &data_dir],
            Some("stages/"),
        );
        assert_eq!(path, data_dir.join("stages/background.sff"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_default_player_starts_scale_with_localcoord() {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ikemen-stage-default-starts-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).unwrap();
        let stage_path = dir.join("wide.def");
        fs::write(
            &stage_path,
            "[Info]\nname = Wide Stage\n[StageInfo]\nlocalcoord = 640, 480\n",
        )
        .unwrap();

        let stage = Stage::load(&stage_path).unwrap();
        assert_eq!(stage.localcoord, [640, 480]);
        assert_eq!(stage.player_start, [[-140, 0], [140, 0]]);
        assert_eq!(stage.player_facing, [1, -1]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn screenpack_uses_paths_declared_by_system_def() {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ikemen-screenpack-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("system.def"),
            "[Files]\nselect = custom/select.def\nfight = custom/fight.def\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("custom")).unwrap();
        fs::create_dir_all(dir.join("data/chars/kfm")).unwrap();
        fs::create_dir_all(dir.join("data/stages")).unwrap();
        fs::write(dir.join("data/common.const"), "").unwrap();
        fs::write(dir.join("data/chars/kfm/kfm.def"), "[Info]\nname = KFM\n").unwrap();
        fs::write(
            dir.join("custom/select.def"),
            "[Characters]\nkfm\nrandomselect\ndummyslot\nskipslot\n[ExtraStages]\nstages/castle\n",
        )
        .unwrap();
        fs::write(dir.join("custom/fight.def"), "[Files]\n").unwrap();
        fs::write(
            dir.join("data/stages/castle.def"),
            "[Info]\nname = Castle\nauthor = Test\n[StageInfo]\nlocalcoord = 640, 480\n[PlayerInfo]\np1startx = -110\np1starty = 5\np1facing = 1\np2startx = 135\np2starty = -3\np2facing = -1\n[BG 0]\ntype = normal\nspriteno = 1, 0\nstart = 12.5, 24.25\ndelta = 0.5, 1\ntile = 1, 0\n",
        )
        .unwrap();

        let screenpack = ScreenpackDef::load(&dir.join("system.def")).unwrap();
        assert_eq!(screenpack.select_def, dir.join("custom/select.def"));
        assert_eq!(screenpack.fight_def, dir.join("custom/fight.def"));
        assert_eq!(screenpack.characters[0].definition, "kfm");
        assert_eq!(
            screenpack.character_path(0),
            Some(dir.join("data/chars/kfm/kfm.def"))
        );
        assert!(screenpack.character_path(1).is_none());
        assert!(screenpack.character_path(2).is_none());
        assert!(screenpack.character_path(3).is_none());
        assert_eq!(screenpack.stages[0].definition, "stages/castle");
        let stage = screenpack.load_stage(0).unwrap();
        assert_eq!(stage.name, "Castle");
        assert_eq!(stage.author, "Test");
        assert_eq!(stage.localcoord, [640, 480]);
        assert_eq!(stage.player_start, [[-110, 5], [135, -3]]);
        assert_eq!(stage.player_facing, [1, -1]);
        assert_eq!(stage.layers.len(), 1);
        assert_eq!(stage.layers[0].sprite, Some((1, 0)));
        assert_eq!(stage.layers[0].start, [12.5, 24.25]);
        assert_eq!(stage.layers[0].tile, [true, false]);
        let _ = fs::remove_dir_all(&dir);
    }
}
