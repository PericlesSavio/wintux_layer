//! The registry of Windows: keys, like folders, with values. Names ignore case.

use std::collections::BTreeMap;

#[derive(Default)]
pub struct Registry {
    /// By the whole path of the key, in lowercase.
    keys: BTreeMap<String, BTreeMap<String, Value>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    /// `REG_SZ`, `REG_DWORD` and others. Only the programs care.
    pub kind: u32,
    pub data: Vec<u8>,
}

/// The path of a key inside another one.
#[must_use]
pub fn join(parent: &str, name: &str) -> String {
    let names = name.split('\\').filter(|part| !part.is_empty());
    names.fold(parent.to_lowercase(), |path, part| path + "\\" + &part.to_lowercase())
}

impl Registry {
    #[must_use]
    pub fn exists(&self, path: &str) -> bool {
        self.keys.contains_key(path)
    }

    /// The name of one of the keys that are right inside of another one, counted from zero.
    #[must_use]
    pub fn child(&self, path: &str, index: usize) -> Option<&str> {
        let start = format!("{path}\\");
        let inside = self.keys.range(start.clone()..).map(|(key, _)| key).take_while(|key| key.starts_with(&start));
        inside.filter_map(|key| key.get(start.len()..)).filter(|name| !name.contains('\\')).nth(index)
    }

    /// Creates a key and the ones above it. Returns whether it did not exist.
    pub fn create(&mut self, path: &str) -> bool {
        let is_new = !self.exists(path);
        for (end, _) in path.match_indices('\\').chain([(path.len(), "")]) {
            self.keys.entry(path[..end].to_owned()).or_default();
        }
        is_new
    }

    /// `false` when there is no such key.
    pub fn set(&mut self, path: &str, name: &str, value: Value) -> bool {
        self.keys.get_mut(path).map(|values| values.insert(name.to_lowercase(), value)).is_some()
    }

    /// Returns whether the value was there.
    pub fn remove(&mut self, path: &str, name: &str) -> bool {
        self.keys.get_mut(path).and_then(|values| values.remove(&name.to_lowercase())).is_some()
    }

    #[must_use]
    /// Removes a key with its values. Returns whether it was there.
    pub fn remove_key(&mut self, path: &str) -> bool {
        self.keys.remove(path).is_some()
    }

    /// The name of one of the values of a key, by its number.
    pub fn value_name(&self, path: &str, index: usize) -> Option<&str> {
        self.keys.get(path)?.keys().nth(index).map(String::as_str)
    }

    pub fn get(&self, path: &str, name: &str) -> Option<&Value> {
        self.keys.get(path)?.get(&name.to_lowercase())
    }

    /// The keys and values as text, in the format of the files `.reg` of Windows.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{HEADER}\n");
        for (path, values) in &self.keys {
            text += &format!("\n[{}]\n", long_root(path));
            for (name, value) in values {
                let name = if name.is_empty() { "@".to_owned() } else { quoted(name) };
                text += &format!("{name}={}\n", value_text(value));
            }
        }
        text
    }

    /// The other way. A line that cannot be read stops it, with its number, counted from 1.
    pub fn from_text(text: &str) -> Result<Self, usize> {
        let mut registry = Self::default();
        let mut key = None;
        let mut lines = text.lines().enumerate();
        if lines.next().map(|(_, line)| line.trim_start_matches('\u{FEFF}').trim()) != Some(HEADER) {
            return Err(1);
        }
        for (index, line) in lines {
            let line = line.trim();
            let mut read = || -> Option<()> {
                if line.is_empty() || line.starts_with(';') {
                    return Some(());
                }
                if let Some(path) = line.strip_prefix('[').and_then(|line| line.strip_suffix(']')) {
                    let path = short_root(path)?;
                    registry.create(&path);
                    key = Some(path);
                    return Some(());
                }
                let (name, rest) =
                    if let Some(rest) = line.strip_prefix('@') { (String::new(), rest) } else { unquoted(line)? };
                let value = read_value(rest.strip_prefix('=')?)?;
                registry.set(key.as_ref()?, &name, value).then_some(())
            };
            read().ok_or(index + 1)?;
        }
        Ok(registry)
    }
}

const HEADER: &str = "REGEDIT4";
/// The names of the highest keys, short and long.
const ROOTS: [(&str, &str); 7] = [
    ("hkcr", "HKEY_CLASSES_ROOT"),
    ("hkcu", "HKEY_CURRENT_USER"),
    ("hklm", "HKEY_LOCAL_MACHINE"),
    ("hku", "HKEY_USERS"),
    ("hkpd", "HKEY_PERFORMANCE_DATA"),
    ("hkcc", "HKEY_CURRENT_CONFIG"),
    ("hkdd", "HKEY_DYN_DATA"),
];
const STRING: u32 = 1;
const NUMBER: u32 = 4;

fn long_root(path: &str) -> String {
    let (root, rest) = path.split_once('\\').unwrap_or((path, ""));
    let root = ROOTS.iter().find(|(short, _)| *short == root).map_or(root, |(_, long)| long);
    if rest.is_empty() { root.to_owned() } else { format!("{root}\\{rest}") }
}

fn short_root(path: &str) -> Option<String> {
    let (root, rest) = path.split_once('\\').unwrap_or((path, ""));
    let (short, _) =
        ROOTS.iter().find(|(short, long)| root.eq_ignore_ascii_case(long) || root.eq_ignore_ascii_case(short))?;
    Some(join(short, rest))
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A quoted text at the start of a line, and what follows it.
fn unquoted(line: &str) -> Option<(String, &str)> {
    let mut text = String::new();
    let mut characters = line.strip_prefix('"')?.char_indices();
    while let Some((index, character)) = characters.next() {
        match character {
            '"' => return Some((text, &line[index + 2..])),
            '\\' => text.push(characters.next()?.1),
            _ => text.push(character),
        }
    }
    None
}

/// Texts of plain characters are written as texts, and numbers as numbers; the rest as bytes.
fn value_text(value: &Value) -> String {
    match (value.kind, value.data.as_slice()) {
        (STRING, [text @ .., 0]) if text.iter().all(|&byte| (b' '..=b'~').contains(&byte)) => {
            quoted(&String::from_utf8_lossy(text))
        }
        (NUMBER, &[a, b, c, d]) => format!("dword:{:08x}", u32::from_le_bytes([a, b, c, d])),
        (kind, data) => {
            let bytes: Vec<String> = data.iter().map(|byte| format!("{byte:02x}")).collect();
            format!("hex({kind:x}):{}", bytes.join(","))
        }
    }
}

fn read_value(text: &str) -> Option<Value> {
    if text.starts_with('"') {
        let (text, rest) = unquoted(text)?;
        let mut data = text.into_bytes();
        data.push(0);
        return rest.is_empty().then_some(Value { kind: STRING, data });
    }
    if let Some(number) = text.strip_prefix("dword:") {
        let number = u32::from_str_radix(number, 16).ok()?;
        return Some(Value { kind: NUMBER, data: number.to_le_bytes().to_vec() });
    }
    let (kind, bytes) = text.strip_prefix("hex(")?.split_once("):")?;
    let kind = u32::from_str_radix(kind, 16).ok()?;
    let data = if bytes.is_empty() {
        Vec::new()
    } else {
        bytes.split(',').map(|byte| u8::from_str_radix(byte.trim(), 16).ok()).collect::<Option<_>>()?
    };
    Some(Value { kind, data })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_ignore_case_and_keys_bring_the_ones_above() {
        let mut registry = Registry::default();
        let path = join("HKLM", "Software\\Game\\1.0\\");
        assert_eq!(path, "hklm\\software\\game\\1.0");
        assert!(registry.create(&path) && !registry.create(&path));
        assert!(registry.exists("hklm") && registry.exists(&join("hklm", "SOFTWARE")));
        let value = Value { kind: 4, data: vec![1, 0, 0, 0] };
        assert!(registry.set(&path, "Volume", value.clone()) && !registry.set("other", "x", value.clone()));
        assert_eq!(registry.get(&path, "VOLUME"), Some(&value));
        assert_eq!(registry.get(&path, "other"), None);
    }

    #[test]
    fn registry_is_kept_as_text() {
        let mut registry = Registry::default();
        let path = join("hklm", "Software\\Game");
        registry.create(&path);
        registry.create(&join("hkcu", "Empty"));
        let set = |registry: &mut Registry, name, kind, data: &[u8]| {
            registry.set(&path, name, Value { kind, data: data.to_vec() })
        };
        set(&mut registry, "Number", 4, &[3, 0, 0, 0]);
        set(&mut registry, "Path", 1, b"C:\\\"Game\"\0");
        set(&mut registry, "", 1, b"caf\xE9\0");
        set(&mut registry, "Bytes", 3, &[]);
        let text = registry.to_text();
        assert_eq!(
            text,
            "REGEDIT4\n\n[HKEY_CURRENT_USER]\n\n[HKEY_CURRENT_USER\\empty]\n\n[HKEY_LOCAL_MACHINE]\n\n\
             [HKEY_LOCAL_MACHINE\\software]\n\n[HKEY_LOCAL_MACHINE\\software\\game]\n@=hex(1):63,61,66,e9,00\n\
             \"bytes\"=hex(3):\n\"number\"=dword:00000003\n\"path\"=\"C:\\\\\\\"Game\\\"\"\n"
        );
        let read = Registry::from_text(&text).expect("its own text");
        assert_eq!(read.to_text(), text);
        assert!(read.exists("hkcu\\empty"));
        // As Windows writes them, and what cannot be read.
        let windows =
            "REGEDIT4\r\n\r\n; a note\r\n[HKEY_LOCAL_MACHINE\\Software\\Game]\r\n\"Number\"=dword:0000000A\r\n";
        let read = Registry::from_text(windows).expect("a file of Windows");
        assert_eq!(read.get("hklm\\software\\game", "NUMBER"), Some(&Value { kind: 4, data: vec![10, 0, 0, 0] }));
        assert_eq!(Registry::from_text("REGEDIT4\n\"x\"=dword:1\n").err(), Some(2));
        assert_eq!(Registry::from_text("REGEDIT4\n[HKEY_NOWHERE]\n").err(), Some(2));
        assert_eq!(Registry::from_text("[HKEY_CURRENT_USER]\n").err(), Some(1));
        assert_eq!(Registry::from_text("REGEDIT4\n[hkcu]\n\"x\"=dword:zz\n").err(), Some(3));
    }

    #[test]
    fn damaged_text_never_panics() {
        crate::random::for_each_seed(500, |random| {
            let pieces =
                ["REGEDIT4\n", "[", "]", "hkcu", "\\", "\"", "=", "@", "dword:", "hex(", "):", ",", "0", "\n", "é"];
            let text: String = (0..random.below(30)).map(|_| pieces[random.below(15) as usize]).collect();
            let _ = Registry::from_text(&text);
        });
    }

    #[test]
    fn finds_the_keys_right_inside_of_another_one() {
        let mut registry = Registry::default();
        for path in ["hklm\\a\\c\\d", "hklm\\a\\b", "hklm\\ab"] {
            registry.create(path);
        }
        let names = [0, 1, 2].map(|index| registry.child("hklm\\a", index));
        assert_eq!(names, [Some("b"), Some("c"), None]);
    }
}
