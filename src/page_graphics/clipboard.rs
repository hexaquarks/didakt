//! Write plain text through the local desktop's clipboard owner. Never pass
//! paper content as shell syntax, command arguments or terminal escapes.
use std::{
    io::{self, Seek, Write},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const COPY_TIMEOUT: Duration = Duration::from_secs(3);
const POLL_INTERVAL: Duration = Duration::from_millis(15);

pub(crate) fn write(text: &str) -> io::Result<()> {
    // A file also lets us enforce the deadline if a helper stops reading stdin.
    let mut input = tempfile::tempfile()?;
    input.write_all(text.as_bytes())?;

    for (program, args) in helpers() {
        input.rewind()?;
        let mut child = match Command::new(program)
            .args(args)
            .stdin(input.try_clone()?)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => continue,
        };

        let deadline = Instant::now() + COPY_TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => thread::sleep(POLL_INTERVAL),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::other("Clipboard did not respond"));
                }
            }
        }
    }

    Err(io::Error::other("Clipboard unavailable"))
}

fn helpers() -> Vec<(&'static str, &'static [&'static str])> {
    if cfg!(target_os = "macos") {
        return vec![("pbcopy", &[])];
    }

    let mut commands: Vec<(&str, &[&str])> = Vec::new();
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        commands.push(("wl-copy", &["--type", "text/plain;charset=utf-8"]));
    }
    if std::env::var_os("DISPLAY").is_some() {
        commands.push(("xclip", &["-selection", "clipboard"]));
        commands.push(("xsel", &["--clipboard", "--input"]));
    }
    commands
}
