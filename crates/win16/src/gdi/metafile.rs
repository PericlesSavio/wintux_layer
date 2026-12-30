//! Metafiles: lists of drawing commands. The handle of one is that of the global block with its contents.

use crate::api::{Call, Impl};
use crate::gdi::gdi_ext::{brush_from, points_at};
use crate::gdi::region::far_in_block;
use crate::gui::gdi::{self, Oval};
use crate::kernel::{global_alloc, global_free, global_info, text_at};
use crate::user::{rd32, rdu16, trans_call, wr16};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const HEADER: u32 = 18;

/// The records of a metafile: the function and where its parameters are, with their size in words.
fn records(base: u32, size: u32) -> Vec<(u16, u32, u32)> {
    let mut out = Vec::new();
    let mut at = base + HEADER;
    while at + 6 <= base + size {
        let (words, function) = unsafe { (rd32(at), rdu16(at + 4)) };
        let left = (base + size - at) / 2;
        if words < 3 || words > left || function == 0 {
            break;
        }
        out.push((function, at + 6, words - 3));
        at += words * 2;
    }
    out
}

/// The parameters of a record are in the opposite order of the function's.
struct Record {
    at: u32,
    words: u32,
}

impl Record {
    fn s(&self, i: u32) -> i32 {
        if i < self.words { unsafe { rdu16(self.at + i * 2) as i16 as i32 } } else { 0 }
    }
    fn w(&self, i: u32) -> u32 {
        self.s(i) as u16 as u32
    }
    fn l(&self, i: u32) -> u32 {
        self.w(i) | self.w(i + 1) << 16
    }
    /// The last two parameters of a function come first: (x, y).
    fn xy(&self, i: u32) -> (i32, i32) {
        (self.s(i + 1), self.s(i))
    }
    fn point(&self, hdc: u32, i: u32) -> (i32, i32) {
        let (x, y) = self.xy(i);
        gdi::to_device(hdc, x, y)
    }
    fn sides(&self, hdc: u32, i: u32) -> [i32; 4] {
        gdi::rect_to_device(hdc, [self.s(i + 3), self.s(i + 2), self.s(i + 1), self.s(i)])
    }
    /// Position and size, in pixels.
    fn area(&self, hdc: u32, i: u32) -> [i32; 4] {
        gdi::area_to_device(hdc, self.s(i + 3), self.s(i + 2), self.s(i + 1), self.s(i))
    }
    /// A picture that starts at word `i`: its bits and header.
    fn picture(&self, i: u32) -> Option<(u32, u32, bool)> {
        let header = self.at + i * 2;
        if i + 20 > self.words {
            return None;
        }
        let (size, bpp, used) = unsafe { (rd32(header), rdu16(header + 14) as u32, rd32(header + 32)) };
        let colors = if bpp <= 8 && used == 0 { 1 << bpp } else { used.min(256) };
        let bits = size.checked_add(colors * 4)?;
        (bits < (self.words - i) * 2).then_some((header + bits, header, false))
    }
}

/// Objects that a metafile creates are numbered: each takes the first free place.
fn keep(objects: &mut Vec<Option<u32>>, object: u32) {
    match objects.iter_mut().find(|o| o.is_none()) {
        Some(free) => *free = Some(object),
        None => objects.push(Some(object)),
    }
}

/// The place of an object that is not made. It is not 0, which in the table that the program sees is a free place.
const NO_OBJECT: u32 = 0xFFFF;

fn play_record(hdc: u32, function: u16, r: &Record, objects: &mut Vec<Option<u32>>) {
    match function {
        0x0103 => drop(gdi::set_map_mode(hdc, r.w(0))),
        0x0102 => drop(gdi::SetBkMode(hdc, r.w(0))),
        0x0104 => drop(gdi::set_rop2(hdc, r.w(0))),
        0x0201 => drop(gdi::SetBkColor(hdc, r.l(0))),
        0x0209 => drop(gdi::SetTextColor(hdc, r.l(0))),
        0x012E => drop(gdi::SetTextAlign(hdc, r.w(0))),
        0x020B | 0x020F => drop(gdi::set_org(hdc, true, r.xy(0), function == 0x020F)),
        0x020D | 0x0211 => drop(gdi::set_org(hdc, false, r.xy(0), function == 0x0211)),
        0x020C => drop(gdi::set_ext(hdc, true, r.xy(0))),
        0x020E => drop(gdi::set_ext(hdc, false, r.xy(0))),
        0x0410 | 0x0412 => {
            // ScaleWindowExt and ScaleViewportExt: y divisor, y multiplier, x divisor, x multiplier
            let (map, window) = (gdi::map_of(hdc), function == 0x0410);
            let (w, h) = if window { map.window_ext } else { map.view_ext };
            gdi::set_ext(hdc, window, (gdi::scale(w, r.s(3), r.s(2)), gdi::scale(h, r.s(1), r.s(0))));
        }
        0x0214 => {
            let (x, y) = r.point(hdc, 0);
            unsafe { gdi::MoveToEx(hdc, x, y, std::ptr::null_mut()) };
        }
        0x0213 => {
            let (x, y) = r.point(hdc, 0);
            gdi::LineTo(hdc, x, y);
        }
        0x041F => {
            let (x, y) = r.point(hdc, 2);
            gdi::SetPixel(hdc, x, y, r.l(0));
        }
        0x041B => drop(gdi::rectangle(hdc, r.sides(hdc, 0))),
        0x061C => {
            let (w, h) = gdi::map_of(hdc).size_to_device(r.xy(0));
            gdi::round_rectangle(hdc, r.sides(hdc, 2), w.abs(), h.abs());
        }
        0x0418 => drop(gdi::oval(hdc, r.sides(hdc, 0), Oval::Whole)),
        0x0817 => drop(gdi::oval(hdc, r.sides(hdc, 4), Oval::Arc(r.point(hdc, 2), r.point(hdc, 0)))),
        0x081A => drop(gdi::oval(hdc, r.sides(hdc, 4), Oval::Pie(r.point(hdc, 2), r.point(hdc, 0)))),
        0x0830 => drop(gdi::oval(hdc, r.sides(hdc, 4), Oval::Chord(r.point(hdc, 2), r.point(hdc, 0)))),
        0x0419 => {
            let (x, y) = r.point(hdc, 2);
            gdi::flood_fill(hdc, x, y, r.l(0));
        }
        0x0324 | 0x0325 => {
            let n = r.w(0).min(r.words.saturating_sub(1) / 2);
            let points = points_at(hdc, r.at + 2, n as usize);
            if function == 0x0324 {
                gdi::polygon(hdc, &points)
            } else {
                gdi::polyline(hdc, &points)
            };
        }
        0x0538 => {
            let polygons = r.w(0);
            let mut at = 1 + polygons;
            for n in (1..=polygons).map(|i| r.w(i)) {
                if at + n * 2 > r.words {
                    break;
                }
                gdi::polygon(hdc, &points_at(hdc, r.at + at * 2, n as usize));
                at += n * 2;
            }
        }
        0x0415 => drop(gdi::clip_out(hdc, r.sides(hdc, 0))),
        0x0416 => drop(gdi::clip_to(hdc, r.sides(hdc, 0))),
        0x061D => {
            let [x, y, w, h] = r.area(hdc, 2);
            gdi::BitBlt(hdc, x, y, w, h, 0, 0, 0, r.l(0));
        }
        0x0521 => {
            // the length, the text in whole words and the position
            let n = r.w(0);
            let end = 1 + n.div_ceil(2);
            if end + 2 <= r.words {
                let (x, y) = r.point(hdc, end);
                unsafe { gdi::TextOutA(hdc, x, y, (r.at + 2) as usize as *const u8, n as i32) };
            }
        }
        0x0A32 => {
            // position, length, options, the rectangle when they ask for one, and the text
            let (n, options) = (r.w(2), r.w(3));
            let text = if options & 6 != 0 { 8 } else { 4 };
            if text + n.div_ceil(2) <= r.words {
                if options & 2 != 0 {
                    let rect = gdi::rect_to_device(hdc, [r.s(4), r.s(5), r.s(6), r.s(7)]);
                    gdi::fill(hdc, rect, gdi::bk_color_of(hdc));
                }
                let (x, y) = r.point(hdc, 0);
                unsafe { gdi::TextOutA(hdc, x, y, (r.at + text * 2) as usize as *const u8, n as i32) };
            }
        }
        0x0F43 => {
            // StretchDIBits: operation, usage, source and destination
            if let Some(picture) = r.picture(11) {
                let source = [r.s(6), r.s(5), r.s(4), r.s(3)];
                unsafe { gdi::stretch_dib(hdc, r.area(hdc, 7), source, picture, r.l(0)) };
            }
        }
        0x0B41 => {
            // StretchBlt of a picture
            if let Some(picture) = r.picture(10) {
                let height = unsafe { rd32(picture.1 + 8) } as i32;
                let (x, y, w, h) = (r.s(5), r.s(4), r.s(3), r.s(2));
                let source = [x, height - y - h, w, h]; // from the bottom
                unsafe { gdi::stretch_dib(hdc, r.area(hdc, 6), source, picture, r.l(0)) };
            }
        }
        0x0940 => {
            // BitBlt of a picture
            if let Some(picture) = r.picture(8) {
                let height = unsafe { rd32(picture.1 + 8) } as i32;
                let source = [r.s(3), height - r.s(2) - r.s(4), r.s(5), r.s(4)];
                unsafe { gdi::stretch_dib(hdc, r.area(hdc, 4), source, picture, r.l(0)) };
            }
        }
        0x001E => drop(gdi::save_dc(hdc)),
        0x0127 => drop(gdi::restore_dc(hdc, r.s(0))),
        0x012D => {
            if let Some(Some(object)) = objects.get(r.w(0) as usize) {
                gdi::SelectObject(hdc, *object);
            }
        }
        0x01F0 => {
            if let Some(object) = objects.get_mut(r.w(0) as usize).and_then(Option::take) {
                gdi::DeleteObject(object);
            }
        }
        0x02FA => keep(objects, gdi::CreatePen(r.w(0), r.s(1), r.l(3))),
        0x02FC => keep(objects, brush_from(r.w(0) as u16, r.l(1), r.w(3) as u16)),
        0x02FB => {
            keep(objects, crate::gdi::make_font(std::array::from_fn(|i| r.w(i as u32) as u16)));
        }
        // other objects (palettes, regions, pattern brushes) only take their numbers
        0x00F7 | 0x06FF | 0x0142 | 0x01F9 => keep(objects, NO_OBJECT),
        _ => {}
    }
}

/// PlayMetaFile: the DC gets back what it had, except for the origins and the mapping mode.
fn play_metafile(c: &mut Call) -> u32 {
    let Some((base, size)) = global_info(c.w(1)) else { return 0 };
    play(c.w(0) as u32, base, size);
    1
}

fn play(hdc: u32, base: u32, size: u32) {
    let mut objects = Vec::new();
    let level = gdi::save_dc(hdc);
    for (function, at, words) in records(base, size) {
        play_record(hdc, function, &Record { at, words }, &mut objects);
    }
    gdi::restore_dc(hdc, level as i32);
    for object in objects.into_iter().flatten() {
        gdi::DeleteObject(object);
    }
}

/// The pixels of a metafile drawn on white, with this size, by the rules of a mapping mode.
pub fn pixels(metafile: &[u8], mode: u32, w: i32, h: i32) -> Option<Vec<u32>> {
    if metafile.len() < HEADER as usize {
        return None;
    }
    let (hdc, bitmap) = (gdi::CreateCompatibleDC(0), gdi::new_bitmap(w, h));
    let old = gdi::SelectObject(hdc, bitmap);
    gdi::fill(hdc, [0, 0, w, h], 0xFFFF_FFFF);
    gdi::set_map_mode(hdc, mode);
    gdi::set_ext(hdc, false, (w, h));
    play(hdc, metafile.as_ptr() as u32, metafile.len() as u32);
    let px = gdi::with_dc_target(hdc, |px, _, _| px.to_vec());
    gdi::SelectObject(hdc, old);
    gdi::DeleteDC(hdc);
    gdi::DeleteObject(bitmap);
    px
}

/// The handle table that a program sees while it enumerates a metafile.
fn load_table(p: u32, n: usize) -> Vec<Option<u32>> {
    (0..n as u32).map(|i| Some(unsafe { rdu16(p + i * 2) } as u32).filter(|h| *h != 0)).collect()
}

fn store_table(p: u32, objects: &[Option<u32>], n: usize) {
    for (i, object) in (0..n as u32).zip(objects) {
        unsafe { wr16(p + i * 2, object.unwrap_or(0) as u16) };
    }
}

/// EnumMetaFile(dc, metafile, procedure, data): the procedure gets each record, and usually plays it.
fn enum_metafile(c: &mut Call) -> u32 {
    let (hdc, sel, procedure, data) = (c.w(0), c.w(1), c.l(2), c.l(3));
    let Some((base, size)) = global_info(sel) else { return 0 };
    let n = if size < HEADER { 0 } else { unsafe { rdu16(base + 10) } }; // how many objects at the same time
    let Some(table) = global_alloc(n as u32 * 2) else { return 0 };
    let mut done = 1;
    for (_, at, _) in records(base, size) {
        let record = far_in_block(sel, at - 6 - base);
        let arguments = [hdc, table, 0, (record >> 16) as u16, record as u16, n, (data >> 16) as u16, data as u16];
        done = trans_call(procedure, &arguments) & 0xFFFF;
        if done == 0 {
            break;
        }
    }
    let table_at = global_info(table).unwrap().0;
    for object in load_table(table_at, n as usize).into_iter().flatten() {
        gdi::DeleteObject(object);
    }
    global_free(table);
    done
}

/// PlayMetaFileRecord(dc, handle table, record, number of handles)
fn play_metafile_record(c: &mut Call) -> u32 {
    let (table, record, n) = (c.ptr(1), c.ptr(2), c.w(3) as usize);
    if record == 0 {
        return 0;
    }
    let mut objects = if table == 0 { Vec::new() } else { load_table(table, n) };
    let (words, function) = unsafe { (rd32(record), rdu16(record + 4)) };
    play_record(c.w(0) as u32, function, &Record { at: record + 6, words: words.saturating_sub(3) }, &mut objects);
    if table != 0 {
        store_table(table, &objects, n);
    }
    1
}

/// CopyMetaFile(metafile, file name): without a name, the copy stays in memory.
fn copy_metafile(c: &mut Call) -> u32 {
    let Some((base, size)) = global_info(c.w(0)) else { return 0 };
    let bytes = unsafe { std::slice::from_raw_parts(base as usize as *const u8, size as usize) };
    let file = text_at(c.ptr(1));
    if !file.is_empty() && std::fs::write(crate::host::files::host_path(&file), bytes).is_err() {
        return 0;
    }
    keep_bytes(bytes)
}

fn delete_metafile(c: &mut Call) -> u32 {
    global_free(c.w(0)) as u32
}

/// GetMetaFileBits and SetMetaFileBits: the same block.
fn same_handle(c: &mut Call) -> u32 {
    c.w(0) as u32
}

// ---- recording ------------------------------------------------------------------------------

/// A metafile that the program is drawing.
struct Recording {
    hdc: u32,
    file: String,
    words: Vec<u16>,
    /// Objects of the program, each with the number it has here.
    objects: Vec<u32>,
    longest: u32,
}

static RECORDINGS: Mutex<Vec<Recording>> = Mutex::new(Vec::new());
static ANY: AtomicBool = AtomicBool::new(false);

impl Recording {
    fn add(&mut self, function: u16, parameters: &[u16]) {
        let size = parameters.len() as u32 + 3;
        self.longest = self.longest.max(size);
        self.words.extend([size as u16, (size >> 16) as u16, function]);
        self.words.extend(parameters);
    }

    /// Selects an object, which is created here the first time.
    fn select(&mut self, object: u32) {
        let number = self.objects.iter().position(|o| *o == object).unwrap_or_else(|| {
            if let Some(paint) = gdi::brush_paint(object) {
                let (style, color, hatch) = match paint {
                    gdi::Paint::Solid(c) => (0, c, 0),
                    gdi::Paint::Hatch(hatch, c) => (2, c, hatch as u16),
                    gdi::Paint::Nothing => (1, 0, 0),
                    gdi::Paint::Tile { .. } => (0, 0x808080, 0),
                };
                self.add(0x02FC, &[style, color as u16, (color >> 16) as u16, hatch]);
            } else if let Some(pen) = gdi::pen_color(object) {
                let color = pen.unwrap_or(0);
                self.add(0x02FA, &[if pen.is_some() { 0 } else { 5 }, 1, 0, color as u16, (color >> 16) as u16]);
            } else {
                // a font, which was just selected
                let mut metrics = [0i32; 14];
                unsafe { gdi::GetTextMetricsA(self.hdc, metrics.as_mut_ptr()) };
                let mut font = [0u16; 25];
                (font[0], font[4]) = (metrics[0] as u16, 400);
                font[9..].iter_mut().zip(b"MS Sans Serif".chunks(2)).for_each(|(w, b)| *w = pack_bytes(b));
                self.add(0x02FB, &font);
            }
            self.objects.push(object);
            self.objects.len() - 1
        });
        self.add(0x012D, &[number as u16]);
    }
}

fn pack_bytes(b: &[u8]) -> u16 {
    b[0] as u16 | (b.get(1).copied().unwrap_or(0) as u16) << 8
}

fn text_words(p: u32, n: usize) -> Vec<u16> {
    if p == 0 {
        return vec![0; n.div_ceil(2)];
    }
    unsafe { std::slice::from_raw_parts(p as usize as *const u8, n) }.chunks(2).map(pack_bytes).collect()
}

/// Functions whose record is their arguments, which are already in that order in memory.
const SIMPLE: &[(&str, u16)] = &[
    ("SETBKCOLOR", 0x0201),
    ("SETBKMODE", 0x0102),
    ("SETMAPMODE", 0x0103),
    ("SETROP2", 0x0104),
    ("SETPOLYFILLMODE", 0x0106),
    ("SETSTRETCHBLTMODE", 0x0107),
    ("SETTEXTCOLOR", 0x0209),
    ("SETTEXTALIGN", 0x012E),
    ("SETWINDOWORG", 0x020B),
    ("SETWINDOWEXT", 0x020C),
    ("SETVIEWPORTORG", 0x020D),
    ("SETVIEWPORTEXT", 0x020E),
    ("OFFSETWINDOWORG", 0x020F),
    ("OFFSETVIEWPORTORG", 0x0211),
    ("SCALEWINDOWEXT", 0x0410),
    ("SCALEVIEWPORTEXT", 0x0412),
    ("LINETO", 0x0213),
    ("MOVETO", 0x0214),
    ("EXCLUDECLIPRECT", 0x0415),
    ("INTERSECTCLIPRECT", 0x0416),
    ("ARC", 0x0817),
    ("PIE", 0x081A),
    ("CHORD", 0x0830),
    ("ELLIPSE", 0x0418),
    ("FLOODFILL", 0x0419),
    ("RECTANGLE", 0x041B),
    ("ROUNDRECT", 0x061C),
    ("PATBLT", 0x061D),
    ("SETPIXEL", 0x041F),
    ("SAVEDC", 0x001E),
    ("RESTOREDC", 0x0127),
];

/// Keeps what the program just did, when it was on a metafile.
pub fn record(name: &str, c: &Call) {
    if !ANY.load(Ordering::Relaxed) || c.argn() < 2 {
        return;
    }
    let mut all = RECORDINGS.lock().unwrap();
    let Some(to) = all.iter_mut().find(|r| r.hdc == c.w(0) as u32) else { return };
    // the same functions with an Ex have a pointer after the others, first in memory
    let (plain, skip) = match name.strip_suffix("EX") {
        Some(plain) if SIMPLE.iter().any(|(n, _)| *n == plain) => (plain, 2),
        _ => (name, 0),
    };
    if let Some((_, function)) = SIMPLE.iter().find(|(n, _)| *n == plain) {
        let parameters: Vec<u16> = (skip..c.argn() as usize / 2 - 1).map(|i| c.vararg(i * 2)).collect();
        return to.add(*function, &parameters);
    }
    let points = |n: u16| text_words(c.ptr(1), n as usize * 4);
    match name {
        "SELECTOBJECT" if gdi::is_object(c.w(1) as u32) => {
            let object = c.w(1) as u32;
            if gdi::region_of(object).is_none() && gdi::bitmap_size(object).is_none() {
                to.select(object);
            }
        }
        "POLYGON" => to.add(0x0324, &[vec![c.w(2)], points(c.w(2))].concat()),
        "POLYLINE" => to.add(0x0325, &[vec![c.w(2)], points(c.w(2))].concat()),
        "TEXTOUT" => {
            let n = c.s(4).max(0) as usize;
            to.add(0x0521, &[vec![n as u16], text_words(c.ptr(3), n), vec![c.w(2), c.w(1)]].concat());
        }
        "EXTTEXTOUT" => {
            // dc, x, y, options, rectangle, text, length, widths
            let (n, rect) = (c.s(6).max(0) as usize, c.ptr(4));
            let options = if rect == 0 { c.w(3) & !6 } else { c.w(3) };
            let sides = if options & 6 != 0 { text_words(rect, 8) } else { Vec::new() };
            to.add(0x0A32, &[vec![c.w(2), c.w(1), n as u16, options], sides, text_words(c.ptr(5), n)].concat());
        }
        "BITBLT" => {
            let [x, y, w, h, sx, sy] = [1, 2, 3, 4, 6, 7].map(|i| c.s(i) as i32);
            picture(to, [x, y, w, h], c.w(5) as u32, [sx, sy, w, h], c.l(8));
        }
        "STRETCHBLT" => {
            let of = |k: usize| [0, 1, 2, 3].map(|i| c.s(k + i) as i32);
            picture(to, of(1), c.w(5) as u32, of(6), c.l(10));
        }
        _ => {}
    }
}

/// A picture taken from a DC, as a DIB of 24 bits.
fn picture(to: &mut Recording, [x, y, w, h]: [i32; 4], source: u32, [sx, sy, sw, sh]: [i32; 4], rop: u32) {
    if sw <= 0 || sh <= 0 {
        return;
    }
    let mut bits = Vec::new();
    for line in (0..sh).rev() {
        for column in 0..sw {
            let (px, py) = gdi::to_device(source, sx + column, sy + line);
            let c = gdi::GetPixel(source, px, py);
            bits.extend([(c >> 16) as u8, (c >> 8) as u8, c as u8]);
        }
        bits.resize(bits.len().next_multiple_of(4), 0);
    }
    let mut dib = [40, sw, sh, 1 | 24 << 16, 0, bits.len() as i32, 0, 0, 0, 0].map(i32::to_le_bytes).concat();
    dib.extend(bits);
    let mut words = vec![rop as u16, (rop >> 16) as u16, 0];
    words.extend([sh, sw, 0, 0, h, w, y, x].map(|v| v as u16));
    words.extend(dib.chunks(2).map(pack_bytes));
    to.add(0x0F43, &words);
}

/// CreateMetaFile(file name): a DC that keeps what is drawn on it.
fn create_metafile(c: &mut Call) -> u32 {
    let hdc = gdi::CreateCompatibleDC(0);
    if hdc != 0 {
        let file = text_at(c.ptr(0));
        RECORDINGS.lock().unwrap().push(Recording { hdc, file, words: Vec::new(), objects: Vec::new(), longest: 3 });
        ANY.store(true, Ordering::Relaxed);
    }
    hdc
}

/// CloseMetaFile(dc): the metafile, whose header has type, size of itself, version, size, objects and longest record.
fn close_metafile(c: &mut Call) -> u32 {
    let hdc = c.w(0) as u32;
    let mut all = RECORDINGS.lock().unwrap();
    let Some(i) = all.iter().position(|r| r.hdc == hdc) else { return 0 };
    let mut r = all.remove(i);
    ANY.store(!all.is_empty(), Ordering::Relaxed);
    drop(all);
    gdi::DeleteDC(hdc);
    r.add(0, &[]);
    let bytes = whole(&r);
    if !r.file.is_empty() {
        let _ = std::fs::write(crate::host::files::host_path(&r.file), &bytes);
    }
    keep_bytes(&bytes)
}

fn whole(r: &Recording) -> Vec<u8> {
    let size = r.words.len() as u32 + HEADER / 2;
    let halves = |v: u32| [v as u16, (v >> 16) as u16];
    let ([s0, s1], [l0, l1]) = (halves(size), halves(r.longest));
    let header = [1, HEADER as u16 / 2, 0x0300, s0, s1, r.objects.len() as u16, l0, l1, 0];
    header.iter().chain(&r.words).flat_map(|w| w.to_le_bytes()).collect()
}

/// A global block with these bytes; 0 if there is no memory.
fn keep_bytes(bytes: &[u8]) -> u32 {
    let Some(sel) = global_alloc(bytes.len() as u32) else { return 0 };
    let to = global_info(sel).unwrap().0;
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), to as usize as *mut u8, bytes.len()) };
    sel as u32
}

/// GetMetaFile(file name)
fn get_metafile(c: &mut Call) -> u32 {
    let name = text_at(c.ptr(0));
    let path = crate::host::files::find(&name).unwrap_or(name);
    match std::fs::read(crate::host::files::host_path(&path)) {
        Ok(bytes) if bytes.len() as u32 > HEADER && matches!(bytes[0], 1 | 2) => keep_bytes(&bytes),
        _ => 0,
    }
}

pub static IMPLS: &[Impl] = &[
    Impl { module: "GDI", name: "CREATEMETAFILE", sig: "p", f: create_metafile },
    Impl { module: "GDI", name: "CLOSEMETAFILE", sig: "w", f: close_metafile },
    Impl { module: "GDI", name: "GETMETAFILE", sig: "p", f: get_metafile },
    Impl { module: "GDI", name: "PLAYMETAFILE", sig: "ww", f: play_metafile },
    Impl { module: "GDI", name: "COPYMETAFILE", sig: "wp", f: copy_metafile },
    Impl { module: "GDI", name: "DELETEMETAFILE", sig: "w", f: delete_metafile },
    Impl { module: "GDI", name: "GETMETAFILEBITS", sig: "w", f: same_handle },
    Impl { module: "GDI", name: "SETMETAFILEBITS", sig: "w", f: same_handle },
    Impl { module: "GDI", name: "SETMETAFILEBITSBETTER", sig: "w", f: same_handle },
    Impl { module: "GDI", name: "ENUMMETAFILE", sig: "wwll", f: enum_metafile },
    Impl { module: "GDI", name: "PLAYMETAFILERECORD", sig: "wppw", f: play_metafile_record },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// A metafile with these records (function and parameters), and its size.
    fn metafile(all: &[(u16, &[u16])]) -> Vec<u16> {
        let mut words = vec![0u16; HEADER as usize / 2];
        for (function, parameters) in all {
            words.extend([parameters.len() as u16 + 3, 0, *function]);
            words.extend(*parameters);
        }
        words.extend([3, 0, 0]);
        words
    }

    #[test]
    fn what_is_recorded_is_drawn_again() {
        let (from, to) = (gdi::CreateCompatibleDC(0), gdi::CreateCompatibleDC(0));
        for hdc in [from, to] {
            gdi::SelectObject(hdc, gdi::new_bitmap(8, 8));
            gdi::fill(hdc, [0, 0, 8, 8], 0xFF_FFFF);
        }
        gdi::fill(from, [1, 1, 3, 2], 0x12_3456);
        let mut r = Recording { hdc: 0, file: String::new(), words: Vec::new(), objects: Vec::new(), longest: 3 };
        picture(&mut r, [4, 4, 3, 2], from, [1, 1, 3, 2], 0x00CC_0020);
        let (red, null_pen) = (gdi::CreateSolidBrush(0xFF), gdi::CreatePen(5, 0, 0));
        [red, null_pen, red].iter().for_each(|o| r.select(*o));
        r.add(0x041B, &[3, 3, 0, 0]);
        r.add(0, &[]);
        let bytes = whole(&r);
        assert_eq!((r.objects.len(), bytes.len()), (2, 18 + r.words.len() * 2));
        let mut objects = Vec::new();
        for (function, at, words) in records(bytes.as_ptr() as usize as u32, bytes.len() as u32) {
            play_record(to, function, &Record { at, words }, &mut objects);
        }
        let seen = [(4, 4), (5, 4), (6, 4), (4, 5), (1, 1), (4, 1)].map(|(x, y)| gdi::GetPixel(to, x, y));
        assert_eq!(seen, [0x12_3456, 0x12_3456, 0xFF_FFFF, 0xFF_FFFF, 0xFF, 0xFF_FFFF]);
        for hdc in [from, to] {
            gdi::DeleteDC(hdc);
        }
    }

    #[test]
    fn records_end_at_the_last_or_at_a_wrong_size() {
        let mut m = metafile(&[(0x0103, &[8]), (0x020B, &[0, 0])]);
        let read = |m: &[u16]| records(m.as_ptr() as usize as u32, m.len() as u32 * 2);
        assert_eq!(read(&m).iter().map(|r| (r.0, r.2)).collect::<Vec<_>>(), [(0x0103, 1), (0x020B, 2)]);
        m[13] = 500;
        assert_eq!(read(&m).len(), 1);
    }

    #[test]
    fn drawings_follow_the_scale_of_the_metafile() {
        let m = metafile(&[
            (0x0103, &[8]),               // anisotropic
            (0x020C, &[100, 100]),        // window of 100 x 100
            (0x020E, &[10, 10]),          // on 10 x 10 pixels
            (0x02FC, &[0, 0x00FF, 0, 0]), // red brush, object 0
            (0x02FA, &[5, 0, 0, 0, 0]),   // null pen, object 1
            (0x012D, &[0]),
            (0x012D, &[1]),
            (0x041B, &[60, 50, 20, 30]), // rectangle 30, 20, 50, 60
        ]);
        let (hdc, bitmap) = (gdi::CreateCompatibleDC(0), gdi::new_bitmap(10, 10));
        gdi::SelectObject(hdc, bitmap);
        gdi::fill(hdc, [0, 0, 10, 10], 0xFF_FFFF);
        let mut objects = Vec::new();
        for (function, at, words) in records(m.as_ptr() as usize as u32, m.len() as u32 * 2) {
            play_record(hdc, function, &Record { at, words }, &mut objects);
        }
        assert_eq!(objects.len(), 2);
        assert_eq!(
            (gdi::GetPixel(hdc, 3, 2), gdi::GetPixel(hdc, 2, 2), gdi::GetPixel(hdc, 3, 7)),
            (0xFF, 0xFF_FFFF, 0xFF_FFFF)
        );
        gdi::DeleteDC(hdc);
    }
}
