//! Small pieces of code, in the memory of the game, that stand for a function of Windows: one that does not exist yet,
//! which ends the program with an explanation when called, one whose calls are recorded for the report of an error, or any
//! other one, since some programs write over its first bytes to be called in its place.

use std::arch::naked_asm;
use std::collections::BTreeMap;

use crate::calls;
use crate::guest::{Address, BadAddress};
use crate::linux::Access;
use crate::memory;
use crate::report;
use crate::state;

/// Each stub is `jmp function`, padded. Before it may come `push number`, and `call record` after that.
const STUB_SIZE: u32 = 16;
const BLOCK_SIZE: u32 = 0x1_0000;
// The instructions of a stub, each one with a number of 32 bits.
const PUSH: u8 = 0x68;
const CALL: u8 = 0xE8;
const JUMP: u8 = 0xE9;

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
            vec![(PUSH, state::get().report.add_missing(name))]
        })
    }

    /// The address that records each call to a function and then goes to it.
    pub fn recorded(&mut self, function: String, address: u32, argument_count: usize) -> Result<u32, memory::Error> {
        self.get(function, address, |name| {
            let number = calls::number(state::get().report.add_recorded(name), argument_count);
            vec![(PUSH, number), (CALL, code_address(called_recorded as *const ()))]
        })
    }

    /// The address that only goes to a function.
    pub fn direct(&mut self, function: String, address: u32) -> Result<u32, memory::Error> {
        self.get(function, address, |_| Vec::new())
    }

    /// The same function always has the same address, as programs expect.
    fn get(
        &mut self,
        function: String,
        target: u32,
        before: impl FnOnce(&str) -> Vec<(u8, u32)>,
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
        let mut code = Vec::new();
        let mut end = address;
        for (instruction, value) in before(&function).into_iter().chain([(JUMP, target)]) {
            end += 5;
            code.push(instruction);
            // The distance is counted from the end of the instruction.
            let value = if instruction == PUSH { value } else { value.wrapping_sub(end) };
            code.extend(value.to_le_bytes());
        }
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

/// Arrives here from the stub, which then goes to the function: it finds the stack and the registers as if it had been
/// called directly.
#[unsafe(naked)]
extern "C" fn called_recorded() {
    naked_asm!(
        "push eax",
        "push ecx",
        "push edx",
        // After the three registers and the place in the stub: the number and, before the arguments, who called.
        "lea eax, [esp + 20]",
        "push eax",
        "push dword ptr [esp + 20]",
        "call {record}",
        "add esp, 8",
        "pop edx",
        "pop ecx",
        "pop eax",
        "ret 4",
        record = sym record,
    )
}

extern "C" fn record(number: u32, stack: Address) {
    calls::record(number, stack);
}
