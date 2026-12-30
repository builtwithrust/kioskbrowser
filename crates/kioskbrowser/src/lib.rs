//! The Windows side of Kiosk Browser.

#[cfg(windows)]
mod about;
mod agent;
pub mod settings;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
mod bar;
#[cfg(windows)]
pub mod capture;
#[cfg(windows)]
pub mod export;
#[cfg(windows)]
mod form;
#[cfg(windows)]
mod hotkey;
#[cfg(windows)]
mod instance;
mod keeper;
#[cfg(windows)]
mod kiosk;
#[cfg(windows)]
mod lockdown;
mod screen;
#[cfg(windows)]
mod second;
#[cfg(windows)]
pub mod setup;
#[cfg(windows)]
mod startup;
#[cfg(windows)]
pub mod system;
#[cfg(windows)]
mod tray;
