//! Characters: letter case, the two character sets, the keys of each character, and text with tabs.

use super::api::{Call, Impl, far_to_linear};
use super::kernel::text_at;
use super::user::{pack, trans_call};
use crate::gui::gdi;
use crate::gui::user::default_scan;

// ---- letter case ----------------------------------------------------------------------------

fn upper(c: u8) -> u8 {
    match c {
        b'a'..=b'z' | 0xE0..=0xF6 | 0xF8..=0xFE => c - 0x20,
        _ => c,
    }
}

fn lower(c: u8) -> u8 {
    match c {
        b'A'..=b'Z' | 0xC0..=0xD6 | 0xD8..=0xDE => c + 0x20,
        _ => c,
    }
}

unsafe fn bytes_at<'a>(p: u32, n: usize) -> &'a mut [u8] {
    if p == 0 {
        return &mut [];
    }
    unsafe { std::slice::from_raw_parts_mut(p as usize as *mut u8, n) }
}

fn length(p: u32) -> usize {
    if p == 0 { 0 } else { unsafe { std::ffi::CStr::from_ptr(p as usize as *const i8) }.to_bytes().len() }
}

/// AnsiUpper and AnsiLower take a text or, without a selector, one character.
fn convert_text(c: &Call, f: fn(u8) -> u8) -> u32 {
    let raw = c.l(0);
    if raw >> 16 == 0 {
        return raw & 0xFF00 | f(raw as u8) as u32;
    }
    let p = far_to_linear(raw);
    unsafe { bytes_at(p, length(p)) }.iter_mut().for_each(|b| *b = f(*b));
    raw
}

/// Size of a buffer: 0 means 64 KiB.
fn size(n: u16) -> usize {
    if n == 0 { 0x1_0000 } else { n as usize }
}

fn convert_buffer(c: &Call, f: fn(u8) -> u8) -> u32 {
    unsafe { bytes_at(c.ptr(0), size(c.w(1))) }.iter_mut().for_each(|b| *b = f(*b));
    c.w(1) as u32
}

fn ansi_upper(c: &mut Call) -> u32 {
    convert_text(c, upper)
}

fn ansi_lower(c: &mut Call) -> u32 {
    convert_text(c, lower)
}

fn ansi_upper_buff(c: &mut Call) -> u32 {
    convert_buffer(c, upper)
}

fn ansi_lower_buff(c: &mut Call) -> u32 {
    convert_buffer(c, lower)
}

/// AnsiNext: stays at the end of the text.
fn ansi_next(c: &mut Call) -> u32 {
    let p = c.ptr(0);
    let at_end = p == 0 || unsafe { *(p as usize as *const u8) } == 0;
    if at_end { c.l(0) } else { c.l(0) + 1 }
}

/// AnsiPrev(start, current)
fn ansi_prev(c: &mut Call) -> u32 {
    let (start, at) = (c.l(0), c.l(1));
    if at as u16 > start as u16 { at - 1 } else { start }
}

/// Alphabetical order; only when the texts are otherwise equal, small letters come first.
fn lstrcmp(c: &mut Call) -> u32 {
    let (a, b) = (text_at(c.ptr(0)), text_at(c.ptr(1)));
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| b.cmp(&a)) as i32 as u32
}

// ---- character sets -------------------------------------------------------------------------

/// Characters 0x80 to 0xAF and 0xE0 to 0xFF of MS-DOS in the United States; the ones between them draw boxes.
const OEM_LETTERS: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»";
const OEM_SYMBOLS: &str = "αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{A0}";

/// The character of Windows for one of MS-DOS.
fn from_oem(c: u8) -> u8 {
    let set = match c {
        0..=0x7F => return c,
        0x80..=0xAF => OEM_LETTERS.chars().nth(c as usize - 0x80),
        0xE0..=0xFF => OEM_SYMBOLS.chars().nth(c as usize - 0xE0),
        0xB3 => Some('|'),
        0xC4 => Some('-'),
        _ => Some('+'),
    };
    set.and_then(|c| u8::try_from(c as u32).ok()).unwrap_or(b'_')
}

/// The character of MS-DOS for one of Windows: without its accent when there is no other.
fn to_oem(c: u8) -> u8 {
    let place = |set: &str, first: u8| set.chars().position(|x| x as u32 == c as u32).map(|i| first + i as u8);
    if c < 0x80 {
        return c;
    }
    place(OEM_LETTERS, 0x80).or_else(|| place(OEM_SYMBOLS, 0xE0)).unwrap_or(match c {
        0xC0..=0xC3 => b'A',
        0xC8..=0xCB => b'E',
        0xCC..=0xCF => b'I',
        0xD2..=0xD5 | 0xD8 => b'O',
        0xD9..=0xDB => b'U',
        0xDD => b'Y',
        0xE3 => b'a',
        0xF5 | 0xF8 => b'o',
        0xFD => b'y',
        0x91 | 0x92 => b'\'',
        0x93 | 0x94 => b'"',
        0x96 | 0x97 => b'-',
        _ => b'_',
    })
}

/// Converts `n` characters from one place to another, which may be the same.
fn recode(from: u32, to: u32, n: usize, f: fn(u8) -> u8) -> u32 {
    if from != 0 && to != 0 {
        let new: Vec<u8> = unsafe { bytes_at(from, n) }.iter().map(|b| f(*b)).collect();
        unsafe { bytes_at(to, n) }.copy_from_slice(&new);
    }
    0xFFFF
}

fn ansi_to_oem(c: &mut Call) -> u32 {
    recode(c.ptr(0), c.ptr(1), length(c.ptr(0)) + 1, to_oem)
}

fn oem_to_ansi(c: &mut Call) -> u32 {
    recode(c.ptr(0), c.ptr(1), length(c.ptr(0)) + 1, from_oem)
}

fn ansi_to_oem_buff(c: &mut Call) -> u32 {
    recode(c.ptr(0), c.ptr(1), size(c.w(2)), to_oem)
}

fn oem_to_ansi_buff(c: &mut Call) -> u32 {
    recode(c.ptr(0), c.ptr(1), size(c.w(2)), from_oem)
}

/// There are no two-byte characters.
fn is_lead_byte(_c: &mut Call) -> u32 {
    0
}

fn is_char_alpha(c: &mut Call) -> u32 {
    let ch = c.w(0) as u8;
    (upper(ch) != ch || lower(ch) != ch || matches!(ch, 0xDF | 0xFF)) as u32
}

fn is_char_alphanumeric(c: &mut Call) -> u32 {
    if (c.w(0) as u8).is_ascii_digit() { 1 } else { is_char_alpha(c) }
}

/// MapVirtualKey(code, what): key to scan code, scan code to key, or key to character.
fn map_virtual_key(c: &mut Call) -> u32 {
    let code = c.w(0) as u32;
    match c.w(1) {
        0 => default_scan(code).0,
        1 => (1..256).find(|vk| default_scan(*vk).0 == code).filter(|_| code != 0).unwrap_or(0),
        2 => (32..127u8).find(|ch| key_of(*ch) as u32 == code).map_or(0, |ch| upper(ch) as u32),
        _ => 0,
    }
}

/// GetKbCodePage: the one of the United States.
fn get_kb_code_page(_c: &mut Call) -> u32 {
    437
}

/// The key of a character and, in the high byte, 1 when it needs Shift (United States keyboard).
pub(super) fn key_of(c: u8) -> u16 {
    const PLAIN: &[u8] = b"0123456789;=,-./`[\\]'";
    const SHIFT: &[u8] = b")!@#$%^&*(:+<_>?~{|}\"";
    const KEYS: [u16; 21] = [
        0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0xBA, 0xBB, 0xBC, 0xBD, 0xBE, 0xBF, 0xC0, 0xDB,
        0xDC, 0xDD, 0xDE,
    ];
    let find = |set: &[u8]| set.iter().position(|x| *x == c).map(|i| KEYS[i]);
    match c {
        b'a'..=b'z' => upper(c) as u16,
        b'A'..=b'Z' => c as u16 | 0x100,
        b' ' | 8 | 9 | 13 | 27 => c as u16,
        1..=26 => (c + 0x40) as u16 | 0x200, // with Ctrl
        _ => find(PLAIN).or_else(|| find(SHIFT).map(|k| k | 0x100)).unwrap_or(0xFFFF),
    }
}

fn vk_key_scan(c: &mut Call) -> u32 {
    key_of(c.w(0) as u8) as u32
}

// ---- text with tabs -------------------------------------------------------------------------

/// Where a tab at `x` goes: the next stop or, after the last one, the next multiple of the usual distance.
fn next_stop(x: i32, stops: &[i32], usual: i32) -> i32 {
    match stops {
        [every] if *every > 0 => (x / every + 1) * every,
        _ => stops.iter().map(|s| s.abs()).find(|s| *s > x).unwrap_or((x / usual + 1) * usual),
    }
}

/// Pieces of text and where each one starts.
type Pieces = Vec<(i32, Vec<u8>)>;

/// Each piece between tabs with its position, all in the units of the program, and the size of the whole.
fn lay_out(hdc: u32, text: &[u8], stops: &[i32], origin: i32) -> (Pieces, (i32, i32)) {
    let extent = |t: &[u8]| {
        let mut size = [0i32; 2];
        unsafe { gdi::GetTextExtentPoint32A(hdc, t.as_ptr(), t.len() as i32, size.as_mut_ptr()) };
        gdi::size_to_logical(hdc, size[0], size[1])
    };
    let usual = (8 * extent(b"x").0).max(1);
    let (mut x, mut pieces) = (0, Vec::new());
    for (i, piece) in text.split(|c| *c == b'\t').enumerate() {
        if i > 0 {
            x = next_stop(x + origin, stops, usual) - origin;
        }
        pieces.push((x, piece.to_vec()));
        x += extent(piece).0;
    }
    (pieces, (x, extent(b"X").1))
}

/// The text of arguments `k` and `k + 1` and the tab stops of the next two.
fn tabbed(c: &Call, k: usize) -> (Vec<u8>, Vec<i32>) {
    let text = unsafe { bytes_at(c.ptr(k), c.s(k + 1).max(0) as usize) }.to_vec();
    let stops = unsafe { bytes_at(c.ptr(k + 3), c.s(k + 2).max(0) as usize * 2) };
    (text, stops.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b) as i32).collect())
}

fn get_tabbed_text_extent(c: &mut Call) -> u32 {
    let (text, stops) = tabbed(c, 1);
    let (_, (w, h)) = lay_out(c.w(0) as u32, &text, &stops, 0);
    pack(w as u16, h as u16)
}

/// TabbedTextOut(hdc, x, y, text, length, number of stops, stops, origin of the stops)
fn tabbed_text_out(c: &mut Call) -> u32 {
    let (hdc, x, y) = (c.w(0) as u32, c.s(1) as i32, c.s(2) as i32);
    let (text, stops) = tabbed(c, 3);
    let (pieces, (w, h)) = lay_out(hdc, &text, &stops, x - c.s(7) as i32);
    for (at, piece) in pieces {
        let (x, y) = gdi::to_device(hdc, x + at, y);
        unsafe { gdi::TextOutA(hdc, x, y, piece.as_ptr(), piece.len() as i32) };
    }
    pack(w as u16, h as u16)
}

/// GrayString(hdc, brush, procedure, data, length, x, y, w, h): without a procedure, the data is the text.
fn gray_string(c: &mut Call) -> u32 {
    const COLOR_GRAYTEXT: u32 = 17;
    let (hdc, proc16, data, n) = (c.w(0) as u32, c.l(2), c.l(3), c.w(4));
    let (x, y) = gdi::to_device(hdc, c.s(5) as i32, c.s(6) as i32);
    let before = gdi::SetTextColor(hdc, gdi::sys_color(COLOR_GRAYTEXT));
    let done = if proc16 == 0 {
        let p = far_to_linear(data);
        let n = if n == 0 { length(p) as i32 } else { n as i32 };
        if p == 0 { 0 } else { unsafe { gdi::TextOutA(hdc, x, y, p as usize as *const u8, n) as u32 } }
    } else {
        // the procedure draws at 0, 0
        let (left, top) = gdi::to_device(hdc, 0, 0);
        let org = gdi::set_org(hdc, false, (x - left, y - top), true);
        let r = trans_call(proc16, &[hdc as u16, (data >> 16) as u16, data as u16, n]) & 0xFFFF;
        gdi::set_org(hdc, false, org, false);
        r
    };
    gdi::SetTextColor(hdc, before);
    done
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "USER", name: "ANSIUPPER", sig: "l", f: ansi_upper },
    Impl { module: "USER", name: "ANSILOWER", sig: "l", f: ansi_lower },
    Impl { module: "USER", name: "ANSIUPPERBUFF", sig: "pw", f: ansi_upper_buff },
    Impl { module: "USER", name: "ANSILOWERBUFF", sig: "pw", f: ansi_lower_buff },
    Impl { module: "KERNEL", name: "RESERVED1", sig: "p", f: ansi_next },
    Impl { module: "KERNEL", name: "RESERVED2", sig: "pp", f: ansi_prev },
    Impl { module: "KERNEL", name: "RESERVED3", sig: "l", f: ansi_upper },
    Impl { module: "KERNEL", name: "RESERVED4", sig: "l", f: ansi_lower },
    Impl { module: "USER", name: "ANSINEXT", sig: "p", f: ansi_next },
    Impl { module: "USER", name: "ANSIPREV", sig: "pp", f: ansi_prev },
    Impl { module: "USER", name: "LSTRCMP", sig: "pp", f: lstrcmp },
    Impl { module: "USER", name: "GETTABBEDTEXTEXTENT", sig: "wpwwp", f: get_tabbed_text_extent },
    Impl { module: "USER", name: "TABBEDTEXTOUT", sig: "wwwpwwpw", f: tabbed_text_out },
    Impl { module: "USER", name: "GRAYSTRING", sig: "wwllwwwww", f: gray_string },
    Impl { module: "KERNEL", name: "ISDBCSLEADBYTE", sig: "w", f: is_lead_byte },
    Impl { module: "KEYBOARD", name: "ORD5", sig: "pp", f: ansi_to_oem },
    Impl { module: "KEYBOARD", name: "ORD6", sig: "pp", f: oem_to_ansi },
    Impl { module: "KEYBOARD", name: "ORD129", sig: "w", f: vk_key_scan },
    Impl { module: "USER", name: "ISCHARALPHA", sig: "w", f: is_char_alpha },
    Impl { module: "USER", name: "ISCHARALPHANUMERIC", sig: "w", f: is_char_alphanumeric },
    Impl { module: "KEYBOARD", name: "ORD131", sig: "ww", f: map_virtual_key },
    Impl { module: "KEYBOARD", name: "ORD132", sig: "", f: get_kb_code_page },
    Impl { module: "KEYBOARD", name: "ORD134", sig: "ppw", f: ansi_to_oem_buff },
    Impl { module: "KEYBOARD", name: "ORD135", sig: "ppw", f: oem_to_ansi_buff },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_change_case_with_their_accents() {
        assert_eq!(b"a\xE7\xF7\xFFz1".map(upper), *b"A\xC7\xF7\xFFZ1");
        assert_eq!(b"A\xC7\xD7\xDFZ1".map(lower), *b"a\xE7\xD7\xDFz1");
    }

    #[test]
    fn character_sets_convert_both_ways() {
        assert_eq!((OEM_LETTERS.chars().count(), OEM_SYMBOLS.chars().count()), (0x30, 0x20));
        for c in "ÇéâÅñ¿½ß±°".chars().map(|c| c as u8) {
            assert_eq!(from_oem(to_oem(c)), c, "{c:#x}");
        }
        assert_eq!((to_oem(0xE7), to_oem(0xE3), from_oem(0xC4)), (0x87, b'a', b'-'));
    }

    #[test]
    fn characters_have_keys() {
        assert_eq!((key_of(b'a'), key_of(b'A'), key_of(b'!'), key_of(b'?')), (0x41, 0x141, 0x131, 0x1BF));
        assert_eq!((key_of(3), key_of(13), key_of(0xE9)), (0x243, 13, 0xFFFF));
    }

    #[test]
    fn tabs_stop_where_asked() {
        assert_eq!((next_stop(0, &[], 40), next_stop(40, &[], 40)), (40, 80));
        assert_eq!(
            (next_stop(25, &[10], 40), next_stop(25, &[10, 30], 40), next_stop(35, &[10, 30], 40)),
            (30, 30, 40)
        );
    }
}
