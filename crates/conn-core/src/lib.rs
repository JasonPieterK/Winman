//! What Conn reads from the PC, what you may ask for, and how it is applied.

pub mod alerts;
pub mod classify;
pub mod connections;
pub mod detail;
pub mod health;
pub mod history;
pub mod journal;
pub mod limits;
pub mod netuse;
pub mod plan;
pub mod power;
pub mod procs;
pub mod pulse;
pub mod sample;
pub mod saved;
pub mod services;
pub mod startup;
pub mod thermal;
pub mod update;
pub mod when;

#[cfg(windows)]
pub mod win;

pub use classify::Kind;
pub use connections::Connection;
pub use detail::Machine;
pub use limits::Limits;
pub use sample::{App, Proc, Reading, Sampler, system_name};
