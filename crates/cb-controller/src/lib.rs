//! Machine profiles and the link with the laser controller.
//!
//! [`Controller`] talks to a thread that owns the port, so the interface never
//! waits. The built-in simulator goes through the same code as a real machine.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod controller;
pub mod online;
pub mod profiles;
pub mod protocol;
pub mod simulator;
pub mod transport;
mod worker;

pub use controller::{
    ConsoleLine, Controller, ControllerError, ControllerState, Direction, JobProgress, JogAxis,
    Reference,
};
pub use profiles::{
    Catalog, Confidence, Connection, FirmwareKind, MachineProfile, MaterialSetting, Operation,
    ProfileError, ProfileMatch,
};
pub use protocol::FirmwareInfo;
pub use simulator::{SimulatedHome, Simulator, SimulatorLog};
pub use transport::{PortInfo, Transport, list_ports};
