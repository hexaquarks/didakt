use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

pub(super) const REMOVE_PAPER_KEY: char = 'x';
pub(super) const REMOVE_PAPER_HINT: &str = "x";
pub(super) const CLEAR_SAVED_FILTERS_KEY: char = 'c';
pub(super) const CLEAR_SAVED_FILTERS_HINT: &str = "c";
pub(super) const OPEN_QUEUE_KEY: char = 'o';
pub(super) const OPEN_QUEUE_HINT: &str = "o";
pub(super) const ACTIONS_KEY: char = 'a';
pub(super) const ACTIONS_HINT: &str = "a";
pub(super) const EDITOR_ACTIONS_HINT: &str = "prefix+a";
pub(super) const ABSTRACT_KEY: char = 'b';
pub(super) const ABSTRACT_HINT: &str = "b";
pub(super) const EXPORT_KEY: char = 'e';
pub(super) const EXPORT_HINT: &str = "e";
pub(super) const ADD_PAPERS_KEY: char = '+';
pub(super) const ADD_PAPERS_HINT: &str = "+";
pub(super) const NOTES_RETRY_KEY: char = 'b';
pub(super) const NOTES_RETRY_HINT: &str = "prefix+b";
pub(super) const INSERT_SOURCE_KEY: char = 'i';
pub(super) const INSERT_SOURCE_HINT: &str = "prefix+i";
pub(super) const NOTEBOOK_SOURCES_KEY: char = 'g';
pub(super) const NOTEBOOK_SOURCES_HINT: &str = "prefix+g";
pub(super) const EDITOR_RECOVERY_KEY: char = 'y';
pub(super) const EDITOR_RECOVERY_HINT: &str = "prefix+y";
pub(super) const SETTINGS_KEY: char = 's';
pub(super) const KEYBINDINGS_KEY: char = '?';
pub(super) const OPEN_NOTEBOOK_KEY: char = 'o';
pub(super) const OPEN_NOTEBOOK_HINT: &str = "prefix+o";

// Limit recording to distinct control bytes unused by direct shortcuts and editors.
// Tab, Return, Backspace and flow control can alias other Ctrl combinations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(into = "String")]
pub(super) struct PrefixKey {
    letter: char,
    label: &'static str,
}

impl Default for PrefixKey {
    fn default() -> Self {
        Self::X
    }
}

impl PrefixKey {
    const X: Self = Self {
        letter: 'x',
        label: "Ctrl+x",
    };
    const G: Self = Self {
        letter: 'g',
        label: "Ctrl+g",
    };
    const CHOICES: [Self; 4] = [
        Self::X,
        Self::G,
        Self {
            letter: 'l',
            label: "Ctrl+l",
        },
        Self {
            letter: 'o',
            label: "Ctrl+o",
        },
    ];

    pub(super) fn record(event: KeyEvent) -> Result<Self, &'static str> {
        if event.modifiers != KeyModifiers::CONTROL
            || !matches!(event.code, KeyCode::Char('a'..='z'))
        {
            return Err("Use Ctrl+x, Ctrl+g, Ctrl+l or Ctrl+o");
        }

        Self::CHOICES
            .into_iter()
            .find(|key| key.matches(event))
            .ok_or("Reserved key. Use Ctrl+x, Ctrl+g, Ctrl+l or Ctrl+o")
    }

    pub(super) fn matches(self, event: KeyEvent) -> bool {
        event.modifiers == KeyModifiers::CONTROL && event.code == KeyCode::Char(self.letter)
    }

    pub(super) fn label(self) -> &'static str {
        self.label
    }

    pub(super) fn expand(self, template: &str) -> String {
        template.replace("prefix+", &format!("{} ", self.label()))
    }
}

impl From<PrefixKey> for String {
    fn from(key: PrefixKey) -> Self {
        key.label().into()
    }
}

impl<'de> serde::Deserialize<'de> for PrefixKey {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(input)?;
        let key = Self::CHOICES
            .into_iter()
            .find(|entry| value.as_str() == Some(entry.label));
        Ok(key.unwrap_or_default())
    }
}

// Match Texo's tmux-style repeat window for uppercase resize commands.
const RESIZE_REPEAT_WINDOW: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Prefix {
    pub(super) armed: bool,
    resize_repeat_until: Option<Instant>,
}

pub(super) enum PrefixInput {
    Pass,
    Pending,
    Action(KeyCode),
}

impl Prefix {
    pub(super) fn handle(&mut self, event: KeyEvent, binding: PrefixKey) -> PrefixInput {
        self.handle_at(event, binding, Instant::now())
    }

    pub(super) fn cancel(&mut self) {
        self.armed = false;
        self.resize_repeat_until = None;
    }

    fn handle_at(&mut self, event: KeyEvent, binding: PrefixKey, now: Instant) -> PrefixInput {
        if event.kind == KeyEventKind::Release {
            return PrefixInput::Pending;
        }

        if self.armed {
            if event.kind == KeyEventKind::Repeat {
                return PrefixInput::Pending;
            }

            self.armed = false;
            // Enhanced keyboard protocols can retain Shift on letters and punctuation.
            let shifted_action = event.modifiers == KeyModifiers::SHIFT
                && matches!(event.code, KeyCode::Char('A'..='Z' | '?' | '{' | '}'));
            let action_modifiers = event.modifiers.is_empty() || shifted_action;

            return if action_modifiers && event.code != KeyCode::Esc {
                self.record_resize_repeat(event, now);
                PrefixInput::Action(event.code)
            } else {
                self.resize_repeat_until = None;
                PrefixInput::Pending
            };
        }

        if binding.matches(event) && event.kind == KeyEventKind::Press {
            self.armed = true;
            self.resize_repeat_until = None;
            return PrefixInput::Pending;
        }

        let can_repeat_resize = self
            .resize_repeat_until
            .is_some_and(|deadline| now < deadline);
        if can_repeat_resize && is_resize_key(event) {
            self.record_resize_repeat(event, now);
            return PrefixInput::Action(event.code);
        }

        self.resize_repeat_until = None;
        PrefixInput::Pass
    }

    fn record_resize_repeat(&mut self, event: KeyEvent, now: Instant) {
        self.resize_repeat_until = is_resize_key(event).then_some(now + RESIZE_REPEAT_WINDOW);
    }
}

fn is_resize_key(event: KeyEvent) -> bool {
    matches!(event.code, KeyCode::Char('H' | 'J' | 'K' | 'L'))
        && (event.modifiers.is_empty() || event.modifiers == KeyModifiers::SHIFT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_recording_accepts_only_distinct_unassigned_control_keys() {
        for binding in PrefixKey::CHOICES {
            let PrefixKey { letter, label } = binding;
            let event = KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL);
            assert_eq!(PrefixKey::record(event), Ok(binding));

            let saved = serde_json::to_value(binding).unwrap();
            assert_eq!(saved, label);
            assert_eq!(serde_json::from_value::<PrefixKey>(saved).unwrap(), binding);
        }

        for letter in "abcdefhijkmnpqrstuvwyz".chars() {
            let event = KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL);
            assert!(PrefixKey::record(event).is_err());
        }

        for code in [
            KeyCode::Esc,
            KeyCode::Tab,
            KeyCode::Backspace,
            KeyCode::Enter,
            KeyCode::Char('g'),
        ] {
            assert!(PrefixKey::record(code.into()).is_err());
        }

        for modifiers in [KeyModifiers::ALT, KeyModifiers::SHIFT, KeyModifiers::SUPER] {
            let event = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL | modifiers);
            assert!(PrefixKey::record(event).is_err());
        }
    }

    #[test]
    fn prefix_cancel_disarms_shifted_resize_and_repeat() {
        let mut prefix = Prefix::default();
        let chord = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL);
        let resize = KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT);
        let now = Instant::now();

        prefix.handle_at(chord, PrefixKey::G, now);
        assert!(matches!(
            prefix.handle_at(resize, PrefixKey::G, now),
            PrefixInput::Action(KeyCode::Char('H'))
        ));
        assert!(matches!(
            prefix.handle_at(resize, PrefixKey::G, now),
            PrefixInput::Action(_)
        ));

        prefix.cancel();
        assert!(matches!(
            prefix.handle_at(resize, PrefixKey::X, now),
            PrefixInput::Pass
        ));

        prefix.handle_at(chord, PrefixKey::G, now);
        prefix.cancel();
        assert!(!prefix.armed);
    }
}
