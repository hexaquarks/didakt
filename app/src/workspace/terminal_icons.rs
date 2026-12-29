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

static GHOSTTY_ICONS: LazyLock<bool> = LazyLock::new(|| {
    let program = env::var("TERM_PROGRAM").unwrap_or_default();
    let term = env::var("TERM").unwrap_or_default();
    let inherited_ghostty = env::var_os("GHOSTTY_RESOURCES_DIR").is_some();

    supports_ghostty_icons(&program, &term, inherited_ghostty)
});

pub(super) fn ghostty_icons_available() -> bool {
    *GHOSTTY_ICONS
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
    fn only_known_ghostty_sessions_use_bundled_toolbar_symbols() {
        assert!(supports_ghostty_icons("ghostty", "xterm-ghostty", false));
        assert!(supports_ghostty_icons("tmux", "tmux-256color", true));

        for program in ["kitty", "vscode", "WezTerm", "rio", "mlterm", "foot", ""] {
            assert!(!supports_ghostty_icons(program, "xterm-256color", true));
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
