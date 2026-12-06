#![deny(unsafe_code)]

#[cfg(not(windows))]
compile_error!("Popit is Windows-only.");

pub mod config;
pub mod layout;
pub mod session;
pub mod target;
pub mod ui;
pub mod update;
pub mod visibility;
pub mod win;
