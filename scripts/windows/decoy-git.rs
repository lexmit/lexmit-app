//! A harmless stand-in for git.exe in the Windows git-lookup test. It does nothing but record
//! that it ran, in decoy-git-ran.txt beside itself, and fail, so a run that picked it up
//! instead of the bundled Git is easy to see.
//!
//! scripts/package-windows.sh builds it with rustc alone, outside the Cargo workspace. It uses
//! only the standard library, so CI also builds and runs it on Linux.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    // Recording is best effort: the failing exit and the message still show that it ran.
    if let Some(marker) = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("decoy-git-ran.txt")))
        && let Ok(mut file) = OpenOptions::new().create(true).append(true).open(marker)
    {
        let _ = file.write_all(b"The decoy git.exe ran instead of the bundled Git.\n");
    }
    // Unlike eprintln!, a failed write can't panic and change the exit code.
    let _ = writeln!(io::stderr(), "decoy git.exe: this is not Git");
    ExitCode::FAILURE
}
