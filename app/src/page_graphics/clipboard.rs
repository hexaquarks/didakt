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

pub(super) fn write(text: &str) -> io::Result<()> {
    // A file also lets us enforce the deadline if a helper stops reading stdin.
    let mut input = tempfile::tempfile()?;
    input.write_all(text.as_bytes())?;

    for mut command in helpers() {
        input.rewind()?;
        let mut child = match command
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

#[cfg(windows)]
fn helpers() -> Vec<Command> {
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command"]);

    // Windows PowerShell defaults to the console code page for redirected input.
    let script = concat!(
        "$ErrorActionPreference = 'Stop'; ",
        "$reader = [IO.StreamReader]::new([Console]::OpenStandardInput(), [Text.Encoding]::UTF8); ",
        "Set-Clipboard -Value ($reader.ReadToEnd())",
    );

    #[cfg(test)]
    let script = format!(
        "function Set-Clipboard($Value) {{ [Console]::OutputEncoding = [Text.Encoding]::UTF8; \
         [Console]::Write($Value) }}; {script}"
    );

    command.arg(script);
    vec![command]
}

#[cfg(windows)]
#[test]
fn windows_clipboard_keeps_unicode_and_shell_characters_literal() {
    let text = "研究 café 🧭\n$env:HOME; 'quoted' | &";
    let mut input = tempfile::tempfile().unwrap();
    input.write_all(text.as_bytes()).unwrap();
    input.rewind().unwrap();

    let mut helper = helpers().pop().unwrap();
    let output = helper.stdin(input).output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, text.as_bytes());
}

#[cfg(not(windows))]
fn helpers() -> Vec<Command> {
    if cfg!(target_os = "macos") {
        return vec![Command::new("pbcopy")];
    }

    let mut commands = Vec::new();
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        let mut wayland = Command::new("wl-copy");
        wayland.args(["--type", "text/plain;charset=utf-8"]);
        commands.push(wayland);
    }
    if std::env::var_os("DISPLAY").is_some() {
        let mut xclip = Command::new("xclip");
        xclip.args(["-selection", "clipboard"]);
        commands.push(xclip);

        let mut xsel = Command::new("xsel");
        xsel.args(["--clipboard", "--input"]);
        commands.push(xsel);
    }
    commands
}
