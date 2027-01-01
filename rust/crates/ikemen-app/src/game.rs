//! Provisional test window: character and stage assets are loaded from `.def`
//! files, while match defaults and the simplified input/render loop remain
//! temporary until the full screenpack runtime is ported.
//!
//! Usage: `ikemen-app <p1.def> <p2.def> [stage.def]`

use std::path::Path;

use ikemen_content::{LoadedChar, ScreenpackDef, Stage};
use ikemen_input::{CommandBuffer, CommandDef, PadState};
use ikemen_render::Canvas;
use ikemen_sff::Sff;
use ikemen_sim::machine::{Sim, StateTable};
use ikemen_state::CharState;

pub const WIDTH: u32 = 320;
pub const HEIGHT: u32 = 240;
const GROUND: i32 = 200;
const LIFE: i32 = 1000;

#[derive(Default, Clone, Copy)]
pub struct Input {
    pub left: bool,
    pub right: bool,
    pub attack: bool,
    pub reset: bool,
}

pub struct Game {
    sim: Sim,
    sffs: Vec<Option<Sff>>,
    stage: Option<Stage>,
    spawn_positions: [[f32; 2]; 2],
    spawn_facing: [f32; 2],
    commands: Vec<CommandDef>,
    command_buffer: CommandBuffer,
    pub canvas: Canvas,
}

impl Game {
    /// Arguments: `<p1.def> <p2.def> [stage.def]`.
    pub fn new(args: &[String]) -> Result<Self, String> {
        if args.len() < 2 {
            return Err("usage: ikemen-app <p1.def> <p2.def> [stage.def]".into());
        }
        let p1 = LoadedChar::load(Path::new(&args[0])).map_err(|e| e.to_string())?;
        let p2 = LoadedChar::load(Path::new(&args[1])).map_err(|e| e.to_string())?;
        let stage = match args.get(2) {
            Some(p) => Some(Stage::load(Path::new(p)).map_err(|e| e.to_string())?),
            None => None,
        };
        Self::from_loaded(p1, p2, stage)
    }

    /// Starts a match from the screenpack's system.def and ordered select.def entries.
    /// CLI indices are zero-based; stage_index=None leaves the stage unset.
    pub fn from_screenpack(
        system_def: &Path,
        p1_index: usize,
        p2_index: usize,
        stage_index: Option<usize>,
    ) -> Result<Self, String> {
        let screenpack = ScreenpackDef::load(system_def).map_err(|e| e.to_string())?;
        let resolve_character = |index: usize, player: &str| {
            let entry = screenpack
                .characters
                .get(index)
                .ok_or_else(|| format!("{player} character index {index} is out of range"))?;
            screenpack.character_path(index).ok_or_else(|| {
                let name = entry.definition.trim();
                let lower = name.to_ascii_lowercase();
                let reason = if lower.ends_with(".zip") {
                    "ZIP character packages are not supported yet"
                } else if matches!(lower.as_str(), "randomselect" | "dummyslot" | "skipslot") {
                    "this is a screenpack slot, not a directly loadable character"
                } else {
                    "the character definition path could not be resolved"
                };
                format!("{player} slot {index} ({name}) cannot be loaded: {reason}")
            })
        };
        let p1_path = resolve_character(p1_index, "player 1")?;
        let p2_path = resolve_character(p2_index, "player 2")?;
        let p1 = LoadedChar::load(&p1_path).map_err(|e| e.to_string())?;
        let p2 = LoadedChar::load(&p2_path).map_err(|e| e.to_string())?;
        let stage = stage_index
            .map(|index| screenpack.load_stage(index).map_err(|e| e.to_string()))
            .transpose()?;
        Self::from_loaded(p1, p2, stage)
    }

    fn from_loaded(p1: LoadedChar, p2: LoadedChar, stage: Option<Stage>) -> Result<Self, String> {
        let (spawn_positions, spawn_facing) = stage
            .as_ref()
            .map(|stage| {
                let local_scale = WIDTH as f32 / stage.localcoord[0].max(1) as f32;
                (
                    stage.player_start.map(|position| {
                        [
                            position[0] as f32 * local_scale,
                            position[1] as f32 * local_scale,
                        ]
                    }),
                    stage.player_facing.map(|facing| facing as f32),
                )
            })
            .unwrap_or(([[-70.0, 0.0], [70.0, 0.0]], [1.0, -1.0]));
        let mut sim = Sim::new(StateTable::default());
        let mut sffs = Vec::new();
        let mut commands = Vec::new();
        for (i, loaded) in [p1, p2].into_iter().enumerate() {
            if i == 0 {
                commands = loaded.commands.clone();
            }
            let table = StateTable::from_cns(&loaded.cns).map_err(|e| format!("cns: {e:?}"))?;
            let mut ch = CharState {
                life: LIFE,
                pos: spawn_positions[i],
                ..CharState::default()
            };
            ch.constants
                .extend(loaded.constants.iter().map(|(k, v)| (k.clone(), *v)));
            ch.localcoord = [
                loaded.def.localcoord[0] as f32,
                loaded.def.localcoord[1] as f32,
            ];
            ch.facing = spawn_facing[i];
            sim.add_char_with(ch, table, loaded.anims);
            sffs.push(loaded.sff);
        }
        Ok(Self {
            sim,
            sffs,
            stage,
            spawn_positions,
            spawn_facing,
            commands,
            command_buffer: CommandBuffer::new(60),
            canvas: Canvas::new(WIDTH, HEIGHT),
        })
    }

    pub fn tick(&mut self, input: Input) -> Result<(), String> {
        if input.reset {
            self.sim.start_round();
            for (index, ch) in self.sim.chars.iter_mut().enumerate() {
                let position = self
                    .spawn_positions
                    .get(index)
                    .copied()
                    .unwrap_or([0.0, 0.0]);
                let facing = self.spawn_facing.get(index).copied().unwrap_or(1.0);
                ch.life = LIFE;
                ch.pos = position;
                ch.vel = [0.0, 0.0];
                ch.facing = facing;
                ch.ctrl = true;
            }
        }
        // Feed the command buffer with this frame's pad and expose the
        // matching command names to the triggers (`command = "..."`).
        let pad = PadState {
            left: input.left,
            right: input.right,
            up: false,
            down: false,
            a: input.attack,
            b: false,
            c: false,
        };
        self.command_buffer.push(pad);
        let hits: Vec<String> = self
            .commands
            .iter()
            .filter(|c| self.command_buffer.matches(c))
            .map(|c| c.name.clone())
            .collect();
        if let Some(p1) = self.sim.chars.first_mut() {
            p1.commands = hits;
        }
        if let Some(p1) = self.sim.chars.first_mut() {
            // Holding back guards (simplified guard, no command buffer lock).
            p1.guarding = if p1.facing > 0.0 {
                input.left
            } else {
                input.right
            };
            // Temporary direct control until the command system is wired.
            if p1.ctrl && p1.state.no == 0 && p1.hitstun == 0 && !self.sim.round_over {
                let walk = i8::from(input.right) - i8::from(input.left);
                p1.vel[0] = 2.0 * f32::from(walk) * p1.facing;
                if input.attack {
                    p1.vel[0] = 0.0;
                    p1.ctrl = false;
                    p1.pending_state = Some(200);
                }
            }
        }
        let known = self.sim.warnings.len();
        self.sim.tick().map_err(|e| format!("sim: {e:?}"))?;
        if self.sim.warnings.len() > known {
            eprintln!("unported triggers: {:?}", self.sim.warnings);
        }
        Ok(())
    }

    pub fn draw(&mut self) {
        let c = &mut self.canvas;
        c.clear([24, 28, 40, 255]);

        // Draw stage back layers before the fighters. If the stage contains a
        // drawable back layer, do not paint the demo's solid ground over it.
        let has_stage_backdrop = self.stage.as_ref().is_some_and(|stage| {
            stage.sff.as_ref().is_some_and(|sff| {
                stage.layers.iter().any(|layer| {
                    layer.layer_no == 0
                        && layer
                            .sprite
                            .is_some_and(|(group, number)| sff.sprite(group, number).is_some())
                })
            })
        });
        if let Some(stage) = &self.stage {
            draw_stage_layers(c, stage, self.sim.camera.x, 0);
        }

        if !has_stage_backdrop {
            rect(
                c,
                0,
                GROUND,
                WIDTH as i32,
                HEIGHT as i32 - GROUND,
                [60, 50, 40, 255],
            );
        }

        for (i, ch) in self.sim.chars.iter().enumerate() {
            let x = WIDTH as i32 / 2 + (ch.pos[0] - self.sim.camera.x) as i32;
            let y = GROUND + ch.pos[1] as i32;
            let anims = self.sim.char_anims[i].as_ref().unwrap_or(&self.sim.anims);
            let drawn = self.sffs[i].as_ref().is_some_and(|sff| {
                c.draw_anim_frame(sff, anims, ch.anim_no, ch.anim_time, x, y, ch.facing < 0.0)
            });
            if !drawn {
                let body = if ch.hitstun > 0 {
                    [240, 240, 240, 255]
                } else if i == 0 {
                    [70, 140, 230, 255]
                } else {
                    [230, 90, 80, 255]
                };
                rect(c, x - 16, y - 60, 32, 60, body);
                if ch.state.no == 200 {
                    let fist = if ch.facing < 0.0 { x - 48 } else { x + 10 };
                    rect(c, fist, y - 50, 38, 15, body);
                }
            }
            let bar = 130 * ch.life.clamp(0, LIFE) / LIFE;
            let left = if i == 0 { 10 } else { WIDTH as i32 - 140 };
            rect(c, left, 10, 130, 8, [90, 20, 20, 255]);
            rect(c, left, 10, bar, 8, [240, 200, 40, 255]);
        }

        // Entities (Explod / Helper / Projectile) drawn with their owner's SFF/AIR.
        for e in &self.sim.entities {
            let anims = self.sim.char_anims[e.owner]
                .as_ref()
                .unwrap_or(&self.sim.anims);
            if let Some(sff) = self.sffs.get(e.owner).and_then(|s| s.as_ref()) {
                let x = WIDTH as i32 / 2 + (e.pos[0] - self.sim.camera.x) as i32;
                let y = GROUND + e.pos[1] as i32;
                c.draw_anim_frame(sff, anims, e.anim_no, e.anim_time, x, y, false);
            }
        }

        // Foreground stage layers cover fighters and entities, as in MUGEN.
        if let Some(stage) = &self.stage {
            draw_stage_layers(c, stage, self.sim.camera.x, 1);
        }
    }
}

fn draw_stage_layers(c: &mut Canvas, stage: &Stage, camera_x: f32, layer_no: i32) {
    let Some(sff) = &stage.sff else {
        return;
    };
    for layer in &stage.layers {
        if layer.layer_no != layer_no {
            continue;
        }
        if let Some((group, number)) = layer.sprite {
            if let Some(sprite) = sff.sprite(group, number) {
                let x = WIDTH as i32 / 2
                    + (layer.start[0] - camera_x * layer.delta[0]) as i32;
                let y = GROUND + layer.start[1] as i32;
                let xs = tiled_positions(x, sprite.axis_x, sprite.width, layer.tile[0], WIDTH);
                let ys = tiled_positions(y, sprite.axis_y, sprite.height, layer.tile[1], HEIGHT);
                for &draw_x in &xs {
                    for &draw_y in &ys {
                        c.draw_sprite(sff, sprite, draw_x, draw_y, false);
                    }
                }
            }
        }
    }
}

fn tiled_positions(
    anchor: i32,
    axis: i16,
    sprite_size: u16,
    enabled: bool,
    extent: u32,
) -> Vec<i32> {
    let step = i32::from(sprite_size);
    if !enabled || step == 0 {
        return vec![anchor];
    }

    let left = anchor - i32::from(axis);
    let first = (-left).div_euclid(step);
    let last = (extent as i32 - 1 - left).div_euclid(step);
    (first..=last)
        .map(|offset| anchor + offset * step)
        .collect()
}

fn rect(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) {
    for py in y.max(0)..(y + h).min(c.height as i32) {
        for px in x.max(0)..(x + w).min(c.width as i32) {
            let i = (py as usize * c.width as usize + px as usize) * 4;
            c.rgba[i..i + 4].copy_from_slice(&color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const TEST_CNS: &str = "\
[Statedef 0]
type = S
physics = S
anim = 0

[Statedef 200]
type = S
movetype = A
physics = N
anim = 200

[State 200, hit]
type = HitDef
damage = 80
trigger1 = time = 3

[State 200, end]
type = ChangeState
value = 0
ctrl = 1
trigger1 = time = 20
";

    const TEST_AIR: &str = "\
[Begin Action 0]
Clsn2: 1
 Clsn2[0] = -16,-60,16,0
0,0, 0,0, -1

[Begin Action 200]
Clsn2: 1
 Clsn2[0] = -16,-60,16,0
Clsn1: 1
 Clsn1[0] = 10,-50,48,-35
0,0, 0,0, -1

[Begin Action 5000]
Clsn2: 1
 Clsn2[0] = -16,-60,16,0
0,0, 0,0, -1
";

    fn write_char(dir: &Path, name: &str) -> String {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(format!("{name}.cns")), TEST_CNS).unwrap();
        fs::write(dir.join(format!("{name}.air")), TEST_AIR).unwrap();
        let def =
            format!("[Info]\nname = \"{name}\"\n[Files]\ncns = {name}.cns\nanim = {name}.air\n");
        let def_path = dir.join(format!("{name}.def"));
        fs::write(&def_path, def).unwrap();
        def_path.to_string_lossy().into_owned()
    }

    #[test]
    fn characters_are_loaded_from_def_files() {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ikemen-app-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let p1 = write_char(&dir, "p1");
        let p2 = write_char(&dir, "p2");
        let mut game = Game::new(&[p1, p2]).unwrap();
        assert_eq!(game.sim.chars.len(), 2);

        let walk = Input {
            right: true,
            ..Input::default()
        };
        for _ in 0..80 {
            game.tick(walk).unwrap();
        }
        let attack = Input {
            attack: true,
            ..Input::default()
        };
        game.tick(attack).unwrap();
        for _ in 0..6 {
            game.tick(Input::default()).unwrap();
        }
        assert_eq!(game.sim.chars[1].life, LIFE - 80);
        game.draw();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn starts_from_screenpack_character_and_stage_indices() {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ikemen-screenpack-game-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let chars_dir = dir.join("chars");
        let p1 = write_char(&chars_dir, "p1");
        let p2 = write_char(&chars_dir, "p2");
        fs::write(
            dir.join("system.def"),
            "[Files]\nselect = select.def\nfight = fight.def\n",
        )
        .unwrap();
        fs::write(dir.join("fight.def"), "[Files]\n").unwrap();
        fs::create_dir_all(dir.join("data")).unwrap();
        fs::write(dir.join("data/common.const"), "").unwrap();
        fs::create_dir_all(dir.join("data/stages")).unwrap();
        fs::write(
            dir.join("select.def"),
            format!(
                "[Characters]\n{}\n{}\n[ExtraStages]\nstages/test\n",
                p1.replace('\\', "/"),
                p2.replace('\\', "/")
            ),
        )
        .unwrap();
        fs::write(
            dir.join("data/stages/test.def"),
            "[Info]\nname = Screenpack Test\n[StageInfo]\nlocalcoord = 640, 480\n[PlayerInfo]\np1startx = -95\np1starty = 7\np1facing = 1\np2startx = 115\np2starty = -4\np2facing = -1\n",
        )
        .unwrap();

        let mut game = Game::from_screenpack(&dir.join("system.def"), 0, 1, Some(0)).unwrap();
        assert_eq!(game.sim.chars.len(), 2);
        assert_eq!(game.stage.as_ref().unwrap().name, "Screenpack Test");
        assert_eq!(game.sim.chars[0].pos, [-47.5, 3.5]);
        assert_eq!(game.sim.chars[1].pos, [57.5, -2.0]);
        assert_eq!(game.sim.chars[0].facing, 1.0);
        assert_eq!(game.sim.chars[1].facing, -1.0);

        game.sim.chars[0].pos = [500.0, 500.0];
        game.sim.chars[1].pos = [-500.0, -500.0];
        game.tick(Input {
            reset: true,
            ..Input::default()
        })
        .unwrap();
        assert_eq!(game.sim.chars[0].pos, [-95.0, 7.0]);
        assert_eq!(game.sim.chars[1].pos, [115.0, -4.0]);
        let _ = fs::remove_file(p1);
        let _ = fs::remove_file(p2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tiled_positions_repeat_from_sprite_axis_across_viewport() {
        assert_eq!(
            tiled_positions(0, 0, 100, true, 320),
            vec![0, 100, 200, 300]
        );
        assert_eq!(tiled_positions(10, 0, 100, false, 320), vec![10]);
        assert_eq!(
            tiled_positions(0, 10, 100, true, 320),
            vec![0, 100, 200, 300]
        );
    }

    #[test]
    fn refuses_to_start_without_character_defs() {
        assert!(Game::new(&[]).is_err());
    }
}
