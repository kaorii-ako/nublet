//! Nublet for the COSMIC panel. Same pill, same island, same tabs as the GNOME extension.
//!
//! `cosmic-applet-nublet`             run the applet (cosmic-panel starts it)
//! `cosmic-applet-nublet hook <Event>` the Claude Code hook
//! `cosmic-applet-nublet clip-emit`    used by `wl-paste --watch` for clipboard history

mod activities;
mod app;
mod calendar;
mod cassette;
mod claude;
mod clipboard;
mod config;
mod draw;
mod feed;
mod focus;
mod hook;
mod hook_install;
mod media;
mod parse;
mod reveal;
mod spring;
mod stats;
mod style;
mod system;
mod weather;

fn main() -> cosmic::iced::Result {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("hook") => {
            hook::main(args.get(2).map(String::as_str).unwrap_or(""));
            Ok(())
        }
        Some("clip-emit") => {
            clipboard::emit();
            Ok(())
        }
        Some("--install-hook") | Some("--remove-hook") => {
            let (installed, _) = hook_install::status();
            if installed == (args[1] == "--install-hook") {
                println!("{}", hook_install::status().1);
            } else if let Err(e) = hook_install::toggle() {
                eprintln!("{e}");
                std::process::exit(1);
            } else {
                println!("{}", hook_install::status().1);
            }
            Ok(())
        }
        _ => {
            let result = cosmic::applet::run::<app::Nublet>(());
            claude::cleanup();
            result
        }
    }
}
