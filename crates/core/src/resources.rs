//! What a program carries inside its file: texts, shortcuts and its version. Layout from Microsoft's "PE Format"
//! ("The .rsrc Section") and, for each kind, from its documentation of resource structures.
//!
//! The program may be a file or already be in memory, so every function receives how to read four bytes at an address
//! relative to its base.

use std::ops::Range;

/// The kinds in use.
pub const BITMAP: u32 = 2;
pub const ICON: u32 = 3;
pub const MENU: u32 = 4;
pub const STRING: u32 = 6;
pub const ACCELERATOR: u32 = 9;
/// The list of the sizes and colors of an icon, each one an `ICON`.
pub const ICONS: u32 = 14;
pub const VERSION: u32 = 16;

/// Set when an entry leads to another table instead of to the data.
const IS_TABLE: u32 = 0x8000_0000;

/// What a kind or a resource is known by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Name {
    Number(u32),
    /// In any case.
    Text(String),
}

/// Finds the description of a resource: the address of its data and its size. The first language is the one used.
pub fn describe(root: u32, kind: &Name, name: &Name, read: impl Fn(u32) -> Option<u32>) -> Option<u32> {
    describe_one(root, kind, Some(name), read)
}

/// The numbers of the resources of a kind. The ones known by a text are left out.
pub fn numbers(root: u32, kind: u32, read: impl Fn(u32) -> Option<u32>) -> Vec<u32> {
    const MOST: u32 = 0x1000;
    let entries = |table: u32| {
        let counts = read(table.checked_add(12)?)?;
        let count = ((counts & 0xFFFF) + (counts >> 16)).min(MOST);
        let entry =
            |index: u32| Some((read(table.checked_add(16 + index * 8)?)?, read(table.checked_add(20 + index * 8)?)?));
        (0..count).map(entry).collect::<Option<Vec<_>>>()
    };
    let kinds = entries(root).unwrap_or_default();
    let found = kinds.into_iter().find(|&(id, to)| id == kind && to & IS_TABLE != 0);
    let list = found.and_then(|(_, to)| entries(root.checked_add(to & !IS_TABLE)?)).unwrap_or_default();
    list.into_iter().map(|(id, _)| id).filter(|id| id & IS_TABLE == 0).collect()
}

/// As `describe`, or the first one of its kind without a name.
fn describe_one(root: u32, kind: &Name, name: Option<&Name>, read: impl Fn(u32) -> Option<u32>) -> Option<u32> {
    let is_text = |entry: u32, wanted: &str| {
        let start = (entry & IS_TABLE != 0).then(|| root.checked_add(entry & !IS_TABLE)).flatten()?;
        let length = read(start)? & 0xFFFF;
        let units: Option<Vec<u16>> =
            (0..length).map(|index| Some((read(start.checked_add(index * 2)?)? >> 16) as u16)).collect();
        Some(String::from_utf16_lossy(&units?).eq_ignore_ascii_case(wanted))
    };
    // From a table to what the entry that is wanted leads to.
    let next = |table: u32, wanted: Option<&Name>| {
        let counts = read(table.checked_add(12)?)?;
        let (named, numbered) = (counts & 0xFFFF, counts >> 16);
        let entries = table.checked_add(16)?;
        let id = |index: u32| entries.checked_add(index * 8).and_then(&read);
        // The ones known by a text come first.
        let index = match wanted {
            None => (named + numbered > 0).then_some(0)?,
            Some(Name::Number(wanted)) => (named..named + numbered).find(|&index| id(index) == Some(*wanted))?,
            Some(Name::Text(wanted)) => {
                (0..named).find(|&index| id(index).and_then(|entry| is_text(entry, wanted)) == Some(true))?
            }
        };
        read(entries.checked_add(index * 8 + 4)?)
    };
    let table = |entry: u32| (entry & IS_TABLE != 0).then(|| root.checked_add(entry & !IS_TABLE)).flatten();
    let names = table(next(root, Some(kind))?)?;
    let languages = table(next(names, name)?)?;
    let entry = next(languages, None)?;
    if entry & IS_TABLE != 0 {
        return None;
    }
    root.checked_add(entry)
}

/// Finds a resource known by numbers, and returns where its data is.
pub fn find(root: u32, kind: u32, name: u32, read: impl Fn(u32) -> Option<u32>) -> Option<Range<u32>> {
    find_one(root, kind, Some(name), read)
}

/// Finds the first resource of a kind, and returns where its data is.
pub fn find_first(root: u32, kind: u32, read: impl Fn(u32) -> Option<u32>) -> Option<Range<u32>> {
    find_one(root, kind, None, read)
}

fn find_one(root: u32, kind: u32, name: Option<u32>, read: impl Fn(u32) -> Option<u32>) -> Option<Range<u32>> {
    let description = describe_one(root, &Name::Number(kind), name.map(Name::Number).as_ref(), &read)?;
    let start = read(description)?;
    Some(start..start.checked_add(read(description.checked_add(4)?)?)?)
}

/// Texts are kept in groups of sixteen: the name of the group where one is.
pub fn string_group(number: u16) -> u32 {
    u32::from(number / 16) + 1
}

/// Finds a text in the data of its group. Each one has its length before it.
pub fn string(group: &[u8], number: u16) -> Option<String> {
    let mut units = group.as_chunks::<2>().0.iter().map(|&bytes| u16::from_le_bytes(bytes));
    for _ in 0..number % 16 {
        let length = usize::from(units.next()?);
        if let Some(last) = length.checked_sub(1) {
            units.nth(last)?;
        }
    }
    let length = usize::from(units.next()?);
    let text: Vec<u16> = units.take(length).collect();
    (text.len() == length && length > 0).then(|| String::from_utf16_lossy(&text))
}

/// A combination of keys that means a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    /// A key, when `is_key`, or else a character.
    pub code: u16,
    pub command: u16,
    pub is_key: bool,
    pub with_shift: bool,
    pub with_control: bool,
    pub with_alt: bool,
}

/// Reads an entry of a table of shortcuts, and whether it is the last one.
pub fn shortcut([flags, code, command]: [u16; 3]) -> (Shortcut, bool) {
    let has = |flag: u16| flags & flag != 0;
    let shortcut = Shortcut {
        code,
        command,
        is_key: has(0x01),
        with_shift: has(0x04),
        with_control: has(0x08),
        with_alt: has(0x10),
    };
    (shortcut, has(0x80))
}

/// A text of the version of a program, such as `ProductName`, from the whole resource with the version. Each text is
/// its name and then its value, in UTF-16, both ending with a zero, the value at a multiple of four bytes.
#[must_use]
pub fn version_text(version: &[u8], name: &str) -> Option<String> {
    let key: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let start = version.windows(key.len()).position(|window| window == key.as_slice())? + key.len();
    let words =
        version.get(start.next_multiple_of(4)..)?.as_chunks::<2>().0.iter().map(|&pair| u16::from_le_bytes(pair));
    let value: Vec<u16> = words.take_while(|&word| word != 0).collect();
    String::from_utf16(&value).ok().filter(|value| !value.is_empty())
}

/// An entry of a menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    /// As written, with the `&` that marks the letter of its key. A line between entries has none.
    pub text: String,
    /// Whether it is checked, grayed or disabled, as in the flags of Windows.
    pub state: u16,
    pub action: Action,
}

/// What an entry of a menu does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Sends the number of its command.
    Command(u16),
    /// Opens another menu.
    Opens(Vec<MenuItem>),
}

/// The flags of an entry, in its description.
const GRAYED: u16 = 0x01;
const DISABLED: u16 = 0x02;
const CHECKED: u16 = 0x08;
const OPENS_MENU: u16 = 0x10;
const LAST: u16 = 0x80;

/// The entries of the description of a menu (`MENUITEMTEMPLATE`), in order. `None` when the description ends before its
/// last entry, or is of the extended kind.
#[must_use]
pub fn menu_items(data: &[u8]) -> Option<Vec<MenuItem>> {
    let mut units = data.as_chunks::<2>().0.iter().map(|&bytes| u16::from_le_bytes(bytes));
    // The version and the size of the header, which are zero.
    if (units.next()?, units.next()?) != (0, 0) {
        return None;
    }
    entries(&mut units, 0)
}

/// The entries of one menu, with those of the menus that open from it.
fn entries(units: &mut impl Iterator<Item = u16>, depth: u32) -> Option<Vec<MenuItem>> {
    /// More than any program has: a damaged description stops here.
    const DEEPEST: u32 = 16;
    if depth > DEEPEST {
        return None;
    }
    let mut items = Vec::new();
    loop {
        let flags = units.next()?;
        let command = if flags & OPENS_MENU == 0 { Some(units.next()?) } else { None };
        let mut text = Vec::new();
        loop {
            match units.next()? {
                0 => break,
                unit => text.push(unit),
            }
        }
        items.push(MenuItem {
            text: String::from_utf16_lossy(&text),
            state: flags & (GRAYED | DISABLED | CHECKED),
            action: match command {
                Some(command) => Action::Command(command),
                None => Action::Opens(entries(units, depth + 1)?),
            },
        });
        if flags & LAST != 0 {
            return Some(items);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::u32_at;
    use crate::random::for_each_seed;

    /// A menu with two entries at the top: one that opens a menu with two commands, the second one checked, and a
    /// command that is grayed.
    fn menu() -> Vec<u8> {
        let mut data = vec![0, 0, 0, 0];
        let mut add = |flags: u16, command: Option<u16>, text: &str| {
            data.extend(flags.to_le_bytes());
            if let Some(command) = command {
                data.extend(command.to_le_bytes());
            }
            data.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        };
        add(0x10, None, "&File");
        add(0, Some(101), "New");
        add(0x88, Some(102), "Sound");
        add(0x81, Some(200), "Exit");
        data
    }

    #[test]
    fn menus_are_read_with_their_states_and_places() {
        let at = |text: &str, state, action| MenuItem { text: text.to_owned(), state, action };
        let file = vec![at("New", 0, Action::Command(101)), at("Sound", 8, Action::Command(102))];
        assert_eq!(
            menu_items(&menu()),
            Some(vec![at("&File", 0, Action::Opens(file)), at("Exit", 1, Action::Command(200))])
        );
        assert!(menu_items(&menu()[..menu().len() - 2]).is_none());
    }

    #[test]
    fn texts_of_the_version_are_found_by_their_name() {
        let utf16 = |text: &str| text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        // A header of six bytes, a name of 24 that ends at 30, two bytes to reach 32, and the value.
        let mut version = vec![9; 6];
        version.extend(utf16("ProductName"));
        version.extend([0, 0]);
        version.extend(utf16("Age of Empires"));
        version.extend(utf16("Comments"));
        assert_eq!(version_text(&version, "ProductName").as_deref(), Some("Age of Empires"));
        assert_eq!(version_text(&version, "CompanyName"), None);
        assert_eq!(version_text(&version[..30], "ProductName"), None);
    }

    /// The three levels of tables, for the resource 5 of the kinds "Ab" and 6, at the address 8.
    fn file() -> Vec<u8> {
        let mut words = vec![0; 2];
        // Each table: four words, with the counts in the last one, and the entries.
        words.extend([0, 0, 0, 1 << 16 | 1, 0x8000_0060, 0x8000_0020, 6, 0x8000_0020]);
        words.extend([0, 0, 0, 1 << 16 | 1, 0x8000_0000, 0, 5, 0x8000_0040]);
        words.extend([0, 0, 0, 1 << 16, 0x409, 0x58]);
        // The address and the size of the data, and the text.
        words.extend([0x200, 0x30, 0x41_0002, 0x42]);
        assert_eq!(words.len(), 28);
        words.iter().flat_map(|word: &u32| word.to_le_bytes()).collect()
    }

    #[test]
    fn resource_is_found_by_its_numbers() {
        let file = file();
        let find = |kind, name| find(8, kind, name, |rva| u32_at(&file, rva).ok());
        assert_eq!(find(6, 5), Some(0x200..0x230));
        assert_eq!(find(6, 4), None);
        assert_eq!(find(7, 5), None);
        let text =
            |kind: &str| describe(8, &Name::Text(kind.to_owned()), &Name::Number(5), |rva| u32_at(&file, rva).ok());
        assert_eq!((text("aB"), text("A"), text("ABC")), (Some(0x60), None, None));
    }

    #[test]
    fn damaged_tables_never_panic() {
        for_each_seed(20_000, |random| {
            let mut file = file();
            for _ in 0..=random.below(4) {
                let place = random.below(112) as usize;
                file[place] = random.byte();
            }
            let _ = find(random.size(), 6, 5, |rva| u32_at(&file, rva).ok());
            let _ = find(8, 6, 5, |rva| u32_at(&file, rva).ok());
            let _ = describe(8, &Name::Text("ab".to_owned()), &Name::Number(5), |rva| u32_at(&file, rva).ok());
            let _ = string(&file, u16::from(random.byte()));
        });
    }

    #[test]
    fn text_is_found_in_its_group() {
        let units: Vec<u16> = [2, 0x4F, 0xE1, 0, 1, 0x21, 3, 0x41].to_vec();
        let group: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        assert_eq!((string_group(0), string_group(15), string_group(16)), (1, 1, 2));
        assert_eq!(string(&group, 32), Some("Oá".to_owned()));
        assert_eq!(string(&group, 33), None);
        assert_eq!(string(&group, 34), Some("!".to_owned()));
        // The group ends in the middle of this one.
        assert_eq!(string(&group, 35), None);
    }
}
