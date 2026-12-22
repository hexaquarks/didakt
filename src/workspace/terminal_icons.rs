use std::{env, sync::LazyLock};

use ratatui::text::Span;

use crate::theme;

// One cell for the square and one for the gap before the label.
pub(super) const CHECKBOX_WIDTH: u16 = 2;

pub(super) fn checkbox(checked: bool) -> Span<'static> {
    checkbox_for_terminal(checked, ghostty_icons_available())
}

fn checkbox_for_terminal(checked: bool, ghostty: bool) -> Span<'static> {
    // Ghostty's bundled outlines make the tick legible at small font sizes.
    match (checked, ghostty) {
        (true, true) => Span::styled(" ", theme::ACCENT),
        (false, true) => Span::raw(" "),
        (true, false) => Span::styled("☑ ", theme::ACCENT),
        (false, false) => Span::raw("☐ "),
    }
}

struct TerminalIcons {
    ghostty: bool,
    ascii_fit_width: bool,
}

static ICONS: LazyLock<TerminalIcons> = LazyLock::new(|| {
    let program = env::var("TERM_PROGRAM").unwrap_or_default();
    let term = env::var("TERM").unwrap_or_default();
    let inherited_ghostty = env::var_os("GHOSTTY_RESOURCES_DIR").is_some();

    TerminalIcons {
        ghostty: supports_ghostty_icons(&program, &term, inherited_ghostty),
        ascii_fit_width: needs_ascii_fit_width(&program, &term),
    }
});

pub(super) fn ghostty_icons_available() -> bool {
    ICONS.ghostty
}

pub(super) fn ascii_fit_width() -> bool {
    ICONS.ascii_fit_width
}

fn needs_ascii_fit_width(program: &str, term: &str) -> bool {
    // Kitty can render ⟷ as a low dash. Do not guess the host behind a multiplexer.
    term == "xterm-kitty" && matches!(program, "" | "kitty")
}

pub(super) fn supports_ghostty_icons(program: &str, term: &str, inherited_ghostty: bool) -> bool {
    let ghostty_term = term == "xterm-ghostty";
    // A multiplexer can report its own identity while Ghostty draws the glyphs.
    match program {
        "ghostty" => true,
        "herdr" | "tmux" => ghostty_term || inherited_ghostty,
        "" => {
            let multiplexer_term = term.starts_with("tmux") || term.starts_with("screen");
            ghostty_term || (multiplexer_term && inherited_ghostty)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_toolbar_uses_ascii_only_for_direct_kitty() {
        assert!(needs_ascii_fit_width("", "xterm-kitty"));
        assert!(needs_ascii_fit_width("kitty", "xterm-kitty"));

        for (program, term) in [
            ("ghostty", "xterm-ghostty"),
            ("ghostty", "xterm-kitty"),
            ("tmux", "xterm-kitty"),
            ("tmux", "tmux-256color"),
            ("kitty", "screen-256color"),
            ("", "xterm-256color"),
        ] {
            assert!(!needs_ascii_fit_width(program, term), "{program}/{term}");
        }
    }

    #[test]
    fn checkbox_states_reserve_the_same_label_column() {
        for ghostty in [false, true] {
            let checked = checkbox_for_terminal(true, ghostty);
            let empty = checkbox_for_terminal(false, ghostty);

            assert_ne!(checked.content, empty.content);
            assert_eq!(checked.style.fg, Some(theme::ACCENT));
            for marker in [checked, empty] {
                assert_eq!(marker.width(), usize::from(CHECKBOX_WIDTH));
                assert!(marker.content.ends_with(' '));
            }
        }
    }
}
