//! Menus: reading RT_MENU resources and the process menu table.

use std::collections::BTreeMap;
use std::sync::Mutex;

pub const MF_GRAYED: u32 = 0x01;
pub const MF_DISABLED: u32 = 0x02;
pub const MF_CHECKED: u32 = 0x08;
pub const MF_POPUP: u32 = 0x10;
pub const MF_END: u32 = 0x80;
pub const MF_BYPOSITION: u32 = 0x400;
pub const MF_SEPARATOR: u32 = 0x800;

#[derive(Clone)]
pub struct Item {
    pub id: u32,
    pub text: String,
    pub flags: u32,
    /// Submenu (HMENU) when it is a popup.
    pub sub: u32,
}

static MENUS: Mutex<BTreeMap<u32, Vec<Item>>> = Mutex::new(BTreeMap::new());
static NEXT: Mutex<u32> = Mutex::new(0x9000);

pub fn add(items: Vec<Item>) -> u32 {
    let mut all = MENUS.lock().unwrap();
    let h = super::next_handle(&mut NEXT.lock().unwrap(), 0x9000, |h| all.contains_key(&h));
    if h != 0 {
        all.insert(h, items);
    }
    h
}

/// Deletes a menu and its submenus.
pub fn remove(h: u32) {
    let items = MENUS.lock().unwrap().remove(&h).unwrap_or_default();
    items.iter().filter(|i| i.sub != 0).for_each(|i| remove(i.sub));
}

pub fn exists(h: u32) -> bool {
    MENUS.lock().unwrap().contains_key(&h)
}

pub fn items(h: u32) -> Vec<Item> {
    MENUS.lock().unwrap().get(&h).cloned().unwrap_or_default()
}

/// Puts `item` before another one (by position or number), or at the end when that one does not exist.
pub fn insert(menu: u32, before: u32, by_pos: bool, item: Item) -> bool {
    let mut all = MENUS.lock().unwrap();
    let at = |items: &[Item]| {
        if by_pos {
            Some(before as usize).filter(|i| *i < items.len())
        } else {
            items.iter().position(|i| i.id == before)
        }
    };
    let Some(owner) = owner_of(&all, menu, before, by_pos).or(all.contains_key(&menu).then_some(menu)) else {
        return false;
    };
    let Some(items) = all.get_mut(&owner) else { return false };
    let i = at(items).unwrap_or(items.len());
    items.insert(i, item);
    true
}

/// The menu, among `menu` and its submenus, that shows an item.
fn owner_of(all: &BTreeMap<u32, Vec<Item>>, menu: u32, id: u32, by_pos: bool) -> Option<u32> {
    let items = all.get(&menu)?;
    if by_pos || items.iter().any(|i| i.sub == 0 && i.id == id) {
        return Some(menu);
    }
    items.iter().filter(|i| i.sub != 0).find_map(|i| owner_of(all, i.sub, id, false))
}

/// DeleteMenu: takes an item out, with its submenu.
pub fn delete(menu: u32, id: u32, by_pos: bool) -> bool {
    take(menu, id, by_pos).map(|gone| remove(gone.sub)).is_some()
}

/// RemoveMenu: takes an item out; its submenu still exists.
pub fn take(menu: u32, id: u32, by_pos: bool) -> Option<Item> {
    let mut all = MENUS.lock().unwrap();
    let owner = owner_of(&all, menu, id, by_pos)?;
    let items = all.get_mut(&owner)?;
    let at = if by_pos { id as usize } else { items.iter().position(|i| i.sub == 0 && i.id == id)? };
    (at < items.len()).then(|| items.remove(at))
}

/// Applies `f` to the item (by id, searching submenus, or by position) and returns the result.
pub fn with_item<R>(menu: u32, id_or_pos: u32, by_pos: bool, f: impl FnOnce(&mut Item) -> R) -> Option<R> {
    let mut all = MENUS.lock().unwrap();
    if by_pos {
        return all.get_mut(&menu)?.get_mut(id_or_pos as usize).map(f);
    }
    // by id: searches `menu` and, recursively, the submenus
    let mut stack = vec![menu];
    while let Some(m) = stack.pop() {
        let Some(items) = all.get(&m) else { continue };
        if let Some(pos) = items.iter().position(|i| i.sub == 0 && i.id == id_or_pos) {
            return Some(f(&mut all.get_mut(&m).unwrap()[pos]));
        }
        stack.extend(items.iter().filter(|i| i.sub != 0).map(|i| i.sub));
    }
    None
}
