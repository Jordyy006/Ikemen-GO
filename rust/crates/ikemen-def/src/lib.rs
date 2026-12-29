//! INI/DEF section parsing primitives from `IniSection` and `ReadIniSection`
//! in `src/common.go` (replay-v100 branch).

use std::collections::HashMap;

use ikemen_core::{atof, atoi, section_name, split_and_trim};

/// One INI section: lowercased key -> trimmed raw value.
/// The first occurrence of a key wins (`IniSection.Parse`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IniSection {
    pub entries: HashMap<String, String>,
}

impl IniSection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries.get(&name.to_lowercase()).map(String::as_str)
    }

    pub fn insert(&mut self, name: &str, value: impl Into<String>) {
        self.entries.insert(name.to_lowercase(), value.into());
    }

    /// `IniSection.Parse`: consumes lines until the next `[` section header.
    /// `*i` is left pointing at that header (or at the end of `lines`).
    pub fn parse(&mut self, lines: &[String], i: &mut usize) {
        while *i < lines.len() {
            if lines[*i].starts_with('[') {
                break;
            }
            let line = lines[*i].split(';').next().unwrap_or("").trim();
            if let Some(ia) = find_delimiter(line) {
                if ia > 0 {
                    let name = line[..ia].to_lowercase();
                    let data = match line.find('=') {
                        Some(eq) => line[eq + 1..].trim().to_string(),
                        None => String::new(),
                    };
                    self.entries.entry(name).or_insert(data);
                }
            }
            *i += 1;
        }
    }

    /// `ReadI32`: reads comma-separated integers into `out`.
    pub fn read_i32(&self, name: &str, out: &mut [i32]) -> bool {
        let Some(str) = self.get(name) else {
            return false;
        };
        if str.is_empty() {
            return false;
        }
        for (i, s) in split_and_trim(str, ",").iter().enumerate() {
            if i >= out.len() {
                break;
            }
            if !s.is_empty() {
                out[i] = atoi(s);
            }
        }
        true
    }

    /// `ReadF32`: reads comma-separated floats into `out`.
    pub fn read_f32(&self, name: &str, out: &mut [f32]) -> bool {
        let Some(str) = self.get(name) else {
            return false;
        };
        if str.is_empty() {
            return false;
        }
        for (i, s) in split_and_trim(str, ",").iter().enumerate() {
            if i >= out.len() {
                break;
            }
            if !s.is_empty() {
                out[i] = atof(s) as f32;
            }
        }
        true
    }

    /// `ReadBool`: non-zero integer means true (e.g. `1`, `-1`).
    pub fn read_bool(&self, name: &str, out: &mut [bool]) -> bool {
        let Some(str) = self.get(name) else {
            return false;
        };
        if str.is_empty() {
            return false;
        }
        for (i, s) in split_and_trim(str, ",").iter().enumerate() {
            if i >= out.len() {
                break;
            }
            if !s.is_empty() {
                out[i] = atoi(s) != 0;
            }
        }
        true
    }
}

/// `strings.IndexAny(line, "= \t")`.
fn find_delimiter(line: &str) -> Option<usize> {
    line.find(['=', ' ', '\t'])
}

/// One section of a parsed document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniBlock {
    pub name: String,
    pub subname: String,
    pub section: IniSection,
}

/// A full `.def` / `.ini` file split into sections.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IniDocument {
    pub blocks: Vec<IniBlock>,
}

impl IniDocument {
    /// Splits lines like `SplitAndTrim(text, "\n")` and parses every section
    /// with `ReadIniSection` + `IniSection.Parse`.
    pub fn parse(text: &str) -> Self {
        let lines: Vec<String> = text.split('\n').map(|s| s.trim().to_string()).collect();
        let mut doc = IniDocument::default();
        let mut i = 0usize;
        while i < lines.len() {
            let mut found: Option<(String, String)> = None;
            while i < lines.len() {
                let (name, subname) = section_name(&lines[i]);
                i += 1;
                if !name.is_empty() {
                    found = Some((name, subname));
                    break;
                }
            }
            let Some((name, subname)) = found else {
                break;
            };
            let mut section = IniSection::new();
            section.parse(&lines, &mut i);
            doc.blocks.push(IniBlock {
                name,
                subname,
                section,
            });
        }
        doc
    }

    /// Returns the first section with the given lowercased name.
    pub fn section(&self, name: &str) -> Option<&IniSection> {
        self.blocks
            .iter()
            .find(|b| b.name == name)
            .map(|b| &b.section)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_respects_comments_and_first_value_wins() {
        let mut is = IniSection::new();
        let lines: Vec<String> = [
            "[Def]",
            "Type = SFF ; comment",
            "size = 10, 20",
            "type = ignored",
            "noequals",
            "[Next]",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        let mut i = 1;
        is.parse(&lines, &mut i);
        assert_eq!(i, 5);
        assert_eq!(is.get("type"), Some("SFF"));
        assert_eq!(is.get("size"), Some("10, 20"));
        assert_eq!(is.get("noequals"), None);
    }

    #[test]
    fn typed_readers_use_atoi_and_atof() {
        let mut is = IniSection::new();
        is.insert("nums", "12abc, -5, x");
        is.insert("floats", "1.5, -2.25");
        is.insert("flags", "1, 0, -1");
        let mut ints = [0i32; 3];
        assert!(is.read_i32("nums", &mut ints));
        assert_eq!(ints, [12, -5, 0]);
        let mut floats = [0f32; 2];
        assert!(is.read_f32("floats", &mut floats));
        assert_eq!(floats, [1.5, -2.25]);
        let mut flags = [false; 3];
        assert!(is.read_bool("flags", &mut flags));
        assert_eq!(flags, [true, false, true]);
        assert!(!is.read_i32("missing", &mut ints));
    }

    #[test]
    fn document_parses_multiple_sections() {
        let text = "; header\n[Def]\ntype = sff\n[Map]\nA 0\nB\n";
        let doc = IniDocument::parse(text);
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(doc.section("def").unwrap().get("type"), Some("sff"));
        assert_eq!(doc.blocks[1].name, "map");
    }
}
