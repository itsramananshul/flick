//! Windows shortcuts stored by name. Older settings used three enum names.
use super::settings::Settings;
use flick_windows::hooks::Shortcut;
use serde::{Deserialize, Serialize};

pub const ACTIONS: [&str; 5] = [
    "Microphone on or off",
    "Open Flick to type",
    "Pause or continue",
    "Stop everything",
    "Start Flick",
];
pub const LAUNCH: usize = 4;
pub const OFF: Hotkey = Hotkey { mods: 0, vk: 0 };
pub const DEFAULTS: [Hotkey; 5] = [Hotkey { mods: 3, vk: 32 }, Hotkey { mods: 3, vk: 0x46 }, OFF, OFF, OFF];

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(try_from = "String", into = "String")]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

impl Hotkey {
    pub fn new(mods: u32, vk: u32) -> Result<Self, &'static str> {
        let function = (0x70..=0x87).contains(&vk);
        if mods > 15 || (!function && (mods == 0 || mods == 4)) {
            return Err("Use Ctrl, Alt or Win with a key, or press an F key.");
        }
        if matches!(vk, 0x1b | 0x09 | 0x2e | 0x7b)
            || mods & 8 != 0 && matches!(vk, 0x4c | 0x55)
            || mods == 1 && matches!(vk, 0x20 | 0x73)
            || mods == 2 && matches!(vk, 0x41 | 0x43 | 0x56 | 0x58 | 0x59 | 0x5a)
            || mods == 2 && vk == 0x44
        {
            return Err("That shortcut is reserved. Choose another.");
        }
        let key = Self { mods, vk };
        key.name().ok_or("Try a letter, number, arrow, Space or an F key.")?;
        Ok(key)
    }
    fn name(self) -> Option<String> {
        Some(match self.vk {
            0x30..=0x39 | 0x41..=0x5a => char::from_u32(self.vk)?.to_string(),
            0x70..=0x87 => format!("F{}", self.vk - 0x6f),
            0x60..=0x69 => format!("Num {}", self.vk - 0x60),
            0x20 => "Space".into(),
            0x0d => "Enter".into(),
            0x21..=0x28 => {
                ["Page Up", "Page Down", "End", "Home", "Left", "Up", "Right", "Down"][(self.vk - 0x21) as usize].into()
            }
            0xba..=0xc0 => [";", "=", ",", "-", ".", "/", "`"][(self.vk - 0xba) as usize].into(),
            _ => return None,
        })
    }
    pub fn label(self) -> String {
        let Some(name) = self.name() else { return "Off".into() };
        let mut parts = Vec::new();
        for (flag, word) in [(2, "Ctrl"), (1, "Alt"), (8, "Win"), (4, "Shift")] {
            if self.mods & flag != 0 {
                parts.push(word);
            }
        }
        parts.push(&name);
        parts.join("+")
    }
    pub fn shell(self) -> u16 {
        let flags = (self.mods & 4) >> 2 | self.mods & 2 | (self.mods & 1) << 2;
        (self.vk | (flags << 8)) as u16
    }
}
impl From<Hotkey> for String {
    fn from(k: Hotkey) -> String {
        k.label()
    }
}
impl TryFrom<String> for Hotkey {
    type Error = &'static str;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        match s.as_str() {
            "CtrlAltSpace" => return Ok(DEFAULTS[0]),
            "CtrlShiftSpace" => return Self::new(6, 32),
            "AltShiftSpace" => return Self::new(5, 32),
            "Off" => return Ok(OFF),
            _ => {}
        }
        let mut parts = s.split('+');
        let name = parts.next_back().unwrap_or("");
        let mut mods = 0;
        for p in parts {
            let bit = match p {
                "Ctrl" => 2,
                "Alt" => 1,
                "Shift" => 4,
                "Win" => 8,
                _ => return Err("Unknown modifier"),
            };
            if mods & bit != 0 {
                return Err("Repeated modifier");
            }
            mods |= bit;
        }
        let vk = (1..=255)
            .find(|&vk| Self { mods, vk }.name().as_deref() == Some(name))
            .ok_or("Unknown key")?;
        Self::new(mods, vk)
    }
}
impl Settings {
    pub fn keys(&self) -> [Hotkey; 5] {
        [
            self.hotkey,
            self.type_key,
            self.pause_key,
            self.stop_key,
            self.launch_key,
        ]
    }
    pub fn own_keys(&self) -> Vec<Shortcut> {
        self.keys()
            .into_iter()
            .filter(|k| *k != OFF)
            .map(|k| Shortcut {
                vk: k.vk,
                modifiers: k.mods,
            })
            .collect()
    }
    pub fn bind(&mut self, i: usize, k: Hotkey) -> Result<(), String> {
        if k != OFF {
            if let Some((other, _)) = self.keys().iter().enumerate().find(|(j, v)| *j != i && **v == k) {
                return Err(format!("{} already uses {}.", ACTIONS[other], k.label()));
            }
            if i == LAUNCH && k.mods != 3 && k.mods != 7 {
                return Err("Use Ctrl+Alt with a key for the Start menu shortcut.".into());
            }
        }
        *[
            &mut self.hotkey,
            &mut self.type_key,
            &mut self.pause_key,
            &mut self.stop_key,
            &mut self.launch_key,
        ][i] = k;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_round_trip_and_reserved_keys_stay_free() {
        for s in ["F8", "Ctrl+Alt+Space", "Win+Shift+7", "Alt+Left", "Ctrl+F10"] {
            assert_eq!(Hotkey::try_from(s.to_owned()).unwrap().label(), s);
        }
        for s in [
            "Win+L",
            "Ctrl+Alt+Delete",
            "X",
            "Shift+R",
            "F12",
            "Ctrl+C",
            "Ctrl+Ctrl+G",
            "Esc",
        ] {
            assert!(Hotkey::try_from(s.to_owned()).is_err(), "{s}");
        }
    }
    #[test]
    fn migrate_and_reject_duplicates() {
        for (name, mods) in [("CtrlAltSpace", 3), ("CtrlShiftSpace", 6), ("AltShiftSpace", 5)] {
            let mut s: Settings = serde_json::from_value(serde_json::json!({"hotkey":name})).unwrap();
            assert_eq!(s.hotkey, Hotkey { mods, vk: 32 });
            assert!(s.bind(2, s.hotkey).is_err());
            assert_eq!(s.pause_key, OFF);
            s.bind(2, Hotkey::new(0, 0x77).unwrap()).unwrap();
            s.bind(0, OFF).unwrap();
            let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
            assert_eq!(back.keys(), s.keys());
        }
        assert_eq!(DEFAULTS[0].shell(), 0x620);
    }
}
