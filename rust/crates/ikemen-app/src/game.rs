use ikemen_air::AnimationTable;
use ikemen_render::Canvas;
use ikemen_sff::{Sff, SffKind};
use ikemen_sim::machine::{Sim, StateTable};
use ikemen_state::CharState;
use ikemen_vm::CnsFile;

pub const WIDTH: u32 = 320;
pub const HEIGHT: u32 = 240;
const GROUND: i32 = 200;
const LIFE: i32 = 1000;

const DEMO_CNS: &str = "[Statedef 0]\ntype = S\nphysics = S\nanim = 0\n\n\
[Statedef 200]\ntype = S\nmovetype = A\nphysics = N\nanim = 200\n\n\
[State 200, hit]\ntype = HitDef\ndamage = 80\ntrigger1 = time = 3\n\n\
[State 200, end]\ntype = ChangeState\nvalue = 0\nctrl = 1\ntrigger1 = time = 20\n";

const DEMO_AIR: &str = "[Begin Action 0]\nClsn2: 1\n Clsn2[0] = -16,-60,16,0\n0,0, 0,0, -1\n\n\
[Begin Action 200]\nClsn2: 1\n Clsn2[0] = -16,-60,16,0\nClsn1: 1\n Clsn1[0] = 10,-50,48,-35\n0,0, 0,0, -1\n\n\
[Begin Action 5000]\nClsn2: 1\n Clsn2[0] = -16,-60,16,0\n0,0, 0,0, -1\n";

#[derive(Default, Clone, Copy)]
pub struct Input {
    pub left: bool,
    pub right: bool,
    pub attack: bool,
    pub reset: bool,
}

pub struct Game {
    sim: Sim,
    sff: Option<Sff>,
    pub canvas: Canvas,
}

impl Game {
    /// Optional arguments: `<file.sff> <file.air> [file.cns]`.
    pub fn new(args: &[String]) -> Result<Self, String> {
        let read = |p: &String| std::fs::read(p).map_err(|e| format!("cannot read {p}: {e}"));
        let text = |p: &String| read(p).map(|b| String::from_utf8_lossy(&b).into_owned());
        let sff = match args.first() {
            Some(p) => Some(Sff::open(&read(p)?, SffKind::Other).map_err(|e| e.to_string())?),
            None => None,
        };
        let air = match args.get(1) {
            Some(p) => text(p)?,
            None => DEMO_AIR.to_string(),
        };
        let cns = match args.get(2) {
            Some(p) => text(p)?,
            None => DEMO_CNS.to_string(),
        };
        let cns = CnsFile::parse(&cns).map_err(|e| format!("cns: {e:?}"))?;
        let table = StateTable::from_cns(&cns).map_err(|e| format!("cns: {e:?}"))?;
        let mut sim = Sim::new(table);
        sim.anims = AnimationTable::from_text("air", &air, false).0;
        for x in [-70.0, 70.0] {
            let ch = CharState {
                life: LIFE,
                pos: [x, 0.0],
                ..CharState::default()
            };
            sim.add_char(ch);
        }
        Ok(Self {
            sim,
            sff,
            canvas: Canvas::new(WIDTH, HEIGHT),
        })
    }

    pub fn tick(&mut self, input: Input) -> Result<(), String> {
        if input.reset {
            self.sim.start_round();
            for (ch, x) in self.sim.chars.iter_mut().zip([-70.0, 70.0]) {
                ch.life = LIFE;
                ch.pos = [x, 0.0];
                ch.vel = [0.0, 0.0];
                ch.ctrl = true;
            }
        }
        if let Some(p1) = self.sim.chars.first_mut() {
            // Temporary direct control until the command system is ported.
            if p1.ctrl && p1.state.no == 0 && p1.hitstun == 0 && !self.sim.round_over {
                // Velocity is relative to the facing direction.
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
        rect(
            c,
            0,
            GROUND,
            WIDTH as i32,
            HEIGHT as i32 - GROUND,
            [60, 50, 40, 255],
        );
        for (i, ch) in self.sim.chars.iter().enumerate() {
            let x = WIDTH as i32 / 2 + (ch.pos[0] - self.sim.camera.x) as i32;
            let y = GROUND + ch.pos[1] as i32;
            let drawn = self.sff.as_ref().is_some_and(|sff| {
                c.draw_anim_frame(
                    sff,
                    &self.sim.anims,
                    ch.anim_no,
                    ch.anim_time,
                    x,
                    y,
                    ch.facing < 0.0,
                )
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
    }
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

    #[test]
    fn walking_up_and_attacking_damages_the_opponent() {
        let mut game = Game::new(&[]).unwrap();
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
        if let Ok(path) = std::env::var("IKEMEN_SHOT") {
            game.canvas.save_png(&path).unwrap();
        }
    }
}
