//! Character and stage loading from M.U.G.E.N / Ikemen `.def` files.
//!
//! Replaces the hardcoded demo: a character comes from its `.def`
//! (`[Files] cmd/cns/sff/anim/sound`), a stage from its `.def` (`[StageInfo]`
//! and `[BGdef]` + background layers). Paths are resolved relative to the
//! `.def` file.

use std::fs;
use std::path::Path;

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
    s.trim().trim_matches('"').to_string()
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
            // Same keys as the Go engine. Later files override earlier ones:
            // common states first, then `cns`, then `st`, `st0`..`st9`.
            let keys = ["stcommon", "cns", "st"].map(String::from);
            for key in keys.into_iter().chain((0..10).map(|n| format!("st{n}"))) {
                for file in list(files.get(&key).unwrap_or("")) {
                    // ZSS state files are not supported yet.
                    if !file.to_ascii_lowercase().ends_with(".zss") {
                        def.cns.retain(|f| f != &file);
                        def.cns.push(file);
                    }
                }
            }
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
        // Next to the `.def` first, then `data/` (shared files).
        let resolve = |name: &str| {
            let local = dir.join(name);
            let shared = Path::new("data").join(name);
            if !local.exists() && shared.exists() {
                shared
            } else {
                local
            }
        };

        let mut cns_text = String::new();
        for file in &def.cns {
            let path = resolve(file);
            // Ikemen only ships `common1.cns.zss` and ZSS is not ported, so a
            // missing shared file must not reject the character.
            if !path.exists() && file.eq_ignore_ascii_case("common1.cns") {
                continue;
            }
            let content = read_text(&path)?;
            cns_text.push_str(&content);
            cns_text.push('\n');
        }
        let cns = CnsFile::parse(&cns_text)
            .map_err(|e| ContentError::Cns(format!("{}: {e:?}", def.cns.join(", "))))?;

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

        Ok(Self {
            def,
            sff,
            anims,
            cns,
            constants: ikemen_vm::parse_constants(&cns_text),
            snd,
            commands,
        })
    }
}

/// One background layer of a stage (`[BG ...]` section).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BgLayer {
    pub name: String,
    pub sprite: Option<(u16, u16)>,
    pub start: [i32; 2],
    pub delta: [f32; 2],
    pub tile: bool,
    pub layer_no: i32,
}

/// Loaded stage content.
#[derive(Default)]
pub struct Stage {
    pub name: String,
    pub author: String,
    pub sff: Option<Sff>,
    pub layers: Vec<BgLayer>,
}

impl Stage {
    /// Loads a stage from its `.def` path.
    pub fn load(def_path: &Path) -> Result<Self, ContentError> {
        let text = read_text(def_path)?;
        let dir = def_path.parent().unwrap_or_else(|| Path::new("."));
        let doc = IniDocument::parse(&text);
        let info = doc.section("stageinfo");
        let bgdef = doc.section("bgdef");
        let name = unquote(info.and_then(|s| s.get("name")).unwrap_or(""));
        let author = unquote(info.and_then(|s| s.get("author")).unwrap_or(""));
        let spr_name = bgdef
            .and_then(|s| s.get("spr"))
            .or_else(|| info.and_then(|s| s.get("spr")))
            .map(unquote)
            .filter(|s| !s.is_empty());
        let bg_name = bgdef
            .and_then(|s| s.get("bg"))
            .or_else(|| info.and_then(|s| s.get("bg")))
            .map(unquote)
            .filter(|s| !s.is_empty());

        let sff = match spr_name {
            Some(name) => Some(
                Sff::open(&read_bytes(&dir.join(name))?, SffKind::Stage)
                    .map_err(|e| ContentError::Sff(e.to_string()))?,
            ),
            None => None,
        };

        let layers_text = match bg_name {
            Some(name) => read_text(&dir.join(name))?,
            None => text,
        };
        let layers_doc = IniDocument::parse(&layers_text);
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
                let x = parts.first().map(|v| atoi(v)).unwrap_or(0);
                let y = parts.get(1).map(|v| atoi(v)).unwrap_or(0);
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
                tile: atoi(s.get("tile").unwrap_or("0")) != 0,
                layer_no: atoi(s.get("layerno").unwrap_or("0")),
            });
        }

        Ok(Self {
            name,
            author,
            sff,
            layers,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_char_def_files() {
        let def = CharDef::parse(
            "[Info]\nname = \"Kung Fu Man\"\ndisplayname = \"KFM\"\nauthor = \"Elecbyte\"\n\
             [Files]\ncmd = kfm.cmd\ncns = common1.cns, kfm.cns\nsff = kfm.sff\nanim = kfm.air\nsound = kfm.snd\n",
        );
        assert_eq!(def.name, "Kung Fu Man");
        assert_eq!(def.display_name, "KFM");
        assert_eq!(def.author, "Elecbyte");
        assert_eq!(def.cmd, vec!["kfm.cmd"]);
        assert_eq!(def.cns, vec!["common1.cns", "kfm.cns"]);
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

    #[test]
    fn reads_the_keys_real_characters_use() {
        let def = CharDef::parse(
            "[Files]\ncns = kfm.cns\nst = kfm.cns\nst1 = extra.cns\nstcommon = common1.cns\nsprite = kfm.sff\n",
        );
        assert_eq!(def.sff.as_deref(), Some("kfm.sff"));
        assert_eq!(def.cns, vec!["common1.cns", "kfm.cns", "extra.cns"]);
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
