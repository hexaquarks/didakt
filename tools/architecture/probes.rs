// These examples are compiled only during the terminal ownership check. A missing diagnostic fails the check.
#![deny(unfulfilled_lint_expectations)]

// Changing only the policy must invalidate Cargo's cached result.
const _: &str = include_str!("clippy.toml");

#[expect(clippy::disallowed_types)]
use crate::workspace::Workspace as App;

#[expect(clippy::disallowed_types)]
const _: Option<App> = None;

#[expect(clippy::disallowed_methods)]
const _: fn() -> std::io::Result<crossterm::event::Event> = crossterm::event::read;

#[expect(clippy::disallowed_methods)]
const _: fn(i32) -> ! = std::process::exit;

#[expect(clippy::disallowed_methods)]
const _: fn() -> std::io::Result<()> = ratatui::try_restore;

#[expect(clippy::disallowed_macros)]
const _: fn() = || println!("fixture");

const _: () = {
    struct Workspace;

    fn read() -> Workspace {
        Workspace
    }

    let _ = read;
};
