//! Core primitives shared by the Rust port of Ikemen GO.
//!
//! Everything here is a straight port of helpers from `src/common.go` so that the
//! higher level crates (SFF, AIR, SND, and later the CNS/ZSS VM) parse numbers and
//! rectangles exactly like the Go engine does.

pub mod num;
pub mod rand;
pub mod rect;
pub mod text;

pub use num::{atof, atoi, is_int, is_numeric, I_ERR, I_MAX};
pub use rand::Rng;
pub use rect::normalize_rect;
pub use text::{section_name, split_and_trim};
