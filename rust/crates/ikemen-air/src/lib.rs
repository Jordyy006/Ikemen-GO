//! M.U.G.E.N / Ikemen AIR animation parser.
//!
//! Ported from `ReadAnimFrame`, `ReadAnimation`, `ReadAction`,
//! `ReadAnimationTable` and `AnimationTable.resolveCopyAction` in
//! `src/anim.go` (replay-v100 branch).

use std::collections::BTreeMap;

pub use ikemen_core::section_name;
use ikemen_core::{atof, atoi, is_numeric};

/// Blend types (`TransType` in `src/image.go`).
pub const TT_NONE: i32 = 0;
pub const TT_ADD: i32 = 1;
pub const TT_SUB: i32 = 2;
pub const TT_SUBADD: i32 = 3;
pub const TT_DEFAULT: i32 = 4;

/// One frame line of an AIR action (`AnimFrame`).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimFrame {
    pub time: i32,
    pub group: i32,
    pub number: i32,
    pub xoffset: i32,
    pub yoffset: i32,
    pub trans_type: i32,
    pub src_alpha: u8,
    pub dst_alpha: u8,
    pub hscale: i8,
    pub vscale: i8,
    pub xscale: f32,
    pub yscale: f32,
    pub angle: f32,
    pub clsn1: Vec<[f32; 4]>,
    pub clsn2: Vec<[f32; 4]>,
}

impl Default for AnimFrame {
    fn default() -> Self {
        Self {
            time: -1,
            group: -1,
            number: 0,
            xoffset: 0,
            yoffset: 0,
            trans_type: TT_NONE,
            src_alpha: 255,
            dst_alpha: 0,
            hscale: 1,
            vscale: 1,
            xscale: 1.0,
            yscale: 1.0,
            angle: 0.0,
            clsn1: Vec::new(),
            clsn2: Vec::new(),
        }
    }
}

/// `ReadAnimFrame`. Returns an error message alongside the parsed frame (if any),
/// because the Go version fills defaults and keeps going after a bad field.
pub fn read_anim_frame(line: &str) -> (Option<AnimFrame>, Option<String>) {
    let bytes = line.as_bytes();
    // Valid lines must start with a number or '-'.
    if bytes.is_empty() || !(bytes[0].is_ascii_digit() || bytes[0] == b'-') {
        return (None, None);
    }

    let raw: Vec<&str> = line.splitn(10, ',').collect();
    let ary: Vec<&str> = raw.iter().map(|s| s.trim()).collect();
    if ary.len() < 5 {
        return (
            None,
            Some("Invalid animation element definition".to_string()),
        );
    }

    let mut err: Option<String> = None;
    let mut af = AnimFrame {
        group: atoi(ary[0]),
        number: atoi(ary[1]),
        xoffset: atoi(ary[2]),
        yoffset: atoi(ary[3]),
        time: atoi(ary[4]),
        ..AnimFrame::default()
    };

    // H and V flip flags.
    if ary.len() >= 6 && !ary[5].is_empty() {
        for ch in ary[5].chars() {
            match ch {
                'H' | 'h' => {
                    af.hscale = -1;
                    af.xoffset *= -1;
                }
                'V' | 'v' => {
                    af.vscale = -1;
                    af.yoffset *= -1;
                }
                other => {
                    err = Some(format!("Invalid animation element flip flag: {other}"));
                }
            }
        }
    }

    // Blend type and alpha.
    if ary.len() >= 7 && !ary[6].is_empty() {
        let mut a_str: &str = ary[6];
        if let Some(pos) = a_str.find(['A', 'S', 'a', 's']) {
            a_str = &a_str[pos..];
        }
        let a = a_str.to_lowercase();
        let ab = a.as_bytes();
        let mut trans_err: Option<String> = None;

        if a == "a1" {
            af.trans_type = TT_ADD;
            af.src_alpha = 255;
            af.dst_alpha = 128;
        } else if a.starts_with("sas") {
            af.trans_type = TT_SUBADD;
            let (src, dst) = parse_alpha_numbers(&a, 3, 255, 255);
            af.src_alpha = src;
            af.dst_alpha = dst;
        } else if a.starts_with("sa") {
            af.trans_type = TT_SUBADD;
            af.src_alpha = 255;
            af.dst_alpha = 255;
            if a.len() > 2 {
                trans_err = Some(format!("Invalid animation element transparency: {a}"));
            }
        } else if a.starts_with("as") {
            af.trans_type = TT_ADD;
            let (src, dst) = parse_alpha_numbers(&a, 2, 255, 0);
            af.src_alpha = src;
            af.dst_alpha = dst;
        } else if a.starts_with("ss") {
            af.trans_type = TT_SUB;
            let (src, dst) = parse_alpha_numbers(&a, 2, 255, 255);
            af.src_alpha = src;
            af.dst_alpha = dst;
        } else if ab.first() == Some(&b'a') {
            af.trans_type = TT_ADD;
            af.src_alpha = 255;
            af.dst_alpha = 255;
            if a.len() > 1 {
                trans_err = Some(format!("Invalid animation element transparency: {a}"));
            }
        } else if ab.first() == Some(&b's') {
            af.trans_type = TT_SUB;
            af.src_alpha = 255;
            af.dst_alpha = 255;
            if a.len() > 1 {
                trans_err = Some(format!("Invalid animation element transparency: {a}"));
            }
        } else {
            trans_err = Some(format!("Invalid animation element transparency: {a}"));
        }
        if trans_err.is_some() {
            err = trans_err;
        }
    }

    // X scale, Y scale and angle. Blank means "no change".
    if ary.len() >= 8 && !ary[7].is_empty() {
        if is_numeric(ary[7]) {
            af.xscale = atof(ary[7]) as f32;
        } else {
            err = Some(format!("Invalid animation element x-scale: {}", ary[7]));
        }
    }
    if ary.len() >= 9 && !ary[8].is_empty() {
        if is_numeric(ary[8]) {
            af.yscale = atof(ary[8]) as f32;
        } else {
            err = Some(format!("Invalid animation element y-scale: {}", ary[8]));
        }
    }
    if ary.len() >= 10 && !ary[9].is_empty() {
        if is_numeric(ary[9]) {
            af.angle = atof(ary[9]) as f32;
        } else {
            err = Some(format!("Invalid animation element angle: {}", ary[9]));
        }
    }

    (Some(af), err)
}

// `def_src` is a parameter in the Go source but always overwritten (even by 0).
fn parse_alpha_numbers(a: &str, start: usize, _def_src: u8, def_dst: u8) -> (u8, u8) {
    let bytes = a.as_bytes();
    let mut dst = def_dst;
    let mut i = start;
    let mut alp: u32 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        alp = alp * 10 + u32::from(bytes[i] - b'0');
        i += 1;
    }
    alp &= 0x3fff;
    if alp > 255 {
        alp = 255;
    }
    let src = alp as u8;
    if i < bytes.len() && bytes[i] == b'd' {
        i += 1;
        if i < bytes.len() && bytes[i].is_ascii_digit() {
            alp = 0;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                alp = alp * 10 + u32::from(bytes[i] - b'0');
                i += 1;
            }
            alp &= 0x3fff;
            if alp > 255 {
                alp = 255;
            }
            dst = alp as u8;
        }
    }
    (src, dst)
}

/// One parsed action (`Animation`).
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub frames: Vec<AnimFrame>,
    pub loopstart: i32,
    pub interpolate_offset: Vec<i32>,
    pub interpolate_scale: Vec<i32>,
    pub interpolate_angle: Vec<i32>,
    pub interpolate_blend: Vec<i32>,
    pub totaltime: i32,
    pub looptime: i32,
    pub prelooptime: i32,
    /// `-1` when the action is not a "Copy Action" stub.
    pub copy_action: i32,
}

impl Default for Animation {
    fn default() -> Self {
        Self {
            frames: Vec::new(),
            loopstart: 0,
            interpolate_offset: Vec::new(),
            interpolate_scale: Vec::new(),
            interpolate_angle: Vec::new(),
            interpolate_blend: Vec::new(),
            totaltime: 0,
            looptime: 0,
            prelooptime: 0,
            copy_action: -1,
        }
    }
}

/// `ReadAnimation`: reads frame lines starting at `*i` until the next section.
fn read_animation(lines: &[String], i: &mut usize) -> (Animation, Option<String>) {
    let mut a = Animation::default();
    let mut ols: i32 = 0;
    let mut err: Option<String> = None;
    let mut clsn1: Vec<[f32; 4]> = Vec::new();
    let mut clsn1d: Vec<[f32; 4]> = Vec::new();
    let mut clsn2: Vec<[f32; 4]> = Vec::new();
    let mut clsn2d: Vec<[f32; 4]> = Vec::new();
    let mut def1 = true;
    let mut def2 = true;

    while *i < lines.len() {
        if !lines[*i].is_empty() && lines[*i].starts_with('[') {
            break;
        }
        let line = lines[*i]
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_lowercase();

        // Copy Action
        if line.as_bytes().starts_with(b"copy action ") {
            let num_str = line[12..].trim();
            let id = num_str.parse::<i32>();
            a.copy_action = match (num_str.is_empty(), id) {
                (false, Ok(v)) => v,
                _ => -1,
            };
            return (a, None);
        }

        let (af, lerr) = read_anim_frame(&line);
        if let Some(e) = lerr {
            err = Some(e);
        }

        if let Some(mut f) = af {
            ols = a.loopstart;
            if def1 {
                clsn1 = clsn1d.clone();
            }
            if def2 {
                clsn2 = clsn2d.clone();
            }
            f.clsn1 = clsn1.clone();
            f.clsn2 = clsn2.clone();
            a.frames.push(f);
            def1 = true;
            def2 = true;
        } else if line.starts_with("loopstart") {
            a.loopstart = a.frames.len() as i32;
        } else if line.starts_with("interpolate offset") {
            a.interpolate_offset.push(a.frames.len() as i32);
        } else if line.starts_with("interpolate scale") {
            a.interpolate_scale.push(a.frames.len() as i32);
        } else if line.starts_with("interpolate angle") {
            a.interpolate_angle.push(a.frames.len() as i32);
        } else if line.starts_with("interpolate blend") {
            a.interpolate_blend.push(a.frames.len() as i32);
        } else if line.len() >= 5 && line.starts_with("clsn") {
            if let Some(ii) = line.find(':') {
                let size = atoi(&line[ii + 1..]);
                if size >= 0 {
                    let cb = line.as_bytes();
                    let clsn_type = cb.get(4).copied().unwrap_or(0);
                    let is_default =
                        line.len() >= 12 && cb.get(5..12) == Some(b"default".as_slice());
                    match clsn_type {
                        b'1' => {
                            clsn1 = vec![[0.0; 4]; size as usize];
                            if is_default {
                                clsn1d = clsn1.clone();
                            }
                            def1 = false;
                            read_clsn_lines(lines, i, size, &mut clsn1);
                        }
                        b'2' => {
                            clsn2 = vec![[0.0; 4]; size as usize];
                            if is_default {
                                clsn2d = clsn2.clone();
                            }
                            def2 = false;
                            read_clsn_lines(lines, i, size, &mut clsn2);
                        }
                        _ => {}
                    }
                }
            }
        }
        *i += 1;
    }

    if a.loopstart >= a.frames.len() as i32 {
        a.loopstart = ols;
    }
    if !a.frames.is_empty() {
        if a.frames[a.frames.len() - 1].time == -1 {
            a.totaltime = -1;
        } else {
            let mut tmp: i32 = 0;
            for (idx, f) in a.frames.iter().enumerate() {
                if f.time == -1 {
                    a.totaltime = 0;
                    a.looptime = -tmp;
                    a.prelooptime = 0;
                }
                a.totaltime += f.time;
                if (idx as i32) < a.loopstart {
                    a.prelooptime += f.time;
                    tmp += f.time;
                } else {
                    a.looptime += f.time;
                }
            }
            if a.totaltime == -1 {
                a.prelooptime = 0;
            }
        }
    }
    (a, err)
}

/// Reads the rectangle lines of a `Clsn1:` / `Clsn2:` block, advancing `*i`
/// exactly like the Go loop does (`*i` ends one line before the next one).
fn read_clsn_lines(lines: &[String], i: &mut usize, size: i32, clsn: &mut [[f32; 4]]) {
    *i += 1;
    let mut n: i32 = 0;
    while n < size && *i < lines.len() {
        let line = lines[*i]
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_lowercase();
        if line.is_empty() {
            *i += 1;
            continue;
        }
        if !line.starts_with("clsn") {
            break;
        }
        let Some(ii) = line.find('=') else {
            break;
        };
        let ary: Vec<&str> = line[ii + 1..].split(',').collect();
        if ary.len() < 4 {
            break;
        }
        let mut l = atoi(ary[0]);
        let mut t = atoi(ary[1]);
        let mut r = atoi(ary[2]);
        let mut b = atoi(ary[3]);
        if l > r {
            std::mem::swap(&mut l, &mut r);
        }
        if t > b {
            std::mem::swap(&mut t, &mut b);
        }
        if let Some(slot) = clsn.get_mut(n as usize) {
            *slot = [l as f32, t as f32, r as f32, b as f32];
        }
        n += 1;
        *i += 1;
    }
    *i = i.saturating_sub(1);
}

/// `ReadAction`: reads a `[Begin Action N]` section and its animation.
fn read_action(
    lines: &[String],
    i: &mut usize,
) -> (Option<i32>, Option<Animation>, Option<String>) {
    let mut name = String::new();
    let mut subname = String::new();
    while *i < lines.len() {
        let (n, s) = section_name(&lines[*i]);
        name = n;
        subname = s;
        if !name.is_empty() {
            break;
        }
        *i += 1;
    }
    if name != "begin " {
        return (None, None, None);
    }
    let Some(spi) = subname.find(' ') else {
        return (None, None, None);
    };
    if subname[..=spi].to_lowercase() != "action " {
        return (None, None, None);
    }
    *i += 1;
    let no = atoi(&subname[spi + 1..]);
    let (a, err) = read_animation(lines, i);
    (Some(no), Some(a), err)
}

/// Index of the animation frame displayed at `time`, honoring the loop.
pub fn frame_index_at(anim: &Animation, time: i32) -> Option<usize> {
    if anim.frames.is_empty() {
        return None;
    }
    let mut t = time.max(0);
    if anim.totaltime != -1 && anim.looptime > 0 && t >= anim.totaltime {
        t = anim.prelooptime + (t - anim.prelooptime) % anim.looptime;
    }
    let mut acc: i32 = 0;
    for (idx, f) in anim.frames.iter().enumerate() {
        let dur = if f.time < 0 { i32::MAX / 2 } else { f.time };
        if t < acc.saturating_add(dur) {
            return Some(idx);
        }
        acc = acc.saturating_add(dur);
    }
    Some(anim.frames.len() - 1)
}

/// Returns the animation frame displayed at `time` (`animtime`), honoring the
/// loop (`loopstart`/`totaltime`/`looptime`) computed by `read_animation`.
pub fn frame_at(anim: &Animation, time: i32) -> Option<&AnimFrame> {
    frame_index_at(anim, time).map(|idx| &anim.frames[idx])
}

/// A table of actions keyed by action number (`AnimationTable`).
#[derive(Debug, Clone, Default)]
pub struct AnimationTable {
    pub anims: BTreeMap<i32, Animation>,
    pub filename: String,
}

impl AnimationTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses an AIR text (splitting and trimming lines like `SplitAndTrim`).
    /// Returns the table and any warning messages the Go compiler would log.
    pub fn from_text(filename: &str, text: &str, log: bool) -> (Self, Vec<String>) {
        let lines: Vec<String> = text.split('\n').map(|s| s.trim().to_string()).collect();
        Self::from_lines(filename, &lines, log)
    }

    /// Parses already split and trimmed lines. The cursor `i` is left at the end.
    pub fn from_lines(filename: &str, lines: &[String], log: bool) -> (Self, Vec<String>) {
        let mut at = AnimationTable {
            anims: BTreeMap::new(),
            filename: filename.to_string(),
        };
        let mut warnings = Vec::new();
        let mut i = 0usize;
        while at.read_action(lines, &mut i, log, &mut warnings).is_some() {}
        at.resolve_copy_action();
        (at, warnings)
    }

    pub fn get(&self, no: i32) -> Option<&Animation> {
        self.anims.get(&no)
    }

    pub fn len(&self) -> usize {
        self.anims.len()
    }

    pub fn is_empty(&self) -> bool {
        self.anims.is_empty()
    }

    fn read_action(
        &mut self,
        lines: &[String],
        i: &mut usize,
        log: bool,
        warnings: &mut Vec<String>,
    ) -> Option<Animation> {
        while *i < lines.len() {
            let (no, a, err) = read_action(lines, i);
            if log {
                if let Some(e) = err {
                    warnings.push(format!(
                        "WARNING: Action {} in {}: {e}",
                        no.unwrap_or(0),
                        self.filename
                    ));
                }
            }
            let Some(mut a) = a else {
                *i += 1;
                continue;
            };
            let no = no.unwrap_or(0);
            if let Some(existing) = self.anims.get(&no) {
                if log {
                    warnings.push(format!(
                        "WARNING: Duplicate action key in {}: {no} (ignored)",
                        self.filename
                    ));
                }
                return Some(existing.clone());
            }
            // An empty action copies the next action found in the file.
            let mut logged = false;
            while a.frames.is_empty() && *i < lines.len() && a.copy_action < 0 {
                if !logged && log {
                    warnings.push(format!(
                        "WARNING: Action {no} in {} has no valid frames",
                        self.filename
                    ));
                    logged = true;
                }
                if let Some(a2) = self.read_action(lines, i, log, warnings) {
                    a = a2;
                    break;
                }
                *i += 1;
            }
            self.anims.insert(no, a.clone());
            return Some(a);
        }
        None
    }

    /// Duplicates all actions with a "Copy Action" parameter (`resolveCopyAction`).
    fn resolve_copy_action(&mut self) {
        let keys: Vec<i32> = self.anims.keys().copied().collect();
        let mut to_delete: Vec<i32> = Vec::new();
        for no in keys {
            let Some(mut a) = self.anims.get(&no).cloned() else {
                continue;
            };
            for _ in 0..8 {
                if a.copy_action < 0 {
                    break;
                }
                let target_key = a.copy_action;
                let Some(target) = self.anims.get(&target_key) else {
                    break;
                };
                if target_key == no {
                    break;
                }
                if target.copy_action >= 0 {
                    a.copy_action = target.copy_action;
                    continue;
                }
                a = target.clone();
                a.copy_action = -1;
                break;
            }
            if a.copy_action >= 0 {
                to_delete.push(no);
            } else {
                self.anims.insert(no, a);
            }
        }
        for no in to_delete {
            self.anims.remove(&no);
        }
    }
}
