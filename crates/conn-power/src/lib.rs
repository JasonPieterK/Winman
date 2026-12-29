//! Per-app resource controls for Conn.
//!
//! Nothing here raises a clock, a voltage or a power limit. The controls only
//! move what the PC already has between programs.

pub mod hang;
pub mod restore;

#[cfg(windows)]
pub mod apps;
#[cfg(windows)]
pub mod job;
#[cfg(windows)]
pub mod nvapi;
#[cfg(windows)]
pub mod process;
