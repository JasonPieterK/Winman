//! What Conn reads from the PC, what you may ask for, and how it is applied.

pub mod classify;
pub mod journal;
pub mod limits;
pub mod sample;

#[cfg(windows)]
pub mod win;

pub use classify::Kind;
pub use limits::Limits;
pub use sample::{App, Proc, Reading, Sampler};
