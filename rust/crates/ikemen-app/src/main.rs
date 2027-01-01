//! Playable test window: the simulation drawn on the software canvas and
//! presented through Direct3D 11.
#![cfg_attr(not(windows), allow(dead_code))]

mod game;
#[cfg(windows)]
mod win;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let game = if args.first().is_some_and(|arg| arg == "--screenpack") {
        if args.len() < 4 || args.len() > 5 {
            return Err(
                "usage: ikemen-app --screenpack <system.def> <p1-index> <p2-index> [stage-index]"
                    .into(),
            );
        }
        let parse_index = |value: &str, label: &str| {
            value
                .parse::<usize>()
                .map_err(|_| format!("{label} must be a non-negative integer"))
        };
        let p1_index = parse_index(&args[2], "p1-index")?;
        let p2_index = parse_index(&args[3], "p2-index")?;
        let stage_index = args
            .get(4)
            .map(|value| parse_index(value, "stage-index"))
            .transpose()?;
        game::Game::from_screenpack(
            std::path::Path::new(&args[1]),
            p1_index,
            p2_index,
            stage_index,
        )?
    } else {
        game::Game::new(&args)?
    };
    #[cfg(windows)]
    return win::run(game).map_err(|e| e.to_string());
    #[cfg(not(windows))]
    {
        let _ = game;
        Err("the window needs Windows (Direct3D 11)".into())
    }
}
