//! Turns the browser's own network events into a log. No Windows code here, so it is tested anywhere.

mod archive;
mod console;
mod entry;
mod event;
mod export;
mod files;
mod redact;
pub mod survey;
mod tracker;
mod writer;

pub use console::CONSOLE;
pub use event::{NAMES, RawEvent};
pub use export::{Filter, Summary, export, parse_day, parse_time};
pub use files::Folder;
pub use redact::Redactor;
pub use tracker::{Ask, Output, Rules, Side, Tracker};
pub use writer::{Handle, Level, Log};
