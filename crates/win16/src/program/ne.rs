//! Loader for NE executables (16-bit Windows 3.x).

use crate::cpu::ldt::{self, Kind};
use crate::cpu::trans::map_rwx;

pub struct Segment {
    pub sel: u16,
    pub base: u32,
    pub size: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub enum ResKey {
    Id(u16),
    Name(String),
}

pub struct ResEntry {
    pub key: ResKey,
    pub off: u32,
    pub len: u32,
}

pub struct ResType {
    pub key: ResKey,
    pub entries: Vec<ResEntry>,
}

pub struct Ne {
    pub resources: Vec<ResType>,
    pub segs: Vec<Segment>,
    /// Ordinal-1 -> (1-based segment number, offset).
    pub entries: Vec<Option<(u8, u16)>>,
    /// The name the module gives itself, in upper case; it may not be the one of its file.
    pub module: String,
    /// Exported names and their ordinals.
    pub names: Vec<(String, u16)>,
    pub is_dll: bool,
    /// Only its first segment is loaded, and that one loads the others (`selfload`).
    pub loads_itself: bool,
    /// The functions, among the entries, that use the data segment of the module.
    pub shared: Vec<(u8, u16)>,
    /// Index (0-based) of the automatic data segment (DGROUP).
    pub dgroup: Option<usize>,
    pub stack: u16,
    pub heap: u16,
    pub entry: (u8, u16),
    pub stack_start: (u8, u16),
}

fn u16_at(d: &[u8], o: usize) -> Result<u16, String> {
    d.get(o..o.saturating_add(2)).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| "truncated NE".to_string())
}

fn u8_at(d: &[u8], o: usize) -> Result<u8, String> {
    d.get(o).copied().ok_or_else(|| "truncated NE".to_string())
}

/// `v << shift`, failing (instead of panicking) when the shift is out of range.
fn shl(v: u32, shift: u32) -> Result<u32, String> {
    v.checked_shl(shift).ok_or_else(|| "invalid alignment shift".to_string())
}

fn u32_at(d: &[u8], o: usize) -> Result<u32, String> {
    d.get(o..o.saturating_add(4))
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "truncated NE".to_string())
}

/// The functions of a module.
pub struct Exports {
    /// The name that the module gives to itself.
    pub module: String,
    /// Segment and offset of each ordinal, from 1.
    pub entries: Vec<Option<(u8, u16)>>,
    pub names: Vec<(String, u16)>,
    /// Of each segment.
    pub selectors: Vec<u16>,
}

impl Exports {
    pub fn address(&self, import: &Import) -> Option<(u16, u16)> {
        address(import, &self.entries, &self.names, |i| self.selectors.get(i).copied())
    }
}

/// Selector and offset of a function, given the selector of each segment.
pub fn address(
    import: &Import,
    entries: &[Option<(u8, u16)>],
    names: &[(String, u16)],
    selector: impl Fn(usize) -> Option<u16>,
) -> Option<(u16, u16)> {
    let ordinal = match import {
        Import::Ordinal(o) => *o,
        Import::Name(n) => names.iter().find(|(x, _)| x.eq_ignore_ascii_case(n))?.1,
    };
    let (seg, off) = (*entries.get((ordinal as usize).checked_sub(1)?)?)?;
    Some((selector((seg as usize).checked_sub(1)?)?, off))
}

/// Who joins a module with the others.
pub trait Linker {
    /// What the module has for the others, told before asking for what it needs: they may need each other.
    fn offer(&mut self, exports: Exports);
    /// Selector and offset of a function of another module.
    fn resolve(&mut self, module: &str, import: Import) -> (u16, u16);
}

/// How an imported function is identified.
pub enum Import<'a> {
    Ordinal(u16),
    Name(&'a str),
}

/// Names of the modules a file imports from, in the order Windows loads them.
pub fn imports(d: &[u8]) -> Result<Vec<String>, String> {
    let h = u32_at(d, 0x3C)? as usize;
    let off = |o: usize| u16_at(d, h + o).map(|v| v as usize);
    let (count, modtab, imptab) = (off(0x1E)?, off(0x28)?, off(0x2A)?);
    (0..count)
        .map(|i| {
            let o = h + imptab + u16_at(d, h + modtab + i * 2)? as usize;
            let n = *d.get(o).ok_or("truncated module table")? as usize;
            let name = d.get(o + 1..o + 1 + n).ok_or("truncated module table")?;
            Ok(String::from_utf8_lossy(name).into_owned())
        })
        .collect()
}

pub fn load(d: &[u8], linker: &mut dyn Linker) -> Result<Ne, String> {
    let h = u32_at(d, 0x3C)? as usize;
    if d.get(h..h.saturating_add(2)) != Some(b"NE") {
        return Err("not an NE executable".into());
    }
    let off = |o: usize| u16_at(d, h + o);
    let loads_itself = off(0x0C)? & 0x800 != 0;
    let (autodata, heap, stack) = (off(0x0E)? as usize, off(0x10)?, off(0x12)?);
    let cs_ip = u32_at(d, h + 0x14)?;
    let ss_sp = u32_at(d, h + 0x18)?;
    let (nseg, segtab) = (off(0x1C)? as usize, off(0x22)? as usize);
    let imptab = off(0x2A)? as usize;
    let (entry_tab, align) = (off(0x04)? as usize, off(0x32)? as u32);
    let modules = imports(d)?;

    // ---- entry table (ordinal -> segment:offset)
    let mut entries: Vec<Option<(u8, u16)>> = Vec::new();
    let mut shared: Vec<(u8, u16)> = Vec::new(); // the ones that use the data segment of the module
    let mut p = h + entry_tab;
    loop {
        let count = *d.get(p).ok_or("truncated entry table")? as usize;
        if count == 0 {
            break;
        }
        let ind = u8_at(d, p + 1)?;
        p += 2;
        for _ in 0..count {
            match ind {
                0 => entries.push(None),
                0xFF => {
                    let entry = (u8_at(d, p + 3)?, u16_at(d, p + 4)?);
                    entries.push(Some(entry));
                    if u8_at(d, p)? & 2 != 0 {
                        shared.push(entry);
                    }
                    p += 6;
                }
                seg => {
                    let entry = (seg, u16_at(d, p + 1)?);
                    entries.push(Some(entry));
                    if u8_at(d, p)? & 2 != 0 {
                        shared.push(entry);
                    }
                    p += 3;
                }
            }
        }
    }

    // ---- allocates and loads the segments
    struct Raw {
        file_off: usize,
        len: usize,
        flags: u16,
        alloc: usize,
    }
    let mut raws = Vec::new();
    for i in 0..nseg {
        let o = h + segtab + i * 8;
        let (so, sl, fl, ma) = (u16_at(d, o)?, u16_at(d, o + 2)?, u16_at(d, o + 4)?, u16_at(d, o + 6)?);
        let len = if so != 0 && sl == 0 { 0x1_0000 } else { sl as usize };
        let alloc = if ma == 0 { 0x1_0000 } else { ma as usize };
        raws.push(Raw {
            file_off: shl(so as u32, align)? as usize,
            len: if so == 0 { 0 } else { len },
            flags: fl,
            alloc: alloc.max(len),
        });
    }
    let dg_index = if autodata != 0 { Some(autodata - 1) } else { None };
    let whole = joined(&raws.iter().map(|r| (r.flags, r.alloc)).collect::<Vec<_>>(), dg_index);
    let mut segs: Vec<Segment> = Vec::new();
    for (i, r) in raws.iter().enumerate() {
        if loads_itself && i > 0 {
            segs.push(Segment { sel: 0, base: 0, size: 0 });
            continue;
        }
        let is_data = r.flags & 1 != 0;
        let mut size = r.alloc;
        if Some(i) == dg_index {
            // DGROUP = data + stack + local heap, at most 64 KiB
            size = (r.alloc + stack as usize + heap as usize).min(0x1_0000);
        }
        let size = size.max(1);
        let follows = i > 0 && whole[i - 1] > raws[i - 1].alloc;
        // The local heap grows on demand up to the end of the 64 KiB of DGROUP. The other data has all that an offset
        // reaches: SimFarm reads the land to the left of its map when the window is wider than it.
        let room = if is_data && !follows { 0x1_0000 } else { size.div_ceil(4096) * 4096 };
        let mem = if follows { (segs[i - 1].base + 0x1_0000) as usize as *mut u8 } else { map_rwx(room.max(whole[i])) };
        if mem as isize == -1 {
            return Err("segment mmap failed".into());
        }
        if r.len > 0 {
            let src = d.get(r.file_off..r.file_off.saturating_add(r.len)).ok_or("segment past the end of the file")?;
            const ITERATED: u16 = 8;
            let expanded = if r.flags & ITERATED != 0 { Some(expand(src, size)) } else { None };
            let src = expanded.as_deref().unwrap_or(src);
            unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), mem, src.len().min(size)) };
        }
        let kind = if is_data { Kind::Data16 } else { Kind::Code16 };
        // Limit with slack: real programs go past the end of the segment (the memory is zeroed and there is a guard
        // page after it, so the rounding is harmless).
        let limit = if whole[i] > r.alloc { whole[i] } else { room.min(0x1_0000) } - 1;
        let sel = ldt::alloc(mem as usize as u32, limit as u32, kind)?;
        segs.push(Segment { sel, base: mem as usize as u32, size: size as u32 });
    }

    // ---- exported names: resident table (in the header) and non-resident one (anywhere in the file)
    let mut names = Vec::new();
    for mut p in [h + off(0x26)? as usize, u32_at(d, h + 0x2C)? as usize] {
        while let Some(n) = d.get(p).map(|&n| n as usize).filter(|&n| n > 0) {
            let Some(name) = d.get(p + 1..p + 1 + n) else { break };
            names.push((String::from_utf8_lossy(name).into_owned(), u16_at(d, p + 1 + n)?));
            p += 3 + n;
        }
    }
    // the first one is the name of the module
    let own_name = names.iter().find(|(_, ordinal)| *ordinal == 0).map(|(n, _)| n.to_uppercase()).unwrap_or_default();
    names.retain(|(_, ordinal)| *ordinal != 0);

    if !loads_itself {
        let selectors = segs.iter().map(|s| s.sel).collect();
        linker.offer(Exports { module: own_name.clone(), entries: entries.clone(), names: names.clone(), selectors });
    }

    // ---- relocations
    let module =
        |a: u16| modules.get((a as usize).wrapping_sub(1)).map(String::as_str).ok_or("invalid module in relocation");
    for (i, r) in raws.iter().enumerate() {
        if r.flags & 0x100 == 0 || r.file_off == 0 || loads_itself && i > 0 {
            continue;
        }
        let rp = r.file_off.saturating_add(r.len);
        let n = u16_at(d, rp)? as usize;
        let sbase = segs[i].base;
        for k in 0..n {
            let e = rp + 2 + k * 8;
            let (atype, rflags) = (u8_at(d, e)? & 0x0F, u8_at(d, e + 1)?);
            let loc = u16_at(d, e + 2)? as u32;
            let (a, b) = (u16_at(d, e + 4)?, u16_at(d, e + 6)?);
            let additive = rflags & 4 != 0;
            let target: (u16, u16) = match rflags & 3 {
                0 => {
                    // internal reference
                    let (seg, off) = if a & 0xFF == 0xFF {
                        entries
                            .get((b as usize).wrapping_sub(1))
                            .copied()
                            .flatten()
                            .ok_or("nonexistent entry in internal reference")?
                    } else {
                        ((a & 0xFF) as u8, b)
                    };
                    (segs.get((seg as usize).wrapping_sub(1)).ok_or("invalid segment in internal reference")?.sel, off)
                }
                1 => linker.resolve(module(a)?, Import::Ordinal(b)),
                2 => {
                    let o = h + imptab + b as usize;
                    let n = u8_at(d, o)? as usize;
                    let name =
                        String::from_utf8_lossy(d.get(o + 1..o + 1 + n).ok_or("truncated import name")?).into_owned();
                    linker.resolve(module(a)?, Import::Name(&name))
                }
                _ => continue, // OSFIXUP: the image already uses the native 8087 format
            };
            apply(sbase, segs[i].size, atype, additive, loc, target);
        }
    }

    let is_dll = off(0x0C)? & 0x8000 != 0;
    if is_dll && !loads_itself {
        use_own_data(&shared, &segs, dg_index);
    }

    let resources = parse_resources(d, h, off(0x24)? as usize, off(0x26)? as usize)?;
    Ok(Ne {
        resources,
        segs,
        entries,
        module: own_name,
        names,
        is_dll,
        loads_itself,
        shared,
        dgroup: dg_index,
        stack,
        heap,
        entry: ((cs_ip >> 16) as u8, cs_ip as u16),
        stack_start: ((ss_sp >> 16) as u8, ss_sp as u16),
    })
}

/// Functions exported by a DLL start by loading DS from AX: here AX gets the data segment of the DLL.
pub fn use_own_data(functions: &[(u8, u16)], segs: &[Segment], data: Option<usize>) {
    let Some(data) = data.and_then(|i| segs.get(i)) else { return };
    for &(seg, at) in functions {
        let Some(s) = segs.get((seg as usize).wrapping_sub(1)).filter(|s| at as u32 + 3 <= s.size) else {
            continue;
        };
        let code = (s.base + at as u32) as usize as *mut [u8; 3];
        unsafe {
            if matches!(*code, [0x1E, 0x58, 0x90] | [0x8C, 0xD8, 0x90]) {
                *code = [0xB8, data.sel as u8, (data.sel >> 8) as u8]; // mov ax, data segment
            }
        }
    }
}

/// Applies a relocation (following the chain, if not additive).
fn apply(base: u32, size: u32, atype: u8, additive: bool, mut loc: u32, (sel, off): (u16, u16)) {
    let rd = |at: u32| unsafe { std::ptr::read_unaligned((base + at) as usize as *const u16) };
    let wr = |at: u32, v: u16| unsafe { std::ptr::write_unaligned((base + at) as usize as *mut u16, v) };
    // A chain longer than the segment has 16-bit offsets for is a loop in a malformed file.
    for _ in 0..=0x1_0000 {
        if loc + 2 > size {
            return;
        }
        let next = if additive { 0xFFFF } else { rd(loc) };
        match atype {
            0 => unsafe { *((base + loc) as usize as *mut u8) = off as u8 }, // LOBYTE
            2 => wr(loc, sel),                                               // selector
            3 | 11 => {
                // far pointer
                let old = if additive { rd(loc) } else { 0 };
                wr(loc, off.wrapping_add(old));
                wr(loc + 2, sel);
            }
            5 | 13 => {
                let old = if additive { rd(loc) } else { 0 };
                wr(loc, off.wrapping_add(old));
            }
            _ => {}
        }
        if next == 0xFFFF {
            return;
        }
        loc = next as u32;
    }
}

/// How much there is from the start of each segment (flags and size) to the end of the data it belongs to. The linkers of
/// 32-bit code divide data of more than 64 KiB in segments, and only the first one is ever named: they go together.
fn joined(segments: &[(u16, usize)], dgroup: Option<usize>) -> Vec<usize> {
    const DATA: u16 = 1;
    const CODE_32: u16 = 0x2000;
    let mut sizes: Vec<usize> = segments.iter().map(|s| s.1).collect();
    for i in (1..segments.len()).rev() {
        let (flags, size) = segments[i - 1];
        let wide = flags & (DATA | CODE_32) == DATA | CODE_32 && size == 0x1_0000;
        if wide && flags == segments[i].0 && dgroup != Some(i) && dgroup != Some(i - 1) {
            sizes[i - 1] += sizes[i];
        }
    }
    sizes
}

/// The resources of a file that is not being loaded; none if it is not a 16-bit one.
pub fn resources(d: &[u8]) -> Option<Vec<ResType>> {
    let h = u32_at(d, 0x3C).ok()? as usize;
    let off = |o: usize| u16_at(d, h.checked_add(o)?).ok().map(usize::from);
    if d.get(h..h.checked_add(2)?) != Some(b"NE") {
        return None;
    }
    parse_resources(d, h, off(0x24)?, off(0x26)?).ok()
}

/// NE resource table: types -> resources (offset and size in bytes in the file).
fn parse_resources(d: &[u8], h: usize, rsrc: usize, restab: usize) -> Result<Vec<ResType>, String> {
    let mut out = Vec::new();
    if rsrc == restab || rsrc == 0 {
        return Ok(out); // no resources
    }
    let base = h + rsrc;
    let shift = u16_at(d, base)? as u32;
    let name_at = |o: usize| -> String {
        let p = base + o;
        let n = d.get(p).copied().unwrap_or(0) as usize;
        String::from_utf8_lossy(d.get(p + 1..p + 1 + n).unwrap_or(&[])).into_owned()
    };
    let mut p = base + 2;
    loop {
        let tid = u16_at(d, p)?;
        if tid == 0 {
            break;
        }
        let count = u16_at(d, p + 2)? as usize;
        let key = if tid & 0x8000 != 0 { ResKey::Id(tid & 0x7FFF) } else { ResKey::Name(name_at(tid as usize)) };
        p += 8;
        let mut entries = Vec::new();
        for _ in 0..count {
            let (o, l, _fl, id) =
                (u16_at(d, p)? as u32, u16_at(d, p + 2)? as u32, u16_at(d, p + 4)?, u16_at(d, p + 6)?);
            let k = if id & 0x8000 != 0 { ResKey::Id(id & 0x7FFF) } else { ResKey::Name(name_at(id as usize)) };
            entries.push(ResEntry { key: k, off: shl(o, shift)?, len: shl(l, shift)? });
            p += 12;
        }
        out.push(ResType { key, entries });
    }
    Ok(out)
}

/// The data of an iterated segment: pieces with the number of times that each one repeats, its size and its bytes.
fn expand(mut src: &[u8], most: usize) -> Vec<u8> {
    let mut out = Vec::new();
    while let [a, b, c, d, rest @ ..] = src {
        let (times, size) = (u16::from_le_bytes([*a, *b]) as usize, u16::from_le_bytes([*c, *d]) as usize);
        let Some(piece) = rest.get(..size).filter(|_| out.len() + times * size <= most) else { break };
        out.extend(piece.repeat(times));
        src = &rest[size..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put16(d: &mut [u8], o: usize, v: u16) {
        d[o..o + 2].copy_from_slice(&v.to_le_bytes());
    }

    /// A minimal valid NE file: one 16-byte code segment (with one relocation: a far pointer to the
    /// imported ordinal 5 of KERNEL), one exported entry point, no resources.
    fn sample() -> Vec<u8> {
        let mut d = vec![0u8; 0x11A];
        d[0..2].copy_from_slice(b"MZ");
        d[0x3C] = 0x40;
        let h = 0x40;
        d[h..h + 2].copy_from_slice(b"NE");
        put16(&mut d, h + 0x04, 0x58); // entry table
        d[h + 0x14..h + 0x18].copy_from_slice(&[0, 0, 1, 0]); // CS:IP = segment 1, offset 0
        put16(&mut d, h + 0x1C, 1); // segments
        put16(&mut d, h + 0x1E, 1); // imported modules
        put16(&mut d, h + 0x22, 0x40); // segment table
        put16(&mut d, h + 0x24, 0x48); // resource table (same as the resident names: none)
        put16(&mut d, h + 0x26, 0x48);
        put16(&mut d, h + 0x28, 0x4A); // module reference table
        put16(&mut d, h + 0x2A, 0x4C); // imported names table
        put16(&mut d, h + 0x32, 4); // alignment shift: 16-byte sectors
        // segment table: sector 0x10 (offset 0x100), length 0x10, relocations, minalloc 0x10
        put16(&mut d, h + 0x40, 0x10);
        put16(&mut d, h + 0x42, 0x10);
        put16(&mut d, h + 0x44, 0x100);
        put16(&mut d, h + 0x46, 0x10);
        put16(&mut d, h + 0x4A, 1); // module 1 is at offset 1 of the imported names table
        d[h + 0x4D] = 6;
        d[h + 0x4E..h + 0x54].copy_from_slice(b"KERNEL");
        d[h + 0x58..h + 0x5C].copy_from_slice(&[1, 1, 0, 0]); // 1 fixed entry in segment 1, flags 0
        d[0x100..0x110].fill(0x90);
        put16(&mut d, 0x110, 1); // one relocation: far pointer, import by ordinal
        d[0x112] = 3;
        d[0x113] = 1;
        put16(&mut d, 0x114, 0); // at offset 0
        put16(&mut d, 0x116, 1); // module 1
        put16(&mut d, 0x118, 5); // ordinal 5
        d
    }

    #[derive(Default)]
    struct Fixed(Vec<Exports>);

    impl Linker for Fixed {
        fn offer(&mut self, exports: Exports) {
            self.0.push(exports);
        }

        fn resolve(&mut self, module: &str, import: Import) -> (u16, u16) {
            // two libraries may need each other, so what this one has comes before what it needs
            assert_eq!(self.0.len(), 1);
            let Import::Ordinal(ordinal) = import else { return (0, 0) };
            (if module == "KERNEL" { 0x1234 } else { 0 }, 0x5000u16.wrapping_add(ordinal))
        }
    }

    #[test]
    fn loads_segments_entries_modules_and_relocations() {
        let mut linker = Fixed::default();
        let ne = load(&sample(), &mut linker).expect("valid NE");
        assert_eq!(ne.segs.len(), 1);
        assert_eq!(ne.entries, [Some((1, 0))]);
        assert_eq!(ne.entry, (1, 0));
        assert_eq!(linker.0[0].address(&Import::Ordinal(1)), Some((ne.segs[0].sel, 0)));
        assert_eq!(linker.0[0].address(&Import::Ordinal(2)), None);
        assert!(ne.resources.is_empty());
        // the relocation wrote the resolved far pointer into the segment
        let p = ne.segs[0].base as usize as *const u16;
        let (off, sel) = unsafe { (p.read_unaligned(), p.add(1).read_unaligned()) };
        assert_eq!((off, sel), (0x5005, 0x1234));
    }

    #[test]
    fn data_has_all_that_an_offset_reaches() {
        const FLAGS: usize = 0x40 + 0x44;
        let limit = |file: &[u8]| {
            let ne = load(file, &mut Fixed::default()).expect("valid NE");
            ldt::lookup(ne.segs[0].sel).expect("a segment").limit
        };
        let mut file = sample();
        assert_eq!(limit(&file), 0xFFF);
        file[FLAGS] |= 1; // data
        assert_eq!(limit(&file), 0xFFFF);
    }

    #[test]
    fn rejects_what_is_not_an_ne_executable() {
        assert!(load(b"", &mut Fixed::default()).is_err());
        assert!(load(b"MZ", &mut Fixed::default()).is_err());
        let mut d = sample();
        d[0x40..0x42].copy_from_slice(b"PE");
        assert_eq!(load(&d, &mut Fixed::default()).err().as_deref(), Some("not an NE executable"));
    }

    #[test]
    fn malformed_tables_are_errors() {
        let mut d = sample();
        put16(&mut d, 0x40 + 0x32, 40); // alignment shift out of range
        assert!(load(&d, &mut Fixed::default()).is_err());
        let mut d = sample();
        put16(&mut d, 0x116, 9); // relocation names a module that does not exist
        assert!(load(&d, &mut Fixed::default()).is_err());
        let mut d = sample();
        d.truncate(0x105); // segment data cut short
        assert!(load(&d, &mut Fixed::default()).is_err());
    }

    #[test]
    fn data_divided_in_segments_goes_together() {
        const K64: usize = 0x1_0000;
        let all = [(0x2D50, K64), (0x2C71, K64), (0x2C71, K64), (0x2C71, 100), (0xD61, K64), (0xD61, 50)];
        assert_eq!(joined(&all, Some(5)), [K64, 2 * K64 + 100, K64 + 100, 100, K64, 50]);
        assert_eq!(joined(&all, Some(2)), [K64, K64, K64, 100, K64, 50]);
        assert_eq!(joined(&[], None), []);
    }

    #[test]
    fn iterated_data_is_expanded() {
        let data = [3, 0, 2, 0, 7, 8, 1, 0, 1, 0, 9];
        assert_eq!(super::expand(&data, 100), [7, 8, 7, 8, 7, 8, 9]);
        assert_eq!(super::expand(&data, 6), [7, 8, 7, 8, 7, 8]); // never more than the segment
    }
}
