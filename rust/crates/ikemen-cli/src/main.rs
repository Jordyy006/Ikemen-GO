//! `ikemen-rs` — small inspection tool for the Rust Ikemen port.
//!
//! ```text
//! ikemen-rs sff-info <file.sff>
//! ikemen-rs sff-export <file.sff> <group> <number> <out.png>
//! ikemen-rs air-info <file.air>
//! ikemen-rs snd-info <file.snd>
//! ikemen-rs def-info <file.def>
//! ikemen-rs font-info <file.def|file.fnt> [sff-file]
//! ```

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use ikemen_air::AnimationTable;
use ikemen_content::{LoadedChar, Stage};
use ikemen_def::IniDocument;
use ikemen_font::Fnt;
use ikemen_render::Canvas;
use ikemen_sff::{Sff, SffKind, Sprite};
use ikemen_snd::Snd;
use ikemen_vm::CnsFile;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        eprintln!(
            "usage: ikemen-rs <sff-info|sff-export|air-info|snd-info|def-info|font-info> ..."
        );
        return ExitCode::from(2);
    };
    let result = match cmd {
        "sff-info" => cmd_sff_info(args.get(1)),
        "sff-export" => cmd_sff_export(&args),
        "air-info" => cmd_air_info(args.get(1)),
        "snd-info" => cmd_snd_info(args.get(1)),
        "def-info" => cmd_def_info(args.get(1)),
        "font-info" => cmd_font_info(&args),
        "cns-info" => cmd_cns_info(args.get(1)),
        "render" => cmd_render(&args),
        "char-info" => cmd_char_info(args.get(1)),
        "stage-info" => cmd_stage_info(args.get(1)),
        other => {
            eprintln!("unknown command: {other}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn read_file(path: &str) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))
}

fn cmd_sff_info(path: Option<&String>) -> Result<(), String> {
    let path = path.ok_or("usage: ikemen-rs sff-info <file.sff>")?;
    let data = read_file(path)?;
    let sff = Sff::open(&data, SffKind::Other).map_err(|e| e.to_string())?;
    let v = sff.header.version;
    println!("file: {path}");
    println!("version: {}.{}.{}.{}", v[0], v[1], v[2], v[3]);
    println!("sprites: {}", sff.header.number_of_sprites);
    println!("palettes: {}", sff.header.number_of_palettes);
    println!("palette list: {}", sff.palettes.len());
    println!(
        "first sprite header: {:#x}, first palette header: {:#x}",
        sff.header.first_sprite_header_offset, sff.header.first_palette_header_offset
    );
    for (i, spr) in sff.sprites.iter().enumerate().take(40) {
        println!(
            "  [{i}] {},{}, {spr_w}x{spr_h} axis=({ax},{ay}) fmt={fmt} depth={depth} pixels={px} pal={pal}",
            spr.group,
            spr.number,
            spr_w = spr.width,
            spr_h = spr.height,
            ax = spr.axis_x,
            ay = spr.axis_y,
            fmt = spr.format,
            depth = spr.coldepth,
            px = pixel_kind(spr),
            pal = spr.palette_index,
        );
    }
    if sff.sprites.len() > 40 {
        println!("  ... {} more", sff.sprites.len() - 40);
    }
    Ok(())
}

fn pixel_kind(spr: &Sprite) -> &'static str {
    match spr.pixels {
        ikemen_sff::Pixels::Empty => "empty",
        ikemen_sff::Pixels::Indexed(_) => "indexed",
        ikemen_sff::Pixels::Rgba(_) => "rgba",
    }
}

fn cmd_sff_export(args: &[String]) -> Result<(), String> {
    if args.len() < 5 {
        return Err("usage: ikemen-rs sff-export <file.sff> <group> <number> <out.png>".into());
    }
    let data = read_file(&args[1])?;
    let group: u16 = args[2].parse().map_err(|_| "group must be a u16")?;
    let number: u16 = args[3].parse().map_err(|_| "number must be a u16")?;
    let out = &args[4];
    let sff = Sff::open(&data, SffKind::Other).map_err(|e| e.to_string())?;
    let spr = sff
        .sprite(group, number)
        .ok_or_else(|| format!("sprite {group},{number} not found"))?;
    let rgba = sff
        .sprite_rgba(spr)
        .ok_or_else(|| format!("sprite {group},{number} has no pixels"))?;
    write_png(out, u32::from(spr.width), u32::from(spr.height), &rgba)?;
    println!(
        "exported {group},{number} ({}x{}) -> {out}",
        spr.width, spr.height
    );
    Ok(())
}

fn write_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let file = fs::File::create(path).map_err(|e| format!("cannot create {path}: {e}"))?;
    let writer = std::io::BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder
        .write_header()
        .map_err(|e| format!("png header: {e}"))?;
    png_writer
        .write_image_data(rgba)
        .map_err(|e| format!("png data: {e}"))?;
    Ok(())
}

fn cmd_air_info(path: Option<&String>) -> Result<(), String> {
    let path = path.ok_or("usage: ikemen-rs air-info <file.air>")?;
    let text = fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let (table, warnings) = AnimationTable::from_text(path, &text, true);
    println!("file: {path}");
    println!("actions: {}", table.len());
    for (no, anim) in &table.anims {
        println!(
            "  action {no}: {} frames, loopstart {}, total {}, loop {}, preloop {}, copy {}",
            anim.frames.len(),
            anim.loopstart,
            anim.totaltime,
            anim.looptime,
            anim.prelooptime,
            anim.copy_action
        );
    }
    for w in warnings.iter().take(20) {
        println!("  {w}");
    }
    Ok(())
}

fn cmd_snd_info(path: Option<&String>) -> Result<(), String> {
    let path = path.ok_or("usage: ikemen-rs snd-info <file.snd>")?;
    let data = read_file(path)?;
    let snd = Snd::open(&data).map_err(|e| e.to_string())?;
    println!("file: {path}");
    println!("version: {}.{}", snd.version, snd.version2);
    println!("sounds: {}", snd.sounds.len());
    for sound in snd.sounds.iter().take(40) {
        println!(
            "  {},{}: {} bytes",
            sound.group,
            sound.number,
            sound.data.len()
        );
    }
    if snd.sounds.len() > 40 {
        println!("  ... {} more", snd.sounds.len() - 40);
    }
    Ok(())
}

fn cmd_char_info(path: Option<&String>) -> Result<(), String> {
    let path = path.ok_or("usage: ikemen-rs char-info <file.def>")?;
    let loaded = LoadedChar::load(Path::new(path)).map_err(|e| e.to_string())?;
    println!("file: {path}");
    println!(
        "name: {} ({}) by {}",
        loaded.def.name, loaded.def.display_name, loaded.def.author
    );
    println!("statedefs: {}", loaded.cns.states.len());
    println!("controllers: {}", loaded.cns.controller_count());
    println!("animations: {}", loaded.anims.len());
    if let Some(sff) = &loaded.sff {
        let v = sff.header.version;
        println!(
            "sprites: {} (SFF {}.{}.{}.{})",
            sff.header.number_of_sprites, v[0], v[1], v[2], v[3]
        );
    }
    println!(
        "sounds: {}",
        loaded.snd.as_ref().map_or(0, |s| s.sounds.len())
    );
    println!("commands: {}", loaded.commands.len());
    Ok(())
}

fn cmd_stage_info(path: Option<&String>) -> Result<(), String> {
    let path = path.ok_or("usage: ikemen-rs stage-info <file.def>")?;
    let stage = Stage::load(Path::new(path)).map_err(|e| e.to_string())?;
    println!("file: {path}");
    println!("name: {} by {}", stage.name, stage.author);
    println!("layers: {}", stage.layers.len());
    if let Some(sff) = &stage.sff {
        println!("sprites: {}", sff.header.number_of_sprites);
    }
    for layer in stage.layers.iter().take(20) {
        println!(
            "  [{}] sprite={:?} start={:?} delta={:?} tile={:?}",
            layer.name, layer.sprite, layer.start, layer.delta, layer.tile
        );
    }
    Ok(())
}

fn cmd_render(args: &[String]) -> Result<(), String> {
    if args.len() < 6 {
        return Err("usage: ikemen-rs render <file.sff> <file.air> <anim> <time> <out.png>".into());
    }
    let sff_data = read_file(&args[1])?;
    let sff = Sff::open(&sff_data, SffKind::Other).map_err(|e| e.to_string())?;
    let air_text =
        fs::read_to_string(&args[2]).map_err(|e| format!("cannot read {}: {e}", args[2]))?;
    let (anims, _warnings) = AnimationTable::from_text(&args[2], &air_text, false);
    let anim: i32 = args[3].parse().map_err(|_| "anim must be an i32")?;
    let time: i32 = args[4].parse().map_err(|_| "time must be an i32")?;
    let out = &args[5];
    let mut canvas = Canvas::new(320, 240);
    canvas.clear([0, 0, 0, 255]);
    let drawn = canvas.draw_anim_frame(&sff, &anims, anim, time, 160, 200, false);
    canvas.save_png(out)?;
    println!("rendered anim {anim} at time {time} (drawn={drawn}) -> {out}");
    Ok(())
}

fn cmd_cns_info(path: Option<&String>) -> Result<(), String> {
    let path = path.ok_or("usage: ikemen-rs cns-info <file.cns>")?;
    let text = fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let file = CnsFile::parse(&text).map_err(|e| e.to_string())?;
    println!("file: {path}");
    println!("statedefs: {}", file.states.len());
    println!("controllers: {}", file.controller_count());
    for entry in &file.states {
        let def = &entry.def;
        println!(
            "  statedef {}: type={:?} movetype={:?} physics={:?} controllers={}",
            def.number,
            def.state_type,
            def.move_type,
            def.physics,
            entry.controllers.len()
        );
        for ctrl in &entry.controllers {
            println!(
                "    [{}] type={} triggers={} persistent={}",
                ctrl.source,
                ctrl.name,
                ctrl.triggers.len(),
                ctrl.persistent
            );
        }
    }
    Ok(())
}

fn cmd_def_info(path: Option<&String>) -> Result<(), String> {
    let path = path.ok_or("usage: ikemen-rs def-info <file.def>")?;
    let text = fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let doc = IniDocument::parse(&text);
    println!("file: {path}");
    println!("sections: {}", doc.blocks.len());
    for block in &doc.blocks {
        println!(
            "  [{}] {} ({} keys)",
            block.name,
            block.subname,
            block.section.entries.len()
        );
    }
    Ok(())
}

fn cmd_font_info(args: &[String]) -> Result<(), String> {
    let path = args
        .get(1)
        .ok_or("usage: ikemen-rs font-info <file.def|file.fnt> [sff-file]")?;
    let data = read_file(path)?;
    let fnt = if data.starts_with(b"ElecbyteFnt\0") {
        Fnt::load_v1(&data).map_err(|e| e.to_string())?
    } else {
        let text = fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
        let sff_data = match args.get(2) {
            Some(sff_path) => Some(read_file(sff_path)?),
            None => {
                let sibling = Path::new(path).with_extension("sff");
                if sibling.exists() {
                    Some(
                        fs::read(&sibling)
                            .map_err(|e| format!("cannot read {}: {e}", sibling.display()))?,
                    )
                } else {
                    None
                }
            }
        };
        Fnt::load_v2(&text, sff_data.as_deref(), 0).map_err(|e| e.to_string())?
    };
    println!("file: {path}");
    println!(
        "type: {} bank: {} size: {}x{} spacing: {},{} colors: {}",
        fnt.def.font_type,
        fnt.def.bank_type,
        fnt.def.size[0],
        fnt.def.size[1],
        fnt.def.spacing[0],
        fnt.def.spacing[1],
        fnt.def.colors
    );
    println!("palette banks: {}", fnt.palettes.len());
    let glyphs: usize = fnt.images.values().map(BTreeMap::len).sum();
    println!("glyphs: {glyphs}");
    for (bank, chars) in &fnt.images {
        println!("  bank {bank}: {} chars", chars.len());
    }
    Ok(())
}
