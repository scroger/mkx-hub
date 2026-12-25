//! MK10 match recordings and the `.mkxr` container.
//!
//! Platform-independent: parsing and writing only, no I/O with the game.
#![forbid(unsafe_code)]

pub mod career;
pub mod history;
pub mod match_data;
pub mod mkxr;
pub mod names;
pub mod recording;
pub mod save;

pub use mkxr::{Meta, Mkxr, Player};
pub use recording::{RecInfo, parse_recording};
pub use save::decode_save_file;

mod preflight;
mod replay;
pub use replay::{MAX_FILE_SIZE, Replay};

mod merge;
