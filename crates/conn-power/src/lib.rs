//! Per-app resource controls for Conn.
//!
//! Nothing here raises a clock or a voltage, or a power limit above the card's
//! default. The controls only move what the PC already has between programs.

pub mod hang;
pub mod restore;

#[cfg(windows)]
pub mod apps;
#[cfg(windows)]
pub mod job;
#[cfg(windows)]
pub mod nvapi;
#[cfg(windows)]
pub mod nvml;
#[cfg(windows)]
pub mod process;
