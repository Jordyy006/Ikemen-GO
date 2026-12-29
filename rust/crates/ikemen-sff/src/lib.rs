//! M.U.G.E.N / Ikemen SFF sprite file reader.
//!
//! 1:1 port of the SFF v1 and SFF v2 loading paths of `src/image.go`.
//!
//! ```
//! use ikemen_sff::{Sff, SffKind, SffError};
//!
//! # fn example(data: &[u8]) -> Result<(), SffError> {
//! let sff = Sff::open(data, SffKind::Char)?;
//! if let Some(sprite) = sff.sprite(0, 0) {
//!     let _rgba = sff.sprite_rgba(sprite);
//! }
//! # Ok(())
//! # }
//! ```

mod error;
pub mod pcx;
mod reader;
mod sff;
mod sprite;

pub use error::SffError;
pub use pcx::{decode_pcx_image, PcxImage};
pub use sff::{Sff, SffHeader, SffKind};
pub use sprite::{Pixels, Sprite};

/// SFFv2 sprite format byte values (the negated form of `Sprite::rle` in Go).
pub mod format {
    pub const RAW: u8 = 0;
    pub const RLE8: u8 = 2;
    pub const RLE5: u8 = 3;
    pub const LZ5: u8 = 4;
    pub const PNG8: u8 = 10;
    pub const PNG24: u8 = 11;
    pub const PNG32: u8 = 12;
}
