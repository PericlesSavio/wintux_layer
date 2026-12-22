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

    #[must_use]
    pub fn get(&self, path: &str, name: &str) -> Option<&Value> {
        self.keys.get(path)?.get(&name.to_lowercase())
    }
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
}
