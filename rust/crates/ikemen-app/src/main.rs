//! Playable test window: the simulation drawn on the software canvas and
//! presented through Direct3D 11.
#![cfg_attr(not(windows), allow(dead_code))]

mod game;
#[cfg(windows)]
mod win;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let game = game::Game::new(&args)?;
    #[cfg(windows)]
    return win::run(game).map_err(|e| e.to_string());
    #[cfg(not(windows))]
    {
        let _ = game;
        Err("the window needs Windows (Direct3D 11)".into())
    }
}
