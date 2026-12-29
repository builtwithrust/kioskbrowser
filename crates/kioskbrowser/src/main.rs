#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

use kioskbrowser::{app, export, setup, system};

fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1).peekable();
    if args.next_if(|arg| arg == "close").is_some() {
        let args: Vec<_> = args.collect();
        return setup::close(&args, &std::env::current_exe()?).map(|()| ExitCode::SUCCESS);
    }
    if args.next_if(|arg| arg == "export").is_none() {
        return app::run(args.collect()).map(|()| ExitCode::SUCCESS);
    }
    system::use_console();
    // A kiosk may be selling on this machine.
    system::background_thread();
    let exe = std::env::current_exe()?;
    let home = exe.parent().ok_or("the program has no folder")?;
    Ok(match export::run(args.collect(), home) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(text) => {
            eprintln!("{text}");
            ExitCode::FAILURE
        }
    })
}
