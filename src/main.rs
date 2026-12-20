// Hide the console window of the GUI on Windows (the CLI attaches to the parent console).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod gui;
mod tag_editor;

use renameit::cli;

fn main() {
    let args = match cli::parse_args(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            attach_console();
            eprintln!("{e}\n\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };

    if args.help {
        attach_console();
        println!("{}", cli::USAGE);
        return;
    }
    if args.execute {
        attach_console();
        std::process::exit(cli::run(&args));
    }

    // Open the window with the files and filters given on the command-line.
    let mut messages = Vec::new();
    let mut filters = renameit::filter::FilterSet::default();
    if let Some(f) = &args.filter_file {
        match renameit::rit::load(f) {
            Ok(loaded) => {
                filters = loaded.filters;
                messages.extend(loaded.warnings);
            }
            Err(e) => messages.push(e),
        }
    } else if let Some(Ok(last)) = renameit::rit::last_used_path().filter(|p| p.exists()).map(|p| renameit::rit::load(&p)) {
        // The filters used last time.
        filters = last.filters;
    }
    let files = cli::collect(&args);
    if let Err(e) = gui::run(files, filters, args.filter_file.clone(), messages) {
        attach_console();
        eprintln!("Cannot open the window: {e}");
        std::process::exit(1);
    }
}

/// Let a GUI-subsystem executable print to the console it was started from.
#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_console() {}
