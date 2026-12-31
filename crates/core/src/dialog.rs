//! The dialog boxes that programs carry among their resources (`DLGTEMPLATE` and `DLGTEMPLATEEX`). Only what a simple
//! box needs is read: its title, its texts and its push buttons.

use std::collections::BTreeMap;

use crate::bytes::{self, OutOfBounds};

pub const KIND: u32 = 5;
/// Buttons that end most boxes, and the answer when the user closes one.
pub const OK: u16 = 1;
pub const CANCEL: u16 = 2;

#[derive(Debug, PartialEq, Eq)]
pub struct Template {
    pub style: u32,
    pub title: String,
    pub items: Vec<Item>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Item {
    pub id: u16,
    pub kind: Kind,
    /// What it looks like and does, as the style of a window.
    pub style: u32,
    pub text: String,
    /// From the top and from the left, in the units of the box: the order in which people read.
    pub place: (i16, i16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Button {
        is_default: bool,
    },
    Text,
    /// A field to write in.
    Field,
    /// Lists, check boxes and the like.
    Other,
}

impl Item {
    #[must_use]
    pub const fn is_visible(&self) -> bool {
        self.style & WS_VISIBLE != 0
    }
}

/// The texts of a box that are seen, together. When some are side by side, as in a table, each row is a line.
#[must_use]
pub fn whole_text(items: &[Item]) -> String {
    let shown =
        items.iter().filter(|item| item.kind == Kind::Text && item.is_visible() && !item.text.trim().is_empty());
    let mut rows: BTreeMap<i16, Vec<&Item>> = BTreeMap::new();
    let mut texts = Vec::new();
    for item in shown {
        rows.entry(item.place.0).or_default().push(item);
        texts.push(item.text.trim());
    }
    if rows.values().all(|row| row.len() == 1) {
        return texts.join("\n\n");
    }
    let line = |mut row: Vec<&Item>| {
        row.sort_by_key(|item| item.place.1);
        row.into_iter().map(|item| item.text.trim()).collect::<Vec<_>>().join("    ")
    };
    rows.into_values().map(line).collect::<Vec<_>>().join("\n")
}

const WS_VISIBLE: u32 = 0x1000_0000;
const BUTTON: u16 = 0x80;
const EDIT: u16 = 0x81;
const STATIC: u16 = 0x82;
/// `DS_SETFONT`: the name of a font comes after the title.
const WITH_FONT: u32 = 0x40;

struct Reader<'a> {
    data: &'a [u8],
    at: u32,
}

impl Reader<'_> {
    fn u16(&mut self) -> Result<u16, OutOfBounds> {
        let value = bytes::u16_at(self.data, self.at)?;
        self.at += 2;
        Ok(value)
    }

    fn u32(&mut self) -> Result<u32, OutOfBounds> {
        let value = bytes::u32_at(self.data, self.at)?;
        self.at += 4;
        Ok(value)
    }

    /// The place of an item, whose size is not used.
    fn place(&mut self) -> Result<(i16, i16), OutOfBounds> {
        let (left, top) = (self.u16()?.cast_signed(), self.u16()?.cast_signed());
        self.skip(4)?;
        Ok((top, left))
    }

    fn skip(&mut self, size: u32) -> Result<(), OutOfBounds> {
        self.at = bytes::slice(self.data, self.at, size).map(|_| self.at + size)?;
        Ok(())
    }

    fn align(&mut self) {
        self.at = self.at.next_multiple_of(4);
    }

    /// A text, a number in the place of one, or nothing.
    fn name(&mut self) -> Result<Name, OutOfBounds> {
        match self.u16()? {
            0 => Ok(Name::Text(String::new())),
            0xFFFF => Ok(Name::Number(self.u16()?)),
            first => {
                let mut units = vec![first];
                loop {
                    match self.u16()? {
                        0 => break,
                        unit => units.push(unit),
                    }
                }
                Ok(Name::Text(String::from_utf16_lossy(&units)))
            }
        }
    }
}

enum Name {
    Number(u16),
    Text(String),
}

impl Name {
    fn text(self) -> String {
        match self {
            Self::Text(text) => text,
            Self::Number(_) => String::new(),
        }
    }
}

/// Reads the box, or tells where it ends before it should.
pub fn read(data: &[u8]) -> Result<Template, OutOfBounds> {
    let mut reader = Reader { data, at: 0 };
    let is_extended = bytes::u32_at(data, 0)? == 0xFFFF_0001;
    let (box_style, count) = if is_extended {
        reader.skip(12)?;
        let style = reader.u32()?;
        (style, reader.u16()?)
    } else {
        let style = reader.u32()?;
        reader.skip(4)?;
        (style, reader.u16()?)
    };
    // Where and how large: what the desktop decides here.
    reader.skip(8)?;
    let (_menu, _class, title) = (reader.name()?, reader.name()?, reader.name()?.text());
    if box_style & WITH_FONT != 0 {
        reader.skip(if is_extended { 6 } else { 2 })?;
        reader.name()?;
    }
    let mut items = Vec::new();
    for _ in 0..count {
        reader.align();
        let (style, place, id) = if is_extended {
            reader.skip(8)?;
            (reader.u32()?, reader.place()?, reader.u32()?)
        } else {
            let style = reader.u32()?;
            reader.skip(4)?;
            (style, reader.place()?, u32::from(reader.u16()?))
        };
        let kind = match reader.name()? {
            Name::Number(BUTTON) => button(style),
            Name::Number(EDIT) => Kind::Field,
            Name::Number(STATIC) => text(style),
            Name::Text(class) if class.eq_ignore_ascii_case("button") => button(style),
            Name::Text(class) if class.eq_ignore_ascii_case("edit") => Kind::Field,
            Name::Text(class) if class.eq_ignore_ascii_case("static") => text(style),
            _ => Kind::Other,
        };
        let text = reader.name()?.text();
        let extra = reader.u16()?;
        reader.skip(u32::from(extra))?;
        // Only the lower half is used, as in Windows.
        items.push(Item { id: u16::try_from(id & 0xFFFF).unwrap_or(0), kind, style, text, place });
    }
    Ok(Template { style: box_style, title, items })
}

/// All that a template says, for a box that is made of windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Whole {
    pub style: u32,
    pub extended_style: u32,
    /// Left, top, width and height, in units that follow the size of the letters.
    pub place: [i16; 4],
    pub class: ClassName,
    pub title: String,
    /// The size in points, the weight and the name.
    pub font: Option<(u16, u16, String)>,
    pub controls: Vec<Control>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub style: u32,
    pub extended_style: u32,
    pub id: u32,
    pub place: [i16; 4],
    pub class: ClassName,
    pub text: ClassName,
}

/// A class, or what is in a control: a text, or the number of something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClassName {
    Number(u16),
    Text(String),
}

impl From<Name> for ClassName {
    fn from(name: Name) -> Self {
        match name {
            Name::Number(number) => Self::Number(number),
            Name::Text(text) => Self::Text(text),
        }
    }
}

impl Whole {
    /// Whether the program draws the whole box by itself: its buttons, and the frame, as it is a window of its own with
    /// no title. Boxes with a title and one such button are common, as the options in the extensions of Clickteam.
    #[must_use]
    pub fn is_drawn_by_program(&self) -> bool {
        const OWN: u32 = 0xB;
        const CHILD: u32 = 0x4000_0000;
        const TITLE: u32 = 0x00C0_0000;
        if self.style & CHILD != 0 || self.style & TITLE == TITLE {
            return false;
        }
        let is_button = |class: &ClassName| match class {
            ClassName::Number(number) => *number == BUTTON,
            ClassName::Text(text) => text.eq_ignore_ascii_case("button"),
        };
        self.controls.iter().any(|control| control.style & 0xF == OWN && is_button(&control.class))
    }
}

/// Reads all of a template.
pub fn read_whole(data: &[u8]) -> Result<Whole, OutOfBounds> {
    let mut reader = Reader { data, at: 0 };
    let is_extended = bytes::u32_at(data, 0)? == 0xFFFF_0001;
    let styles = |reader: &mut Reader| -> Result<(u32, u32), OutOfBounds> {
        if is_extended {
            reader.skip(4)?;
            let extended_style = reader.u32()?;
            Ok((reader.u32()?, extended_style))
        } else {
            Ok((reader.u32()?, reader.u32()?))
        }
    };
    let place = |reader: &mut Reader| -> Result<[i16; 4], OutOfBounds> {
        let mut place = [0; 4];
        for side in &mut place {
            *side = reader.u16()?.cast_signed();
        }
        Ok(place)
    };
    if is_extended {
        reader.skip(4)?;
    }
    let (style, extended_style) = styles(&mut reader)?;
    let count = reader.u16()?;
    let size = place(&mut reader)?;
    let (_menu, class, title) = (reader.name()?, reader.name()?, reader.name()?.text());
    let mut font = None;
    if style & WITH_FONT != 0 {
        let points = reader.u16()?;
        let weight = if is_extended { reader.u16()? } else { 400 };
        if is_extended {
            reader.skip(2)?;
        }
        font = Some((points, weight, reader.name()?.text()));
    }
    let mut controls = Vec::new();
    for _ in 0..count {
        reader.align();
        let (style, extended_style) = styles(&mut reader)?;
        let place = place(&mut reader)?;
        let id = if is_extended { reader.u32()? } else { u32::from(reader.u16()?) };
        let (class, text) = (reader.name()?.into(), reader.name()?.into());
        let extra = reader.u16()?;
        reader.skip(u32::from(extra))?;
        controls.push(Control { style, extended_style, id, place, class, text });
    }
    Ok(Whole { style, extended_style, place: size, class: class.into(), title, font, controls })
}

fn button(style: u32) -> Kind {
    match style & 0xF {
        0 => Kind::Button { is_default: false },
        1 => Kind::Button { is_default: true },
        _ => Kind::Other,
    }
}

/// Text on the left, in the middle or on the right; the others are pictures and frames.
fn text(style: u32) -> Kind {
    if style & 0x1F <= 2 { Kind::Text } else { Kind::Other }
}

/// What a button says, without the `&` that marks the letter of its key.
#[must_use]
pub fn label(text: &str) -> String {
    let mut label = String::new();
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '&' => label.extend(letters.next()),
            _ => label.push(letter),
        }
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    fn align(data: &mut Vec<u8>) {
        data.resize(data.len().next_multiple_of(4), 0);
    }

    /// A box as the resource compilers write it: title, font, and its items.
    fn template(items: &[(u32, u16, u16, &str)]) -> Vec<u8> {
        let mut data = [0x80C8_00C0u32.to_le_bytes(), 0u32.to_le_bytes()].concat();
        data.extend(u16::try_from(items.len()).unwrap().to_le_bytes());
        data.extend([0; 8]);
        data.extend([0, 0, 0, 0]);
        data.extend(utf16("Data File Error"));
        data.extend(8u16.to_le_bytes());
        data.extend(utf16("MS Sans Serif"));
        for &(style, id, class, text) in items {
            align(&mut data);
            data.extend(style.to_le_bytes());
            data.extend([0; 12]);
            data.extend(id.to_le_bytes());
            data.extend([0xFF, 0xFF]);
            data.extend(class.to_le_bytes());
            data.extend(utf16(text));
            data.extend([0, 0]);
        }
        data
    }

    fn items() -> [(u32, u16, u16, &'static str); 4] {
        [
            (0x5001_0001, 1, BUTTON, "OK"),
            (0x5001_0000, 2, BUTTON, "&Sair"),
            (0x5002_0000, 0xFFFF, STATIC, "Por favor verifique o disco."),
            (0x5001_0003, 3, BUTTON, "Marque"),
        ]
    }

    #[test]
    fn texts_side_by_side_are_a_table() {
        let item = |place, text: &str, style| Item { id: 1, kind: Kind::Text, style, text: text.to_owned(), place };
        let shown = |place, text| item(place, text, WS_VISIBLE);
        let apart = [shown((20, 0), "One"), shown((8, 5), " Two ")];
        assert_eq!(whole_text(&apart), "One\n\nTwo");
        let table = [
            shown((7, 49), "Name"),
            shown((7, 13), "Rank"),
            shown((31, 13), "1"),
            item((31, 30), "hidden", 0),
            shown((31, 49), "Ana"),
            shown((47, 49), ""),
        ];
        assert_eq!(whole_text(&table), "Rank    Name\n1    Ana");
    }

    #[test]
    fn box_has_its_title_texts_and_buttons() {
        let found = read(&template(&items())).unwrap();
        assert_eq!(found.title, "Data File Error");
        let kinds: Vec<(u16, Kind)> = found.items.iter().map(|item| (item.id, item.kind)).collect();
        assert_eq!(
            kinds,
            [
                (1, Kind::Button { is_default: true }),
                (2, Kind::Button { is_default: false }),
                (0xFFFF, Kind::Text),
                (3, Kind::Other)
            ]
        );
        assert_eq!(found.items[2].text, "Por favor verifique o disco.");
    }

    #[test]
    fn extended_box_is_read_too() {
        let mut data = [&[1, 0, 0xFF, 0xFF][..], &[0; 8], &0x80C8_0080u32.to_le_bytes(), &1u16.to_le_bytes()].concat();
        data.extend([0; 8]);
        data.extend([0, 0, 0, 0]);
        data.extend(utf16("Ext"));
        align(&mut data);
        data.extend([0; 8]);
        data.extend(1u32.to_le_bytes());
        data.extend([7, 0, 9, 0, 0, 0, 0, 0]);
        data.extend(70_002u32.to_le_bytes());
        data.extend(utf16("Button"));
        data.extend(utf16("Go"));
        data.extend([0, 0]);
        let found = read(&data).unwrap();
        assert_eq!(found.title, "Ext");
        let kind = Kind::Button { is_default: true };
        assert_eq!(found.items, [Item { id: 4466, kind, style: 1, text: "Go".to_owned(), place: (9, 7) }]);
    }

    #[test]
    fn label_loses_the_mark_of_its_key() {
        assert_eq!(label("&Sair"), "Sair");
        assert_eq!(label("Salvar && sair"), "Salvar & sair");
        assert_eq!(label("Fim&"), "Fim");
    }

    /// Whatever is wrong in the box, reading it ends, without a panic.
    #[test]
    fn damaged_boxes_never_panic() {
        let data = template(&items());
        for_each_seed(3_000, |random| {
            let mut data = data.clone();
            for _ in 0..=random.below(6) {
                let at = random.below(u32::try_from(data.len()).unwrap()) as usize;
                data[at] = random.byte();
            }
            data.truncate(random.below(u32::try_from(data.len()).unwrap() + 1) as usize);
            let _ = read(&data);
        });
    }

    #[test]
    fn reads_all_of_a_box() {
        const OWN: u32 = 0x5000_000B;
        let mut data = template(&[(0x5000_0000, 5, 0x82, "Name:"), (OWN, 6, 0x80, "Save")]);
        let whole = read_whole(&data).expect("a whole box");
        assert_eq!((whole.title.as_str(), whole.controls.len()), ("Data File Error", 2));
        assert_eq!(whole.font.as_ref().map(|(points, _, name)| (*points, name.as_str())), Some((8, "MS Sans Serif")));
        let save = &whole.controls[1];
        assert_eq!((save.id, &save.class, &save.text), (6, &ClassName::Number(0x80), &ClassName::Text("Save".into())));
        let is_drawn = |data: &[u8]| read_whole(data).expect("a whole box").is_drawn_by_program();
        let mut usual = template(&[(0x5000_0000, 5, 0x82, "Name:"), (0x5000_0001, 6, 0x80, "Save")]);
        // Of its own without a title, with a title, and inside another one.
        for (style, expected) in [(0x8200_0040_u32, true), (0x90C0_00C0, false), (0x4000_0040, false)] {
            data[..4].copy_from_slice(&style.to_le_bytes());
            usual[..4].copy_from_slice(&style.to_le_bytes());
            assert_eq!(is_drawn(&data), expected, "{style:#x}");
            assert!(!is_drawn(&usual), "{style:#x}");
        }
        for end in 0..data.len() {
            let _ = read_whole(&data[..end]);
        }
    }
}
