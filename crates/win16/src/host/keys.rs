//! From the keys of the keyboard to the input lines of `gui/user/input.rs`: X11 and Wayland name them alike (keysyms).

fn vk_of(ks: u32) -> Option<u32> {
    Some(match ks {
        0x61..=0x7a => ks - 0x20,
        0x41..=0x5a | 0x30..=0x39 => ks,
        0x20 => 32,
        0xff08 => 8,
        0xff09 => 9,
        0xff0d | 0xff8d => 13,
        0xff1b => 27,
        0xff13 => 19,
        0xff6b => 3,
        0xffe1 | 0xffe2 => 16,
        0xffe3 | 0xffe4 => 17,
        0xffe7..=0xffea => 18,
        0xffe5 => 20,
        0xff7f => 144,
        0xff50 => 36,
        0xff51 => 37,
        0xff52 => 38,
        0xff53 => 39,
        0xff54 => 40,
        0xff55 => 33,
        0xff56 => 34,
        0xff57 => 35,
        0xff63 => 45,
        0xffff => 46,
        0xffbe..=0xffc9 => 112 + (ks - 0xffbe),
        0xffb0..=0xffb9 => 96 + (ks - 0xffb0),
        // numeric keypad without NumLock: arrows and navigation
        0xff95 => 36,
        0xff96 => 37,
        0xff97 => 38,
        0xff98 => 39,
        0xff99 => 40,
        0xff9a => 33,
        0xff9b => 34,
        0xff9c => 35,
        0xff9d => 12,
        0xff9e => 45,
        0xff9f => 46,
        0xffaa => 106,
        0xffab => 107,
        0xffad => 109,
        0xffae => 110,
        0xffaf => 111,
        0x3b | 0x3a => 186,
        0x3d | 0x2b => 187,
        0x2c | 0x3c => 188,
        0x2d | 0x5f => 189,
        0x2e | 0x3e => 190,
        0x2f | 0x3f => 191,
        0x60 | 0x7e => 192,
        0x5b | 0x7b => 219,
        0x5c | 0x7c => 220,
        0x5d | 0x7d => 221,
        0x27 | 0x22 => 222,
        _ => return None,
    })
}

/// Scan code of a numeric keypad key (not extended). The regular arrows are entered as the
/// keypad ones because Civilization only moves units with the non-extended ones.
fn keypad_scan(ks: u32) -> Option<u32> {
    Some(match ks {
        0xff51 => 0x4B,
        0xff52 => 0x48,
        0xff53 => 0x4D,
        0xff54 => 0x50,
        0xff95 | 0xffb7 => 0x47,
        0xff96 | 0xffb4 => 0x4B,
        0xff97 | 0xffb8 => 0x48,
        0xff98 | 0xffb6 => 0x4D,
        0xff99 | 0xffb2 => 0x50,
        0xff9a | 0xffb9 => 0x49,
        0xff9b | 0xffb3 => 0x51,
        0xff9c | 0xffb1 => 0x4F,
        0xff9d | 0xffb5 => 0x4C,
        0xff9e | 0xffb0 => 0x52,
        0xff9f | 0xffac | 0xffae => 0x53,
        0xffaa => 0x37,
        0xffab => 0x4E,
        0xffad => 0x4A,
        _ => return None,
    })
}

/// Typed character (for `WM_CHAR`) from the keysym with Shift/CapsLock already applied.
fn char_of(ks: u32) -> Option<u32> {
    match ks {
        0x20..=0x7e | 0xa0..=0xff => Some(ks),
        0xff0d | 0xff8d => Some(13),
        0xff08 => Some(8),
        0xff09 => Some(9),
        0xff1b => Some(27),
        0xffb0..=0xffb9 => Some(0x30 + (ks - 0xffb0)),
        _ => None,
    }
}

/// Keysyms of each key: `per` for each one, from the key `min` on.
pub struct Keymap {
    pub per: usize,
    pub min: u8,
    pub syms: Vec<u32>,
}

impl Keymap {
    fn sym(&self, kc: u8, col: usize) -> u32 {
        if kc < self.min || col >= self.per {
            return 0;
        }
        self.syms.get((kc - self.min) as usize * self.per + col).copied().unwrap_or(0)
    }

    /// With NumLock (Mod2) the keypad gives digits, and with Ctrl the key Pause is another one.
    fn key_sym(&self, kc: u8, state: u16) -> u32 {
        let base = self.sym(kc, 0);
        match base {
            0xff95..=0xff9f if state & 0x10 != 0 => self.sym(kc, 1),
            0xff13 if state & 4 != 0 => 0xff6b, // Ctrl+Pause is Break
            _ => base,
        }
    }

    /// `kd` or `ku`: the virtual key and, for the keypad, the scan code.
    fn line(&self, what: &str, kc: u8, state: u16) -> Option<String> {
        let sym = self.key_sym(kc, state);
        let vk = vk_of(sym)?;
        Some(match keypad_scan(sym) {
            Some(scan) => format!("{what} {vk} {scan} 0"),
            None => format!("{what} {vk}"),
        })
    }

    /// `state` has the modifiers of X: 1 Shift, 2 CapsLock, 4 Ctrl, 8 Alt, 16 NumLock.
    pub fn press(&self, kc: u8, state: u16, lines: &mut Vec<String>) {
        lines.extend(self.line("kd", kc, state));
        if state & (4 | 8) == 0 {
            // no Ctrl or Alt: the typed character
            let base = self.key_sym(kc, state);
            let letter = (0x61..=0x7a).contains(&base);
            let col = ((state & 1 != 0) != (state & 2 != 0 && letter)) as usize;
            let sym = if (0xff95..=0xffb9).contains(&base) { base } else { self.sym(kc, col) };
            if let Some(ch) = char_of(if sym == 0 { base } else { sym }) {
                lines.push(format!("ch {ch}"));
            }
        }
    }

    pub fn release(&self, kc: u8, state: u16, lines: &mut Vec<String>) {
        lines.extend(self.line("ku", kc, state));
    }

    /// Holding the key repeats it: every key but Shift, Ctrl, Alt and the locks.
    pub fn repeats(&self, kc: u8) -> bool {
        !matches!(self.sym(kc, 0), 0 | 0xffe1..=0xffee | 0xff7f | 0xfe03)
    }

    /// The keymaps in the text that Wayland sends, one for each layout.
    pub fn from_xkb(text: &str) -> Vec<Keymap> {
        const MIN: u8 = 8;
        let mut codes = std::collections::BTreeMap::new();
        let (names, symbols) = text.split_at(text.find("xkb_symbols").unwrap_or(text.len()));
        for line in names.lines() {
            // <AE01> = 10;
            if let Some((name, code)) = line.trim().trim_end_matches(';').split_once("> = ")
                && let Some(name) = name.strip_prefix('<')
                && let Ok(code) = code.parse::<u8>()
                && code >= MIN
            {
                codes.insert(name, code);
            }
        }
        let mut maps: Vec<Keymap> = Vec::new();
        for key in symbols.split("key <").skip(1) {
            let Some((name, body)) = key.split_once('>') else { continue };
            let Some(&code) = codes.get(name) else { continue };
            let body = body.split("};").next().unwrap_or(body);
            // the lists are "[ a, A ]", one for each layout; the ones of "actions[1]= [ ... ]" are something else
            let mut layout = 0;
            for (at, _) in body.match_indices("[ ") {
                let before = body[..at].rsplit([',', '{']).next().unwrap_or("");
                if before.contains("actions") {
                    continue;
                }
                if maps.len() <= layout {
                    maps.push(Keymap { per: 2, min: MIN, syms: vec![0; 2 * (256 - MIN as usize)] });
                }
                let list = body[at + 2..].split(']').next().unwrap_or("");
                for (i, name) in list.split(',').take(2).enumerate() {
                    maps[layout].syms[(code - MIN) as usize * 2 + i] = keysym(name.trim());
                }
                layout += 1;
            }
        }
        // a key with a single layout is the same in the others
        if let Some((first, others)) = maps.split_first_mut() {
            for map in others {
                for (own, main) in map.syms.chunks_mut(2).zip(first.syms.chunks(2)) {
                    if own == [0, 0] {
                        own.copy_from_slice(main);
                    }
                }
            }
        }
        maps
    }
}

/// Keysym of a name in a keymap: a number, a character or one of the names.
fn keysym(name: &str) -> u32 {
    if let Some(hex) = name.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).unwrap_or(0);
    }
    if let Some(f) = name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=12).contains(n)) {
        return 0xffbd + f;
    }
    if let [c] = name.as_bytes() {
        return *c as u32;
    }
    // punctuation in the order of ASCII
    const SIGNS: [&str; 33] = [
        "space",
        "exclam",
        "quotedbl",
        "numbersign",
        "dollar",
        "percent",
        "ampersand",
        "apostrophe",
        "parenleft",
        "parenright",
        "asterisk",
        "plus",
        "comma",
        "minus",
        "period",
        "slash",
        "colon",
        "semicolon",
        "less",
        "equal",
        "greater",
        "question",
        "at",
        "bracketleft",
        "backslash",
        "bracketright",
        "asciicircum",
        "underscore",
        "grave",
        "braceleft",
        "bar",
        "braceright",
        "asciitilde",
    ];
    if let Some(i) = SIGNS.iter().position(|n| *n == name) {
        return b" !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~"[i] as u32;
    }
    const KEYPAD: [&str; 11] =
        ["Home", "Left", "Up", "Right", "Down", "Prior", "Next", "End", "Begin", "Insert", "Delete"];
    if let Some(key) = name.strip_prefix("KP_") {
        if let Ok(digit) = key.parse::<u32>() {
            return 0xffb0 + digit;
        }
        if let Some(i) = KEYPAD.iter().position(|n| *n == key) {
            return 0xff95 + i as u32;
        }
    }
    match name {
        "ccedilla" => 0xe7,
        "Ccedilla" => 0xc7,
        "BackSpace" => 0xff08,
        "Tab" => 0xff09,
        "Return" => 0xff0d,
        "Pause" => 0xff13,
        "Break" => 0xff6b,
        "Escape" => 0xff1b,
        "Home" => 0xff50,
        "Left" => 0xff51,
        "Up" => 0xff52,
        "Right" => 0xff53,
        "Down" => 0xff54,
        "Prior" => 0xff55,
        "Next" => 0xff56,
        "End" => 0xff57,
        "Insert" => 0xff63,
        "Num_Lock" => 0xff7f,
        "KP_Enter" => 0xff8d,
        "KP_Multiply" => 0xffaa,
        "KP_Add" => 0xffab,
        "KP_Separator" => 0xffac,
        "KP_Subtract" => 0xffad,
        "KP_Decimal" => 0xffae,
        "KP_Divide" => 0xffaf,
        "Shift_L" => 0xffe1,
        "Shift_R" => 0xffe2,
        "Control_L" => 0xffe3,
        "Control_R" => 0xffe4,
        "Caps_Lock" => 0xffe5,
        "Alt_L" => 0xffe9,
        "Alt_R" => 0xffea,
        "Delete" => 0xffff,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_and_pause_are_break() {
        let map = Keymap { per: 1, min: 8, syms: vec![0xff13] };
        assert_eq!((map.line("kd", 8, 0), map.line("kd", 8, 4)), (Some("kd 19".into()), Some("kd 3".into())));
    }

    #[test]
    fn keymaps_of_wayland() {
        let text = r#"xkb_keycodes "x" {
	<AE01> = 10;
	<AC01> = 38;
	<KPDL> = 91;
	<UP> = 111;
};
xkb_symbols "x" {
	key <AE01> {	[ 0x31, 0x21, 0xb9 ] };
	key <AC01> {
		type= "ALPHABETIC",
		symbols[1]= [ a, A ],
		symbols[2]= [ b, B ]
	};
	key <KPDL> {	[ KP_Delete, KP_Decimal ] };
	key <UP> {
		symbols[1]= [ Up ],
		actions[1]= [ NoAction() ]
	};
};"#;
        let maps = Keymap::from_xkb(text);
        assert_eq!(maps.len(), 2);
        let press = |layout: usize, kc, state| {
            let mut lines = Vec::new();
            maps[layout].press(kc, state, &mut lines);
            lines.join(";")
        };
        assert_eq!(press(0, 10, 1), "kd 49;ch 33");
        assert_eq!(press(0, 38, 0), "kd 65;ch 97");
        assert_eq!(press(1, 38, 1), "kd 66;ch 66");
        assert_eq!(press(1, 10, 0), "kd 49;ch 49");
        assert_eq!(press(0, 38, 4), "kd 65");
        assert_eq!(press(0, 111, 0), "kd 38 72 0");
        assert!(press(0, 91, 0).starts_with("kd 46 83 0"));
        assert!(maps[0].repeats(38) && !maps[0].repeats(9));
    }
}
