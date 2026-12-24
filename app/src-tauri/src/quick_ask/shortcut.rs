//! The quick ask shortcut as text ("Ctrl+Alt+Space"), read here and nowhere else: the page may
//! only name a combination this accepts, so page script cannot take a key such as Enter or
//! Ctrl+C away from every other program.

use std::fmt;

/// Free on a plain Windows and on the common Linux desktops (Alt+Space is the window menu).
pub const DEFAULT: &str = "Ctrl+Alt+Space";

/// Keys with a name; letters, digits and F1 to F11 are read by rule. F12 is left out because
/// Windows keeps it for debuggers.
const NAMED: [&str; 11] = [
    "Space", "Insert", "Home", "End", "PageUp", "PageDown", "Up", "Down", "Left", "Right", "Pause",
];

/// Observatory's own shortcuts (`settings/interfacefmt.js`), which a global one would swallow.
const OWN: [&str; 3] = ["Ctrl+Shift+O", "Ctrl+Shift+F", "Ctrl+Shift+S"];

/// Shortcuts many programs use: copy and paste in terminals, tabs and windows in browsers, redo,
/// selecting by word or line, reloading. A global one would take them away everywhere.
const COMMON: [&str; 20] = [
    "Ctrl+Shift+C",
    "Ctrl+Shift+V",
    "Ctrl+Shift+T",
    "Ctrl+Shift+N",
    "Ctrl+Shift+P",
    "Ctrl+Shift+W",
    "Ctrl+Shift+R",
    "Ctrl+Shift+Z",
    "Ctrl+Shift+I",
    "Ctrl+Shift+B",
    "Ctrl+Shift+Up",
    "Ctrl+Shift+Down",
    "Ctrl+Shift+Left",
    "Ctrl+Shift+Right",
    "Ctrl+Shift+Home",
    "Ctrl+Shift+End",
    "Ctrl+F4",
    "Ctrl+Shift+F4",
    "Ctrl+F5",
    "Ctrl+Shift+F5",
];

const TWO_KEYS: &str = "Use Ctrl, Alt or Shift together with a letter, a digit, Space, an arrow or a key such as F9, for example Ctrl+Alt+Space.";

/// A combination that may be registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: String,
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
        ] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&self.key)
    }
}

/// The key's one spelling, or `None` for a key that is not offered.
fn key_name(text: &str) -> Option<String> {
    let upper = text.to_ascii_uppercase();
    let mut chars = upper.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c.is_ascii_alphanumeric()
    {
        return Some(upper);
    }
    if (1..=11).any(|n| upper == format!("F{n}")) {
        return Some(upper);
    }
    NAMED
        .iter()
        .find(|name| name.eq_ignore_ascii_case(text))
        .map(|name| (*name).to_owned())
}

impl Shortcut {
    /// Reads and checks a combination. The error says what to change.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > 40 {
            return Err(TWO_KEYS.to_owned());
        }
        let (mut ctrl, mut alt, mut shift, mut key) = (false, false, false, None);
        for part in text.split('+').map(str::trim) {
            let held = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => &mut ctrl,
                "alt" => &mut alt,
                "shift" => &mut shift,
                "win" | "windows" | "super" | "meta" | "cmd" => {
                    return Err(
                        "Shortcuts with the Windows key belong to the system. Use Ctrl, Alt or Shift instead."
                            .to_owned(),
                    );
                }
                _ => {
                    if key.is_some() {
                        return Err("Use one key together with Ctrl, Alt or Shift.".to_owned());
                    }
                    key = Some(key_name(part).ok_or_else(|| TWO_KEYS.to_owned())?);
                    continue;
                }
            };
            // The key comes last, and each of the others once.
            if *held || key.is_some() {
                return Err(TWO_KEYS.to_owned());
            }
            *held = true;
        }
        let shortcut = Self {
            ctrl,
            alt,
            shift,
            key: key.ok_or_else(|| TWO_KEYS.to_owned())?,
        };
        shortcut.check().map(|()| shortcut)
    }

    fn check(&self) -> Result<(), String> {
        let name = self.to_string();
        let function = self.is_function_key();
        let taken = |by: &str| {
            Err(format!(
                "{name} already {by}, so it can't open quick ask. Choose another shortcut."
            ))
        };
        match name.as_str() {
            "Alt+Space" => return taken("opens the window menu"),
            "Alt+F4" | "Alt+Shift+F4" => return taken("closes windows"),
            _ => {}
        }
        if OWN.contains(&name.as_str()) {
            return taken("does something in Observatory");
        }
        if COMMON.contains(&name.as_str()) {
            return taken("does something in many programs");
        }
        if cfg!(target_os = "linux") && self.ctrl && self.alt && function {
            return taken("switches to a text console");
        }
        let held = [self.ctrl, self.alt, self.shift]
            .iter()
            .filter(|on| **on)
            .count();
        // One of Ctrl and Alt, and a second key held unless it is a function key: anything less
        // is typing, or a shortcut most programs use.
        if !(self.ctrl || self.alt) || (held < 2 && !function) {
            return Err(if function {
                format!("Hold Ctrl or Alt too, for example Ctrl+{}.", self.key)
            } else {
                "Hold two of Ctrl, Alt and Shift, for example Ctrl+Alt+Space. With only one held, the shortcut would get in the way of other programs."
                    .to_owned()
            });
        }
        Ok(())
    }

    fn is_function_key(&self) -> bool {
        self.key.len() > 1 && self.key.starts_with('F')
    }

    /// Ctrl+Alt is also AltGr, which types characters such as @ or € on many keyboards.
    pub fn may_type_characters(&self) -> bool {
        cfg!(windows) && self.ctrl && self.alt && self.key.len() == 1
    }
}
