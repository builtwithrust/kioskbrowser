//! `kioskbrowser close`: for the installers. The one that runs ends properly, with its log finished, before its exe is
//! replaced or removed.

use std::path::Path;

use crate::instance::Only;
use crate::startup::Startup;

/// `--forget-startup`: the program is about to be removed, and with it its own entry in the startup list.
pub fn close(args: &[String], exe: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let forget = match args {
        [] => false,
        [arg] if arg == "--forget-startup" => true,
        _ => return Err("usage: kioskbrowser close [--forget-startup]".into()),
    };
    let trial = std::env::var("KIOSKBROWSER_INSTANCE").ok();
    Only::close_running(trial.as_deref().unwrap_or("kioskbrowser"))?;
    if forget {
        Startup::new(exe, &[], trial.as_deref()).forget()?;
    }
    Ok(())
}
