//! The keys that change the speed.

use gpui::Keystroke;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedKey {
    Slower,
    Faster,
    Normal,
}

impl SpeedKey {
    /// By the character, as some keyboards type the brackets with `AltGr`, which
    /// Windows gives as Ctrl and Alt. `secondary` is whether Ctrl is held, or
    /// Cmd on a Mac.
    pub fn of(keystroke: &Keystroke, secondary: bool) -> Option<Self> {
        if secondary && !keystroke.modifiers.alt {
            return None; // another shortcut
        }
        match keystroke.key_char.as_deref()? {
            "[" => Some(Self::Slower),
            "]" => Some(Self::Faster),
            "=" => Some(Self::Normal),
            _ => None,
        }
    }

    /// As written in the settings.
    pub fn name(self) -> &'static str {
        match self {
            Self::Slower => "[",
            Self::Faster => "]",
            Self::Normal => "=",
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::Modifiers;

    use super::*;

    #[test]
    fn brackets_typed_with_altgr_are_not_a_shortcut_with_ctrl() {
        let bracket = |control, alt| Keystroke {
            modifiers: Modifiers {
                control,
                alt,
                ..Modifiers::default()
            },
            key: "5".into(),
            key_char: Some("[".into()),
        };
        let slower = Some(SpeedKey::Slower);
        assert_eq!(SpeedKey::of(&bracket(false, false), false), slower);
        assert_eq!(SpeedKey::of(&bracket(true, true), true), slower, "AltGr");
        assert_eq!(SpeedKey::of(&bracket(true, false), true), None);
    }
}
