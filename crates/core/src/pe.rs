//! Reader of PE32 files: the 32-bit executables and DLLs of Windows.
//!
//! Layout from Microsoft's "PE Format" documentation. Files may be damaged on purpose or by accident:
//! every read is checked and nothing here may panic. Adapted from winlayer's `pe.rs`.

use std::collections::BTreeMap;
use std::fmt;

use crate::bytes::{self, OutOfBounds};

const MACHINE_I386: u16 = 0x014C;
const MACHINE_AMD64: u16 = 0x8664;
const MAGIC_PE32: u16 = 0x010B;
const PAGE: u32 = 0x1000;
/// The loader of Windows reads section data from the start of its 512-byte sector.
const SECTOR: u32 = 0x200;
const FILE_IS_DLL: u16 = 0x2000;
const SECTION_IS_WRITABLE: u32 = 0x8000_0000;
/// Set in an import entry when the function is known by number instead of by name.
const BY_ORDINAL: u32 = 0x8000_0000;
/// Far above any real program; stops damaged files from asking for endless work.
const MAX_IMPORTS: usize = 0x1_0000;
const MAX_EXPORTS: u32 = 0x1_0000;
/// Far above any game of the era; stops damaged files from asking for all the memory.
const MAX_IMAGE: u32 = 0x1000_0000;
/// Longest name accepted for a DLL or function.
const MAX_NAME: u32 = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// No "MZ" at the start: not a program at all.
    NotExecutable,
    Dos,
    /// NE: programs for Windows 3.x.
    Win16,
    /// LE or LX: DOS extenders, Windows 9x drivers and OS/2.
    Linear,
    Win64,
    /// For Windows on a processor that is not from Intel or AMD.
    OtherProcessor,
    /// It has the header of a 32-bit program, and almost nothing for the processor: it needs the .NET runtime.
    DotNet,
    /// A library, where a program was needed.
    Dll,
    Truncated(OutOfBounds),
    /// An address of the program that has no data in the file.
    BadAddress(u32),
    TooManyImports,
    TooManyExports,
    /// A kind of address correction that 32-bit programs do not use.
    BadRelocation(u16),
    NameTooLong(u32),
    ImageTooBig(u32),
    /// A section that does not start at a page or ends outside the program.
    BadSection(u32),
}

const ONLY: &str = "Only 16-bit and 32-bit Windows programs are supported";

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotExecutable => write!(f, "not a Windows program"),
            Self::Dos => write!(f, "this is an MS-DOS program. {ONLY}"),
            Self::Win16 => write!(f, "this is a 16-bit Windows program. {ONLY}"),
            Self::Linear => write!(f, "this is a DOS extender program or a driver. {ONLY}"),
            Self::Win64 => write!(f, "this is a 64-bit Windows program. {ONLY}"),
            Self::OtherProcessor => write!(f, "this program is for another kind of processor. {ONLY}"),
            Self::DotNet => write!(f, "this is a .NET program. {ONLY}"),
            Self::Dll => write!(f, "this is a DLL, not a program"),
            Self::Truncated(read) => write!(f, "damaged file: {read}"),
            Self::BadAddress(rva) => write!(f, "damaged file: address {rva:#x} is not in any section"),
            Self::TooManyImports => write!(f, "damaged file: too many imported functions"),
            Self::TooManyExports => write!(f, "damaged file: too many exported functions"),
            Self::BadRelocation(kind) => write!(f, "address correction of unknown kind {kind}"),
            Self::NameTooLong(rva) => write!(f, "damaged file: the name at address {rva:#x} does not end"),
            Self::ImageTooBig(size) => write!(f, "the program asks for too much memory ({size:#x} bytes)"),
            Self::BadSection(rva) => write!(f, "the section at address {rva:#x} has an unsupported position"),
        }
    }
}

impl std::error::Error for Error {}

impl From<OutOfBounds> for Error {
    fn from(error: OutOfBounds) -> Self {
        Self::Truncated(error)
    }
}

/// A function asked from a DLL.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Function {
    Name(String),
    Ordinal(u16),
}

impl fmt::Display for Function {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(name) => write!(f, "{name}"),
            Self::Ordinal(ordinal) => write!(f, "#{ordinal}"),
        }
    }
}

/// The functions a program takes from one DLL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    /// As written in the file.
    pub dll: String,
    pub functions: Vec<Function>,
    /// Where the program expects the address of each function, one `u32` after the other.
    pub address_table: u32,
}

/// The functions that a DLL offers: the address of each one, relative to its base.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exports {
    names: BTreeMap<String, u32>,
    first_ordinal: u32,
    by_ordinal: Vec<u32>,
}

impl Exports {
    pub fn find(&self, function: &Function) -> Option<u32> {
        match function {
            Function::Name(name) => self.names.get(name).copied(),
            Function::Ordinal(ordinal) => {
                let index = u32::from(*ordinal).checked_sub(self.first_ordinal)?;
                // Zero marks a number without function.
                self.by_ordinal.get(usize::try_from(index).ok()?).copied().filter(|&rva| rva != 0)
            }
        }
    }
}

/// Where a part of the program goes in memory (RVA: relative to its base) and where it is in the file.
struct Section {
    rva: u32,
    file_offset: u32,
    file_size: u32,
    /// Size in memory; what the file does not have starts as zeros.
    memory_size: u32,
    writable: bool,
}

/// A run of pages that the program may write to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pages {
    pub rva: u32,
    pub size: u32,
}

/// A program or DLL, read but not loaded.
pub struct Program<'a> {
    data: &'a [u8],
    headers_size: u32,
    sections: Vec<Section>,
    exports_rva: u32,
    imports_rva: u32,
    /// Where the resources are. Zero when there are none.
    pub resources: u32,
    /// Where the variables that each thread has for itself are described. Zero when there are none.
    pub thread_data: u32,
    /// Address and size of the table of corrections.
    relocations: (u32, u32),
    pub is_dll: bool,
    /// The address the program was built for.
    pub base: u32,
    /// Size in memory, in whole pages.
    pub size: u32,
    /// RVA of the first instruction; zero when there is none.
    pub entry: u32,
    pub stack_size: u32,
}

impl<'a> Program<'a> {
    /// Reads a program that can be started, which a DLL is not.
    pub fn read_game(data: &'a [u8]) -> Result<Self, Error> {
        let program = Self::read(data)?;
        if program.is_dll || program.entry == 0 { Err(Error::Dll) } else { Ok(program) }
    }

    pub fn read(data: &'a [u8]) -> Result<Self, Error> {
        if data.get(..2) != Some(b"MZ") {
            return Err(Error::NotExecutable);
        }
        // A DOS program has anything here, or is too short to have it.
        let header = bytes::u32_at(data, 0x3C).map_err(|_| Error::Dos)?;
        match bytes::slice(data, header, 4) {
            Ok(b"PE\0\0") => {}
            Ok([b'N', b'E', ..]) => return Err(Error::Win16),
            Ok([b'L', b'E' | b'X', ..]) => return Err(Error::Linear),
            _ => return Err(Error::Dos),
        }
        // `header + 4` was just read, so these small sums only overflow in a file of almost 4 GB.
        let at = |offset: u32| header.saturating_add(offset);
        let optional = |offset: u32| bytes::u32_at(data, at(24).saturating_add(offset));
        match (bytes::u16_at(data, at(4))?, bytes::u16_at(data, at(24))?) {
            (MACHINE_I386, MAGIC_PE32) => {}
            (MACHINE_AMD64, _) => return Err(Error::Win64),
            _ => return Err(Error::OtherProcessor),
        }
        let section_count = bytes::u16_at(data, at(6))?;
        let optional_size = bytes::u16_at(data, at(20))?;
        let size = optional(56)?;
        let directory_count = optional(92)?;
        let directory = |index: u32| -> Result<(u32, u32), Error> {
            if index < directory_count {
                Ok((optional(96 + index * 8)?, optional(100 + index * 8)?))
            } else {
                Ok((0, 0))
            }
        };
        let (exports_rva, _) = directory(0)?;
        let (imports_rva, _) = directory(1)?;
        let (resources, _) = directory(2)?;
        let relocations = directory(5)?;
        let (thread_data, _) = directory(9)?;
        if directory(14)? != (0, 0) {
            return Err(Error::DotNet);
        }

        let mut sections = Vec::with_capacity(usize::from(section_count));
        let mut entry = at(24).saturating_add(u32::from(optional_size));
        for _ in 0..section_count {
            let field = |offset: u32| bytes::u32_at(data, entry.saturating_add(offset));
            let (virtual_size, rva, raw_size, raw_offset) = (field(8)?, field(12)?, field(16)?, field(20)?);
            // Old linkers leave the virtual size at zero. A raw offset of zero means no data in the file.
            let wanted = if virtual_size == 0 { raw_size } else { virtual_size };
            let memory_size = wanted.checked_next_multiple_of(PAGE).unwrap_or(u32::MAX);
            sections.push(Section {
                rva,
                file_offset: raw_offset - raw_offset % SECTOR,
                file_size: if raw_offset == 0 { 0 } else { raw_size.min(memory_size) },
                memory_size,
                writable: field(36)? & SECTION_IS_WRITABLE != 0,
            });
            entry = entry.saturating_add(40);
        }
        Ok(Self {
            data,
            headers_size: optional(60)?,
            sections,
            exports_rva,
            imports_rva,
            resources,
            thread_data,
            relocations,
            is_dll: bytes::u16_at(data, at(22))? & FILE_IS_DLL != 0,
            base: optional(28)?,
            size: size.checked_next_multiple_of(PAGE).ok_or(Error::ImageTooBig(size))?,
            entry: optional(16)?,
            stack_size: optional(72)?,
        })
    }

    /// The program as it must be in memory, before the addresses of the imported functions are filled in.
    pub fn image(&self) -> Result<Vec<u8>, Error> {
        if self.size > MAX_IMAGE {
            return Err(Error::ImageTooBig(self.size));
        }
        let size = usize::try_from(self.size).map_err(|_| Error::ImageTooBig(self.size))?;
        let mut image = Vec::new();
        image.try_reserve_exact(size).map_err(|_| Error::ImageTooBig(self.size))?;
        image.resize(size, 0);
        let headers = bytes::slice(self.data, 0, self.headers_size)?;
        image.get_mut(..headers.len()).ok_or(Error::BadSection(0))?.copy_from_slice(headers);
        for section in &self.sections {
            let bad = Error::BadSection(section.rva);
            let end = section.rva.checked_add(section.memory_size).ok_or(bad.clone())?;
            if section.rva % PAGE != 0 || end > self.size {
                return Err(bad);
            }
            let contents = bytes::slice(self.data, section.file_offset, section.file_size)?;
            let start = usize::try_from(section.rva).map_err(|_| bad.clone())?;
            image
                .get_mut(start..)
                .and_then(|rest| rest.get_mut(..contents.len()))
                .ok_or(bad)?
                .copy_from_slice(contents);
        }
        Ok(image)
    }

    /// The parts that the program may write to. The rest is read-only. The resources are always among them: Windows lets
    /// a program that writes there go on, and some do by mistake, as The Reap.
    pub fn writable_pages(&self) -> impl Iterator<Item = Pages> {
        let has_resources = |section: &Section| {
            self.resources != 0 && self.resources.checked_sub(section.rva).is_some_and(|at| at < section.memory_size)
        };
        let writable = self
            .sections
            .iter()
            .filter(move |section| (section.writable || has_resources(section)) && section.memory_size > 0);
        writable.map(|section| Pages { rva: section.rva, size: section.memory_size })
    }

    /// The file contents from an address up to the end of its section.
    fn data_at(&self, rva: u32) -> Result<&'a [u8], Error> {
        let bad = Error::BadAddress(rva);
        // The headers are loaded at the start of the program, as if they were a section.
        let headers = (0, 0, self.headers_size);
        let sections = self.sections.iter().map(|section| (section.rva, section.file_offset, section.file_size));
        let (skipped, file_offset, file_size) = std::iter::once(headers)
            .chain(sections)
            .filter_map(|(start, offset, size)| Some((rva.checked_sub(start)?, offset, size)))
            .find(|&(skipped, _, size)| skipped < size)
            .ok_or(bad.clone())?;
        let offset = file_offset.checked_add(skipped).ok_or(bad.clone())?;
        let start = usize::try_from(offset).map_err(|_| bad.clone())?;
        let size = usize::try_from(file_size - skipped).map_err(|_| bad.clone())?;
        let rest = self.data.get(start..).ok_or(bad)?;
        Ok(&rest[..size.min(rest.len())])
    }

    fn u32_at_address(&self, rva: u32) -> Result<u32, Error> {
        Ok(bytes::u32_at(self.data_at(rva)?, 0)?)
    }

    fn name_at_address(&self, rva: u32) -> Result<String, Error> {
        let bytes = self.data_at(rva)?;
        let limit = usize::try_from(MAX_NAME).unwrap_or(usize::MAX).min(bytes.len());
        let length = bytes[..limit].iter().position(|&byte| byte == 0).ok_or(Error::NameTooLong(rva))?;
        Ok(String::from_utf8_lossy(&bytes[..length]).into_owned())
    }

    /// Lists the functions that the program takes from DLLs.
    pub fn imports(&self) -> Result<Vec<Import>, Error> {
        let mut imports = Vec::new();
        let mut budget = MAX_IMPORTS;
        if self.imports_rva == 0 {
            return Ok(imports);
        }
        let mut entry = self.imports_rva;
        loop {
            let lookup_table = self.u32_at_address(entry)?;
            let name = self.u32_at_address(next(entry, 12)?)?;
            let address_table = self.u32_at_address(next(entry, 16)?)?;
            if name == 0 || address_table == 0 {
                return Ok(imports);
            }
            budget = budget.checked_sub(1).ok_or(Error::TooManyImports)?;
            // Borland's linker leaves the lookup table empty; the address table holds a copy of it.
            let table = if lookup_table == 0 { address_table } else { lookup_table };
            let functions = self.functions(table, &mut budget)?;
            imports.push(Import { dll: self.name_at_address(name)?, functions, address_table });
            entry = next(entry, 20)?;
        }
    }

    /// Lists the functions that the DLL offers.
    pub fn exports(&self) -> Result<Exports, Error> {
        if self.exports_rva == 0 {
            return Ok(Exports::default());
        }
        let field = |offset: u32| self.u32_at_address(next(self.exports_rva, offset)?);
        let (first_ordinal, function_count, name_count) = (field(16)?, field(20)?, field(24)?);
        let (functions, names, name_ordinals) = (field(28)?, field(32)?, field(36)?);
        if function_count > MAX_EXPORTS || name_count > MAX_EXPORTS {
            return Err(Error::TooManyExports);
        }
        let by_ordinal = (0..function_count)
            .map(|index| self.u32_at_address(next(functions, index * 4)?))
            .collect::<Result<Vec<_>, _>>()?;
        let mut exports = Exports { names: BTreeMap::new(), first_ordinal, by_ordinal };
        for index in 0..name_count {
            let name = self.name_at_address(self.u32_at_address(next(names, index * 4)?)?)?;
            let place = next(name_ordinals, index * 2)?;
            let position = usize::from(bytes::u16_at(self.data_at(place)?, 0)?);
            exports.names.insert(name, *exports.by_ordinal.get(position).ok_or(Error::BadAddress(place))?);
        }
        Ok(exports)
    }

    /// Whether the program can be loaded at another address.
    pub fn can_move(&self) -> bool {
        self.relocations != (0, 0)
    }

    /// Corrects the addresses inside the image, which will be `distance` bytes ahead of where it was built for.
    pub fn relocate(&self, image: &mut [u8], distance: u32) -> Result<(), Error> {
        const NOTHING: u16 = 0;
        const WHOLE_ADDRESS: u16 = 3;
        let (mut block, size) = self.relocations;
        let end = next(block, size)?;
        while block < end {
            // Each block has the address of a page, its own size and one number for each correction in the page.
            let (page, block_size) = (self.u32_at_address(block)?, self.u32_at_address(next(block, 4)?)?);
            if block_size < 8 {
                break;
            }
            for entry in (8..block_size - 1).step_by(2) {
                let correction = bytes::u16_at(self.data_at(next(block, entry)?)?, 0)?;
                match correction >> 12 {
                    NOTHING => {}
                    WHOLE_ADDRESS => {
                        let place = next(page, u32::from(correction & 0xFFF))?;
                        let field =
                            usize::try_from(place).ok().and_then(|place| image.get_mut(place..)?.first_chunk_mut());
                        let field: &mut [u8; 4] = field.ok_or(Error::BadAddress(place))?;
                        *field = u32::from_le_bytes(*field).wrapping_add(distance).to_le_bytes();
                    }
                    kind => return Err(Error::BadRelocation(kind)),
                }
            }
            block = next(block, block_size)?;
        }
        Ok(())
    }

    fn functions(&self, table: u32, budget: &mut usize) -> Result<Vec<Function>, Error> {
        let mut functions = Vec::new();
        let mut entry = table;
        loop {
            let value = self.u32_at_address(entry)?;
            if value == 0 {
                return Ok(functions);
            }
            *budget = budget.checked_sub(1).ok_or(Error::TooManyImports)?;
            functions.push(if value & BY_ORDINAL == 0 {
                // The name comes after a 2-byte hint.
                Function::Name(self.name_at_address(next(value, 2)?)?)
            } else {
                let [low, high, ..] = value.to_le_bytes();
                Function::Ordinal(u16::from_le_bytes([low, high]))
            });
            entry = next(entry, 4)?;
        }
    }
}

fn next(rva: u32, distance: u32) -> Result<u32, Error> {
    rva.checked_add(distance).ok_or(Error::BadAddress(rva))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    fn imports(file: &[u8]) -> Result<Vec<Import>, Error> {
        Program::read(file)?.imports()
    }

    const HEADER: usize = 0x40;
    const OPTIONAL: usize = HEADER + 24;
    const SECTION: usize = OPTIONAL + 0xE0;
    const LOOKUP_TABLE_FIELD: usize = 0x200;

    fn put(file: &mut [u8], offset: usize, bytes: &[u8]) {
        file[offset..offset + bytes.len()].copy_from_slice(bytes);
    }

    fn put32(file: &mut [u8], offset: usize, value: u32) {
        put(file, offset, &value.to_le_bytes());
    }

    /// A program with one section (address 0x1000, file offset 0x200) that imports two names and an ordinal.
    fn sample() -> Vec<u8> {
        let mut file = vec![0; 0x400];
        put(&mut file, 0, b"MZ");
        put32(&mut file, 0x3C, 0x40);
        put(&mut file, HEADER, b"PE\0\0\x4C\x01\x01\x00");
        put(&mut file, HEADER + 20, &[0xE0, 0]);
        put(&mut file, OPTIONAL, &MAGIC_PE32.to_le_bytes());
        for (field, value) in [(16, 0x1100), (28, 0x40_0000), (56, 0x2000), (60, 0x200), (72, 0x10_0000)] {
            put32(&mut file, OPTIONAL + field, value);
        }
        put32(&mut file, OPTIONAL + 92, 16);
        put32(&mut file, OPTIONAL + 104, 0x1000);
        for (field, value) in [(8, 0x200), (12, 0x1000), (16, 0x200), (20, 0x200)] {
            put32(&mut file, SECTION + field, value);
        }
        put32(&mut file, LOOKUP_TABLE_FIELD, 0x1040);
        put32(&mut file, 0x200 + 12, 0x10C0);
        put32(&mut file, 0x200 + 16, 0x1060);
        for table in [0x240, 0x260] {
            for (index, value) in [0x1080, 0x10A0, 0x8000_0005].into_iter().enumerate() {
                put32(&mut file, table + index * 4, value);
            }
        }
        put(&mut file, 0x282, b"CreateFileA\0");
        put(&mut file, 0x2A2, b"ReadFile\0");
        put(&mut file, 0x2C0, b"KERNEL32.dll\0");
        // It offers "Twice" as number 7 and a function without name as number 9. Number 8 does not exist.
        put32(&mut file, OPTIONAL + 96, 0x10D0);
        for (field, value) in [(16, 7), (20, 3), (24, 1), (28, 0x1100), (32, 0x1110), (36, 0x1118)] {
            put32(&mut file, 0x2D0 + field, value);
        }
        put32(&mut file, 0x300, 0x1150);
        put32(&mut file, 0x308, 0x1160);
        put32(&mut file, 0x310, 0x1120);
        put(&mut file, 0x320, b"Twice\0");
        // One address to correct, at 0x1170, and the filler that keeps the table aligned.
        put32(&mut file, OPTIONAL + 136, 0x1140);
        put32(&mut file, OPTIONAL + 140, 12);
        for (offset, value) in [(0x340, 0x1000), (0x344, 12), (0x348, 0x0000_3170), (0x370, 0x40_1150)] {
            put32(&mut file, offset, value);
        }
        file
    }

    fn sample_imports() -> Vec<Import> {
        let name = |name: &str| Function::Name(name.to_owned());
        let functions = vec![name("CreateFileA"), name("ReadFile"), Function::Ordinal(5)];
        vec![Import { dll: "KERNEL32.dll".to_owned(), functions, address_table: 0x1060 }]
    }

    #[test]
    fn only_programs_that_can_start_are_games() {
        let game = |change: fn(&mut [u8])| {
            let mut file = sample();
            change(&mut file);
            Program::read_game(&file).map(drop)
        };
        assert_eq!(game(|_| ()), Ok(()));
        assert_eq!(game(|file| put(file, HEADER + 22, &FILE_IS_DLL.to_le_bytes())), Err(Error::Dll));
        assert_eq!(game(|file| put32(file, OPTIONAL + 16, 0)), Err(Error::Dll));
        assert_eq!(game(|file| put32(file, OPTIONAL + 96 + 14 * 8, 0x1000)), Err(Error::DotNet));
    }

    #[test]
    fn names_and_ordinals_are_listed() {
        assert_eq!(imports(&sample()), Ok(sample_imports()));
    }

    #[test]
    fn empty_lookup_table_falls_back_to_the_address_table() {
        let mut file = sample();
        put32(&mut file, LOOKUP_TABLE_FIELD, 0);
        assert_eq!(imports(&file), Ok(sample_imports()));
    }

    #[test]
    fn section_without_virtual_size_uses_the_size_in_the_file() {
        let mut file = sample();
        put32(&mut file, SECTION + 8, 0);
        assert_eq!(imports(&file), Ok(sample_imports()));
    }

    #[test]
    fn section_offset_is_rounded_down_to_its_sector() {
        let mut file = sample();
        put32(&mut file, SECTION + 20, 0x210);
        assert_eq!(imports(&file), Ok(sample_imports()));
    }

    #[test]
    fn program_without_imports_has_an_empty_list() {
        let mut file = sample();
        put32(&mut file, OPTIONAL + 104, 0);
        assert_eq!(imports(&file), Ok(Vec::new()));
    }

    #[test]
    fn other_kinds_of_file_are_told_apart() {
        let with_signature = |signature: &[u8]| {
            let mut file = sample();
            put(&mut file, HEADER, signature);
            imports(&file)
        };
        assert_eq!(imports(b""), Err(Error::NotExecutable));
        assert_eq!(imports(b"MZ"), Err(Error::Dos));
        assert_eq!(with_signature(b"\0\0\0\0"), Err(Error::Dos));
        assert_eq!(with_signature(b"NE\0\0"), Err(Error::Win16));
        assert_eq!(with_signature(b"LE\0\0"), Err(Error::Linear));
        assert_eq!(with_signature(b"PE\0\0\x64\x86"), Err(Error::Win64));
        assert_eq!(with_signature(b"PE\0\0\xC0\x01"), Err(Error::OtherProcessor));
    }

    #[test]
    fn table_that_leaves_its_section_is_an_error() {
        let mut file = sample();
        put32(&mut file, LOOKUP_TABLE_FIELD, 0x11FC);
        put32(&mut file, 0x3FC, 0x8000_0001);
        assert_eq!(imports(&file), Err(Error::BadAddress(0x1200)));
    }

    #[test]
    fn image_has_headers_and_sections_in_their_places_and_zeros_elsewhere() {
        let file = sample();
        let program = Program::read(&file).unwrap();
        let image = program.image().unwrap();
        assert_eq!((program.base, program.size, program.entry), (0x40_0000, 0x2000, 0x1100));
        assert_eq!(image.len(), 0x2000);
        assert_eq!(image[..0x200], file[..0x200]);
        assert_eq!(image[0x1000..0x1200], file[0x200..]);
        assert!(image[0x200..0x1000].iter().chain(&image[0x1200..]).all(|&byte| byte == 0));
    }

    #[test]
    fn section_with_file_offset_zero_starts_as_zeros() {
        let mut file = sample();
        put32(&mut file, SECTION + 20, 0);
        let image = Program::read(&file).unwrap().image().unwrap();
        assert!(image[0x1000..].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn only_sections_marked_as_writable_are_writable() {
        let mut file = sample();
        assert_eq!(Program::read(&file).unwrap().writable_pages().count(), 0);
        put32(&mut file, SECTION + 36, SECTION_IS_WRITABLE);
        let pages: Vec<_> = Program::read(&file).unwrap().writable_pages().collect();
        assert_eq!(pages, [Pages { rva: 0x1000, size: 0x1000 }]);
    }

    #[test]
    fn section_of_the_resources_is_writable() {
        let mut file = sample();
        put32(&mut file, OPTIONAL + 112, 0x1000);
        put32(&mut file, OPTIONAL + 116, 0x10);
        assert_eq!(Program::read(&file).unwrap().writable_pages().count(), 1);
    }

    #[test]
    fn impossible_images_are_errors() {
        let image_with = |field: usize, value: u32| {
            let mut file = sample();
            put32(&mut file, field, value);
            Program::read(&file)?.image()
        };
        assert_eq!(image_with(OPTIONAL + 56, MAX_IMAGE + PAGE), Err(Error::ImageTooBig(MAX_IMAGE + PAGE)));
        assert_eq!(image_with(OPTIONAL + 56, u32::MAX), Err(Error::ImageTooBig(u32::MAX)));
        assert_eq!(image_with(OPTIONAL + 56, 0x1000), Err(Error::BadSection(0x1000)));
        assert_eq!(image_with(SECTION + 12, 0x1010), Err(Error::BadSection(0x1010)));
        assert_eq!(image_with(SECTION + 12, 0xFFFF_F000), Err(Error::BadSection(0xFFFF_F000)));
        assert!(matches!(image_with(SECTION + 20, 0x400), Err(Error::Truncated(_))));
    }

    #[test]
    fn endless_imports_stop_at_the_limit() {
        let mut file = sample();
        file.resize(0x10_0000, 0xFF);
        put32(&mut file, SECTION + 8, 0x10_0000);
        put32(&mut file, SECTION + 16, 0x10_0000);
        put32(&mut file, LOOKUP_TABLE_FIELD, 0x2000);
        assert_eq!(imports(&file), Err(Error::TooManyImports));
    }

    #[test]
    fn file_cut_anywhere_never_panics() {
        let file = sample();
        for length in 0..file.len() {
            // Only the absence of a panic matters: some cuts remove nothing but padding.
            let _ = imports(&file[..length]);
            let _ = Program::read(&file[..length]).and_then(|program| program.image());
        }
        assert!(imports(&file[..0x2C4]).is_err());
    }

    #[test]
    fn exports_are_found_by_name_and_by_number() {
        let file = sample();
        let exports = Program::read(&file).unwrap().exports().unwrap();
        let find = |function| exports.find(&function);
        assert_eq!(find(Function::Name("Twice".to_owned())), Some(0x1150));
        assert_eq!(find(Function::Name("twice".to_owned())), None);
        let numbers = [6, 7, 8, 9, 10].map(|number| find(Function::Ordinal(number)));
        assert_eq!(numbers, [None, Some(0x1150), None, Some(0x1160), None]);
    }

    #[test]
    fn moved_program_has_its_addresses_corrected() {
        let file = sample();
        let program = Program::read(&file).unwrap();
        let mut image = program.image().unwrap();
        let before = image.clone();
        program.relocate(&mut image, 0x10_0000u32.wrapping_neg()).unwrap();
        assert_eq!(bytes::u32_at(&image, 0x1170), Ok(0x30_1150));
        assert_eq!(image.iter().zip(&before).filter(|(new, old)| new != old).count(), 1);
    }

    #[test]
    fn unknown_correction_is_an_error() {
        let mut file = sample();
        put32(&mut file, 0x348, 0x0000_A170);
        let program = Program::read(&file).unwrap();
        assert_eq!(program.relocate(&mut program.image().unwrap(), 1), Err(Error::BadRelocation(10)));
    }

    #[test]
    fn random_damage_never_panics() {
        for_each_seed(20_000, |random| {
            let mut file = sample();
            for _ in 0..=random.below(8) {
                let offset = random.below(0x3FC) as usize;
                match random.below(2) {
                    0 => file[offset] = random.byte(),
                    _ => put32(&mut file, offset, random.size()),
                }
            }
            let _ = imports(&file);
            if let Ok(program) = Program::read(&file) {
                // Large but valid sizes only make the test slow.
                if program.size < 0x10_0000
                    && let Ok(mut image) = program.image()
                {
                    let _ = program.relocate(&mut image, random.size());
                }
                let _ = program.exports();
            }
        });
    }
}
