//! Provisional test window: character and stage assets are loaded from `.def`
//! files. The provisional window now routes both players through independent
//! M.U.G.E.N command buffers and character states; full screenpack menus and
//! complete engine parity remain future work.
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
    /// Physical keyboard/controller state for P1 and P2.
    pub players: [PadState; 2],
    pub reset: bool,
}

pub struct Game {
    sim: Sim,
    sffs: Vec<Option<Sff>>,
    stage: Option<Stage>,
    spawn_positions: [[f32; 2]; 2],
    spawn_facing: [f32; 2],
    max_life: [i32; 2],
    commands: [Vec<CommandDef>; 2],
    command_buffers: [CommandBuffer; 2],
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
        let mut max_life = [LIFE; 2];
        let mut commands: [Vec<CommandDef>; 2] = [Vec::new(), Vec::new()];
        for (i, loaded) in [p1, p2].into_iter().enumerate() {
            commands[i] = loaded.commands.clone();
            max_life[i] = loaded
                .constants
                .get("data.life")
                .copied()
                .map(|value| value.round() as i32)
                .filter(|value| *value > 0)
                .unwrap_or(LIFE);
            let gravity = loaded
                .constants
                .get("movement.yaccel")
                .copied()
                .filter(|value| *value > 0.0)
                .unwrap_or(0.44);
            let table = StateTable::from_cns(&loaded.cns).map_err(|e| format!("cns: {e:?}"))?;
            let mut ch = CharState {
                life: max_life[i],
                gravity,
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
            max_life,
            commands,
            command_buffers: std::array::from_fn(|_| CommandBuffer::new(60)),
            canvas: Canvas::new(WIDTH, HEIGHT),
        })
    }

    pub fn tick(&mut self, input: Input) -> Result<(), String> {
        if input.reset {
            self.sim.start_round();
            self.command_buffers = std::array::from_fn(|_| CommandBuffer::new(60));
            for (index, ch) in self.sim.chars.iter_mut().enumerate() {
                let position = self
                    .spawn_positions
                    .get(index)
                    .copied()
                    .unwrap_or([0.0, 0.0]);
                let facing = self.spawn_facing.get(index).copied().unwrap_or(1.0);
                ch.life = self.max_life.get(index).copied().unwrap_or(LIFE);
                ch.pos = position;
                ch.vel = [0.0, 0.0];
                ch.facing = facing;
            }
        }
        // Each fighter owns an independent command list and input history.
        // Convert physical left/right into the fighter's forward/back frame
        // before evaluating M.U.G.E.N command tokens.
        for index in 0..self.sim.chars.len().min(2) {
            let physical = input.players[index];
            let facing = self.sim.chars[index].facing;
            let raw_left = if facing >= 0.0 {
                physical.left
            } else {
                physical.right
            };
            let raw_right = if facing >= 0.0 {
                physical.right
            } else {
                physical.left
            };
            let left = physical.left && !physical.right;
            let right = physical.right && !physical.left;
            let up = physical.up && !physical.down;
            let down = physical.down && !physical.up;
            let pad = PadState {
                // Keep screen-relative L/R separate from facing-relative F/B.
                left,
                right,
                back: raw_left && !raw_right,
                forward: raw_right && !raw_left,
                up,
                down,
                ..physical
            };
            self.command_buffers[index].push(pad);
            let mut hits: Vec<String> = self.commands[index]
                .iter()
                .filter(|command| self.command_buffers[index].matches(command))
                .map(|command| command.name.clone())
                .collect();
            if self.command_buffers[index].double_tap_forward(10) {
                hits.push("doubletapfwd".into());
            }
            if self.command_buffers[index].double_tap_back(10) {
                hits.push("doubletapback".into());
            }
            if pad.forward {
                hits.push("holdfwd".into());
            }
            if pad.back {
                hits.push("holdback".into());
            }
            if pad.up {
                hits.push("holdup".into());
            }
            if pad.down {
                hits.push("holddown".into());
            }
            hits.sort();
            hits.dedup();
            let ch = &mut self.sim.chars[index];
            ch.commands = hits;
            ch.guarding = pad.back;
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
                let x = WIDTH as i32 / 2 + (layer.start[0] - camera_x * layer.delta[0]) as i32;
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

    const TEST_CNS: &str = r#"
[Data]
life = 700

[Statedef 0]
type = S
physics = S
anim = 0

[State 0, attack]
type = ChangeState
value = 200
ctrl = 0
trigger1 = command = "a"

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

[Statedef 5000]
type = S
movetype = H
physics = S
anim = 5000
ctrl = 0
"#;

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
        fs::write(
            dir.join(format!("{name}.cmd")),
            "[Command]\nname = \"a\"\ncommand = a\ntime = 15\nbuffer.time = 1\n",
        )
        .unwrap();
        let def = format!(
            "[Info]\nname = \"{name}\"\n[Files]\ncmd = {name}.cmd\ncns = {name}.cns\nanim = {name}.air\n"
        );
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

        game.sim.chars[0].pos = [-20.0, 0.0];
        game.sim.chars[1].pos = [20.0, 0.0];
        game.sim.chars[0].facing = 1.0;
        game.sim.chars[1].facing = -1.0;
        let attack = Input {
            players: [
                PadState {
                    a: true,
                    ..PadState::default()
                },
                PadState::default(),
            ],
            ..Input::default()
        };
        game.tick(attack).unwrap();
        for _ in 0..6 {
            game.tick(Input::default()).unwrap();
        }
        assert_eq!(game.sim.chars[0].life, 700);
        assert_eq!(game.sim.chars[1].life, 620);
        assert_eq!(game.sim.chars[1].state.no, 5000);
        assert!(!game.sim.chars[1].ctrl);
        game.draw();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn p2_uses_its_own_cmd_file_and_input_buffer() {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ikemen-app-p2-input-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let p1 = write_char(&dir, "p1");
        let p2 = write_char(&dir, "p2");
        let mut game = Game::new(&[p1, p2]).unwrap();
        game.sim.chars[0].pos = [-20.0, 0.0];
        game.sim.chars[1].pos = [20.0, 0.0];
        game.sim.chars[0].facing = 1.0;
        game.sim.chars[1].facing = -1.0;

        game.tick(Input {
            players: [
                PadState::default(),
                PadState {
                    a: true,
                    ..PadState::default()
                },
            ],
            ..Input::default()
        })
        .unwrap();

        assert_eq!(game.sim.chars[0].state.no, 0);
        assert_eq!(game.sim.chars[1].state.no, 200);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn p2_forward_is_relative_to_the_opponent_facing_direction() {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ikemen-app-p2-facing-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let p1 = write_char(&dir, "p1");
        let p2 = write_char(&dir, "p2");
        let mut game = Game::new(&[p1, p2]).unwrap();
        game.sim.chars[0].facing = 1.0;
        game.sim.chars[1].facing = -1.0;
        game.tick(Input {
            players: [
                PadState::default(),
                PadState {
                    left: true,
                    ..PadState::default()
                },
            ],
            ..Input::default()
        })
        .unwrap();
        assert!(game.sim.chars[1]
            .commands
            .iter()
            .any(|command| command == "holdfwd"));
        assert!(!game.sim.chars[0]
            .commands
            .iter()
            .any(|command| command == "holdfwd"));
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
        assert_eq!(game.sim.chars[0].pos, [-47.5, 3.5]);
        assert_eq!(game.sim.chars[1].pos, [57.5, -2.0]);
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
