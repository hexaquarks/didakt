use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MediaKeyCode, ModifierKeyCode};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(into = "String")]
pub(super) struct PrefixKey {
    code: KeyCode,
    modifiers: KeyModifiers,
}

const MODIFIERS: &[(KeyModifiers, &str)] = &[
    (KeyModifiers::CONTROL, "Ctrl+"),
    (KeyModifiers::ALT, "Alt+"),
    (KeyModifiers::SHIFT, "Shift+"),
    (KeyModifiers::SUPER, "Super+"),
    (KeyModifiers::HYPER, "Hyper+"),
    (KeyModifiers::META, "Meta+"),
];

// Crossterm's display names vary by OS (e.g. Return vs Enter). Keep profiles portable.
const NAMED_KEYS: &[(KeyCode, &str)] = &[
    (KeyCode::Char(' '), "Space"),
    (KeyCode::Backspace, "Backspace"),
    (KeyCode::Enter, "Enter"),
    (KeyCode::Left, "Left"),
    (KeyCode::Right, "Right"),
    (KeyCode::Up, "Up"),
    (KeyCode::Down, "Down"),
    (KeyCode::Home, "Home"),
    (KeyCode::End, "End"),
    (KeyCode::PageUp, "PageUp"),
    (KeyCode::PageDown, "PageDown"),
    (KeyCode::Tab, "Tab"),
    (KeyCode::Delete, "Delete"),
    (KeyCode::Insert, "Insert"),
    (KeyCode::Null, "Null"),
    (KeyCode::Esc, "Esc"),
    (KeyCode::CapsLock, "CapsLock"),
    (KeyCode::ScrollLock, "ScrollLock"),
    (KeyCode::NumLock, "NumLock"),
    (KeyCode::PrintScreen, "PrintScreen"),
    (KeyCode::Pause, "Pause"),
    (KeyCode::Menu, "Menu"),
    (KeyCode::KeypadBegin, "KeypadBegin"),
    (KeyCode::Media(MediaKeyCode::Play), "MediaPlay"),
    (KeyCode::Media(MediaKeyCode::Pause), "MediaPause"),
    (KeyCode::Media(MediaKeyCode::PlayPause), "MediaPlayPause"),
    (KeyCode::Media(MediaKeyCode::Reverse), "MediaReverse"),
    (KeyCode::Media(MediaKeyCode::Stop), "MediaStop"),
    (
        KeyCode::Media(MediaKeyCode::FastForward),
        "MediaFastForward",
    ),
    (KeyCode::Media(MediaKeyCode::Rewind), "MediaRewind"),
    (KeyCode::Media(MediaKeyCode::TrackNext), "MediaTrackNext"),
    (
        KeyCode::Media(MediaKeyCode::TrackPrevious),
        "MediaTrackPrevious",
    ),
    (KeyCode::Media(MediaKeyCode::Record), "MediaRecord"),
    (
        KeyCode::Media(MediaKeyCode::LowerVolume),
        "MediaLowerVolume",
    ),
    (
        KeyCode::Media(MediaKeyCode::RaiseVolume),
        "MediaRaiseVolume",
    ),
    (KeyCode::Media(MediaKeyCode::MuteVolume), "MediaMuteVolume"),
    (KeyCode::Modifier(ModifierKeyCode::LeftShift), "LeftShift"),
    (
        KeyCode::Modifier(ModifierKeyCode::LeftControl),
        "LeftControl",
    ),
    (KeyCode::Modifier(ModifierKeyCode::LeftAlt), "LeftAlt"),
    (KeyCode::Modifier(ModifierKeyCode::LeftSuper), "LeftSuper"),
    (KeyCode::Modifier(ModifierKeyCode::LeftHyper), "LeftHyper"),
    (KeyCode::Modifier(ModifierKeyCode::LeftMeta), "LeftMeta"),
    (KeyCode::Modifier(ModifierKeyCode::RightShift), "RightShift"),
    (
        KeyCode::Modifier(ModifierKeyCode::RightControl),
        "RightControl",
    ),
    (KeyCode::Modifier(ModifierKeyCode::RightAlt), "RightAlt"),
    (KeyCode::Modifier(ModifierKeyCode::RightSuper), "RightSuper"),
    (KeyCode::Modifier(ModifierKeyCode::RightHyper), "RightHyper"),
    (KeyCode::Modifier(ModifierKeyCode::RightMeta), "RightMeta"),
    (
        KeyCode::Modifier(ModifierKeyCode::IsoLevel3Shift),
        "IsoLevel3Shift",
    ),
    (
        KeyCode::Modifier(ModifierKeyCode::IsoLevel5Shift),
        "IsoLevel5Shift",
    ),
];

impl Default for PrefixKey {
    fn default() -> Self {
        Self {
            code: KeyCode::Char('x'),
            modifiers: KeyModifiers::CONTROL,
        }
    }
}

impl PrefixKey {
    pub(super) fn record(event: KeyEvent) -> Self {
        let mut code = event.code;
        let mut modifiers = event.modifiers;

        match code {
            KeyCode::BackTab => {
                code = KeyCode::Tab;
                modifiers.insert(KeyModifiers::SHIFT);
            }
            KeyCode::Char(c) if c.is_ascii_alphabetic() => {
                if c.is_ascii_uppercase() {
                    modifiers.insert(KeyModifiers::SHIFT);
                }
                code = KeyCode::Char(c.to_ascii_lowercase());
            }
            _ => {}
        }

        Self { code, modifiers }
    }

    fn parse(mut name: &str) -> Option<Self> {
        let mut modifiers = KeyModifiers::empty();
        while let Some(&(flag, prefix)) = MODIFIERS
            .iter()
            .find(|(_, prefix)| name.starts_with(prefix))
        {
            if modifiers.contains(flag) {
                return None;
            }

            modifiers.insert(flag);
            name = &name[prefix.len()..];
        }

        let code = if let Some(&(code, _)) = NAMED_KEYS.iter().find(|(_, label)| *label == name) {
            code
        } else if let Some(c) = name
            .chars()
            .next()
            .filter(|c| c.len_utf8() == name.len() && !c.is_control())
        {
            KeyCode::Char(c)
        } else {
            let number = name.strip_prefix('F')?.parse::<u8>().ok()?;
            if number == 0 || name != format!("F{number}") {
                return None;
            }

            KeyCode::F(number)
        };

        Some(Self::record(KeyEvent::new(code, modifiers)))
    }

    // Printable keys and editing controls belong to the field while typing.
    pub(super) fn while_typing(self) -> Self {
        let plain = self.modifiers.difference(KeyModifiers::SHIFT).is_empty();
        if plain
            && !matches!(
                self.code,
                KeyCode::F(_) | KeyCode::Media(_) | KeyCode::Modifier(_)
            )
        {
            return Self::default();
        }
        self
    }

    pub(super) fn matches(self, event: KeyEvent) -> bool {
        self == Self::record(event)
    }

    pub(super) fn label(self) -> String {
        let mut label = String::new();
        for &(flag, prefix) in MODIFIERS {
            if self.modifiers.contains(flag) {
                label.push_str(prefix);
            }
        }

        match self.code {
            KeyCode::Char(c) if c != ' ' => label.push(c),
            KeyCode::F(number) => label.push_str(&format!("F{number}")),
            code => {
                if let Some((_, name)) = NAMED_KEYS.iter().find(|(key, _)| *key == code) {
                    label.push_str(name);
                } else {
                    label.push_str(&code.to_string());
                }
            }
        }

        label
    }

    pub(super) fn expand(self, template: &str) -> String {
        if !template.contains("prefix+") {
            return template.to_owned();
        }

        template.replace("prefix+", &format!("{} ", self.label()))
    }
}

impl From<PrefixKey> for String {
    fn from(key: PrefixKey) -> Self {
        key.label()
    }
}

impl<'de> serde::Deserialize<'de> for PrefixKey {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(input)?;
        Ok(value.as_str().and_then(Self::parse).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_prefixes_round_trip_through_the_profile() {
        for &(code, _) in NAMED_KEYS {
            for modifiers in [KeyModifiers::NONE, KeyModifiers::all()] {
                let event = KeyEvent::new(code, modifiers);
                let binding = PrefixKey::record(event);
                let saved = serde_json::to_value(binding).unwrap();
                assert_eq!(saved, binding.label());
                let loaded: PrefixKey = serde_json::from_value(saved).unwrap();
                assert!(loaded.matches(event), "{binding:?}");
            }
        }
    }

    #[test]
    fn prefix_names_preserve_printable_keys_and_normalize_shift() {
        for (code, modifiers, label) in [
            (KeyCode::Char(' '), KeyModifiers::NONE, "Space"),
            (KeyCode::Char('界'), KeyModifiers::NONE, "界"),
            (KeyCode::Char('+'), KeyModifiers::CONTROL, "Ctrl++"),
            (KeyCode::Char('G'), KeyModifiers::NONE, "Shift+g"),
            (KeyCode::Char('G'), KeyModifiers::SHIFT, "Shift+g"),
            (KeyCode::BackTab, KeyModifiers::NONE, "Shift+Tab"),
            (KeyCode::Tab, KeyModifiers::SHIFT, "Shift+Tab"),
            (KeyCode::F(12), KeyModifiers::ALT, "Alt+F12"),
            (KeyCode::Char('q'), KeyModifiers::CONTROL, "Ctrl+q"),
        ] {
            let event = KeyEvent::new(code, modifiers);
            let key = PrefixKey::record(event);
            assert_eq!(key.label(), label);
            assert_eq!(PrefixKey::parse(label), Some(key));
        }
    }

    #[test]
    fn malformed_prefix_values_use_the_default() {
        for value in [
            "",
            "Ctrl+",
            "Ctrl+Ctrl+t",
            "F0",
            "F999",
            "bad key",
            "ctrl+xx",
            "\n",
        ] {
            let key: PrefixKey = serde_json::from_value(serde_json::json!(value)).unwrap();
            assert_eq!(key, PrefixKey::default());
        }
    }
}
