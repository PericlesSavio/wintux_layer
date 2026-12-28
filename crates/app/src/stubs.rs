//! Small pieces of code, in the memory of the game, that stand for a function of Windows: one that does not exist yet,
//! which ends the program with an explanation when called, one whose calls are being recorded for `--report`, or any
//! other one, since some programs write over its first bytes to be called in its place.

use std::arch::naked_asm;
use std::collections::BTreeMap;

use crate::guest::{Address, BadAddress};
use crate::linux::Access;
use crate::memory;
use crate::report;
use crate::state;

/// Each stub is `push number; jmp function`, or only the jump, padded.
const STUB_SIZE: u32 = 16;
const BLOCK_SIZE: u32 = 0x1_0000;

#[derive(Default)]
pub struct Stubs {
    /// The part of the last block that is still free.
    free: std::ops::Range<u32>,
    by_name: BTreeMap<String, u32>,
}

impl Stubs {
    /// The address that stands for a function that does not exist.
    pub fn missing(&mut self, function: String) -> Result<u32, memory::Error> {
        self.get(function, code_address(called_missing as *const ()), |name| {
            Some(state::get().report.add_missing(name))
        })
    }

    /// The address that records each call to a function and then goes to it.
    pub fn recorded(&mut self, function: String, address: u32, argument_count: usize) -> Result<u32, memory::Error> {
        self.get(function, code_address(called_recorded as *const ()), |name| {
            Some(state::get().report.add_recorded(name, address, argument_count))
        })
    }

    /// The address that only goes to a function.
    pub fn direct(&mut self, function: String, address: u32) -> Result<u32, memory::Error> {
        self.get(function, address, |_| None)
    }

    /// The same function always has the same address, as programs expect.
    fn get(
        &mut self,
        function: String,
        target: u32,
        number: impl FnOnce(&str) -> Option<u32>,
    ) -> Result<u32, memory::Error> {
        if let Some(&address) = self.by_name.get(&function) {
            return Ok(address);
        }
        if self.free.is_empty() {
            let mut memory = state::get().memory();
            let block = memory.reserve(0, BLOCK_SIZE)?.base;
            memory.commit(block, BLOCK_SIZE, Access::Write)?;
            self.free = block..block + BLOCK_SIZE;
        }
        let address = self.free.start;
        self.free.start += STUB_SIZE;
        const PUSH: u8 = 0x68;
        const JUMP: u8 = 0xE9;
        let mut code = Vec::new();
        let mut end = address + 5;
        if let Some(number) = number(&function) {
            code.push(PUSH);
            code.extend(number.to_le_bytes());
            end += 5;
        }
        code.push(JUMP);
        // The distance is counted from the end of the instruction.
        code.extend(target.wrapping_sub(end).to_le_bytes());
        Address(address).write(&code).map_err(|BadAddress| memory::Error::InvalidAddress)?;
        self.by_name.insert(function, address);
        Ok(address)
    }
}

fn code_address(function: *const ()) -> u32 {
    u32::try_from(function.addr()).unwrap_or_default()
}

/// Arrives here with the number and the return address on the stack, which become the arguments.
#[unsafe(naked)]
extern "C" fn called_missing() -> ! {
    naked_asm!("cld", "call {explain}", "ud2", explain = sym explain_missing)
}

extern "C" fn explain_missing(number: u32, caller: u32) -> ! {
    let name = state::get().report.missing_name(number);
    report::fail(&format!("the program called {name}, which is not implemented (from {caller:#010x})"));
    report::end(1)
}

/// `record` changes the number on the stack into the address of the function, where `ret` goes. The function finds
/// the stack and the registers as if it had been called directly.
#[unsafe(naked)]
extern "C" fn called_recorded() {
    naked_asm!(
        "push eax",
        "push ecx",
        "push edx",
        "lea eax, [esp + 12]",
        "push eax",
        "call {record}",
        "add esp, 4",
        "pop edx",
        "pop ecx",
        "pop eax",
        "ret",
        record = sym record,
    )
}

/// `stack` is where the number is. After it come the return address and the arguments.
extern "C" fn record(stack: Address) {
    if let Err(BadAddress) = state::get().report.record_call(stack) {
        report::fail("the stack of the program is damaged");
        report::end(1)
    }
}
