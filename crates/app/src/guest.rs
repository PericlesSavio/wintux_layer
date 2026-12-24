//! The only place that reads and writes the memory of the game.
//!
//! The game shares the process and may change its memory at any time, so values are always copied and no
//! reference to it is ever handed out. The game may pass any address: null and the first 64 KB, which Windows
//! never uses, are refused here; any other invalid address is discovered by the copy itself.
//! Either way the function called by the game fails, and none of our code is interrupted in the middle.

use std::arch::global_asm;
use std::sync::atomic::AtomicU32;

/// Size of the area at the start of memory that is never valid.
const NULL_AREA: u32 = 0x1_0000;

/// An address in the memory of the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Address(pub u32);

/// The game passed an address without memory, or that it may not use.
#[derive(Debug, PartialEq, Eq)]
pub struct BadAddress;

impl Address {
    /// Checks that `size` bytes from here do not touch the null area nor go past the end of memory.
    fn check(self, size: usize) -> Result<usize, BadAddress> {
        let start = self.0 as usize;
        if self.0 < NULL_AREA || start.checked_add(size).is_none() {
            return Err(BadAddress);
        }
        Ok(start)
    }

    /// The address `distance` bytes ahead.
    pub fn after(self, distance: u32) -> Result<Self, BadAddress> {
        self.0.checked_add(distance).map(Self).ok_or(BadAddress)
    }

    /// Copies bytes out of the game.
    pub fn read(self, into: &mut [u8]) -> Result<(), BadAddress> {
        let start = self.check(into.len())?;
        let from = std::ptr::with_exposed_provenance::<u8>(start);
        // SAFETY: `into` is ours, so it does not overlap memory of the game. An address that the game made up
        // makes `copy` stop and answer that it failed.
        if unsafe { wintux_copy(into.as_mut_ptr(), from, into.len()) } == 0 { Ok(()) } else { Err(BadAddress) }
    }

    /// Copies bytes into the game.
    pub fn write(self, bytes: &[u8]) -> Result<(), BadAddress> {
        let start = self.check(bytes.len())?;
        let to = std::ptr::with_exposed_provenance_mut::<u8>(start);
        // SAFETY: as in `read`, with the copy in the other direction.
        if unsafe { wintux_copy(to, bytes.as_ptr(), bytes.len()) } == 0 { Ok(()) } else { Err(BadAddress) }
    }

    /// Copies a text that ends with a zero byte, without the zero. `None` when it is longer than `limit`.
    pub fn read_text(self, limit: u32) -> Result<Option<Vec<u8>>, BadAddress> {
        let mut text = Vec::new();
        // One byte at a time: the text may end right before memory that does not exist.
        for offset in 0..=limit {
            let mut byte = [0];
            self.after(offset)?.read(&mut byte)?;
            match byte {
                [0] => return Ok(Some(text)),
                [other] => text.push(other),
            }
        }
        Ok(None)
    }

    /// Copies a text of characters of 16 bits that ends with a zero, without the zero.
    pub fn read_wide_text(self) -> Result<String, BadAddress> {
        let mut units = Vec::new();
        let mut place = self;
        loop {
            let mut unit = [0; 2];
            place.read(&mut unit)?;
            if unit == [0; 2] {
                return Ok(String::from_utf16_lossy(&units));
            }
            units.push(u16::from_le_bytes(unit));
            place = place.after(2)?;
        }
    }

    /// Fills with zeros.
    pub fn clear(self, size: u32) -> Result<(), BadAddress> {
        const ZEROS: [u8; 0x1000] = [0; 0x1000];
        for start in (0..size).step_by(ZEROS.len()) {
            self.after(start)?.write(&ZEROS[..ZEROS.len().min((size - start) as usize)])?;
        }
        Ok(())
    }

    /// Copies from another place of the game. The two must not overlap.
    pub fn copy_from(self, from: Self, size: u32) -> Result<(), BadAddress> {
        let (to, from) = (self.check(size as usize)?, from.check(size as usize)?);
        let to = std::ptr::with_exposed_provenance_mut(to);
        // SAFETY: both places are of the game, and the copy stops at an address that cannot be used.
        let result = unsafe { wintux_copy(to, std::ptr::with_exposed_provenance(from), size as usize) };
        if result == 0 { Ok(()) } else { Err(BadAddress) }
    }

    pub fn read_u32(self) -> Result<u32, BadAddress> {
        let mut bytes = [0; 4];
        self.read(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }

    /// Reads numbers that come one after the other, as in most structures of Windows.
    pub fn read_numbers<const COUNT: usize>(self) -> Result<[u32; COUNT], BadAddress> {
        let mut numbers = [0; COUNT];
        for (offset, number) in (0..).step_by(4).zip(&mut numbers) {
            *number = self.after(offset)?.read_u32()?;
        }
        Ok(numbers)
    }

    pub fn write_numbers(self, numbers: &[u32]) -> Result<(), BadAddress> {
        let bytes: Vec<u8> = numbers.iter().flat_map(|number| number.to_le_bytes()).collect();
        self.write(&bytes)
    }

    /// Lets `action` use a number that several threads of the game share.
    pub fn with_shared<T>(self, action: impl FnOnce(&AtomicU32) -> T) -> Result<T, BadAddress> {
        let start = self.check(4)?;
        if !self.0.is_multiple_of(4) {
            return Err(BadAddress);
        }
        // SAFETY: adding zero proves that the address can be used and changes nothing. A bad one makes it fail.
        if unsafe { wintux_touch(start) } != 0 {
            return Err(BadAddress);
        }
        let word = std::ptr::with_exposed_provenance_mut::<u32>(self.0 as usize);
        // SAFETY: the address is aligned and has just been used; the reference does not outlive `action`.
        Ok(action(unsafe { AtomicU32::from_ptr(word) }))
    }

    pub fn write_u32(self, value: u32) -> Result<(), BadAddress> {
        self.write(&value.to_le_bytes())
    }
}

// Copies bytes and returns 0. When memory cannot be used, the signal handler moves the execution from one of the
// two instructions that touch the game to `wintux_guest_failed`, which returns 1.
global_asm!(
    ".globl wintux_copy",
    "wintux_copy:",
    "push esi",
    "push edi",
    "mov edi, [esp + 12]",
    "mov esi, [esp + 16]",
    "mov ecx, [esp + 20]",
    ".globl wintux_copy_bytes",
    "wintux_copy_bytes:",
    "rep movsb",
    "xor eax, eax",
    "pop edi",
    "pop esi",
    "ret",
    ".globl wintux_touch",
    "wintux_touch:",
    "push esi",
    "push edi",
    "mov ecx, [esp + 12]",
    "xor eax, eax",
    ".globl wintux_touch_word",
    "wintux_touch_word:",
    "lock add dword ptr [ecx], 0",
    "pop edi",
    "pop esi",
    "ret",
    ".globl wintux_guest_failed",
    "wintux_guest_failed:",
    "mov eax, 1",
    "pop edi",
    "pop esi",
    "ret",
);

unsafe extern "C" {
    fn wintux_copy(to: *mut u8, from: *const u8, size: usize) -> u32;
    fn wintux_touch(address: usize) -> u32;
    static wintux_copy_bytes: u8;
    static wintux_touch_word: u8;
    static wintux_guest_failed: u8;
}

/// Where to continue after a fault at `instruction`, if it was here.
pub fn recovery(instruction: u32) -> Option<u32> {
    let is = |place: *const u8| place.addr() == instruction as usize;
    let here = is(&raw const wintux_copy_bytes) || is(&raw const wintux_touch_word);
    here.then(|| u32::try_from((&raw const wintux_guest_failed).addr()).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_that_are_never_valid_are_refused() {
        for address in [0, 1, 0xFFFF] {
            assert_eq!(Address(address).write_u32(1), Err(BadAddress), "{address:#x}");
        }
        assert_eq!(Address(u32::MAX).read(&mut [0; 4]), Err(BadAddress));
    }

    #[test]
    fn values_can_be_copied_to_and_from_unaligned_addresses() {
        let mut memory = [0u8; 8];
        let start = u32::try_from(memory.as_mut_ptr().expose_provenance()).unwrap();
        Address(start + 1).write_u32(0x1234_5678).unwrap();
        let mut copy = [0; 6];
        Address(start).read(&mut copy).unwrap();
        assert_eq!(copy, [0, 0x78, 0x56, 0x34, 0x12, 0]);
    }

    #[test]
    fn text_ends_at_the_zero_or_is_too_long() {
        let memory = *b"game\0rest";
        let start = Address(u32::try_from(memory.as_ptr().expose_provenance()).unwrap());
        assert_eq!(start.read_text(4), Ok(Some(b"game".to_vec())));
        assert_eq!(start.read_text(3), Ok(None));
        assert_eq!(Address(0).read_text(4), Err(BadAddress));
    }
}
