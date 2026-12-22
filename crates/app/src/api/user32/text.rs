//! Making texts.

use std::arch::naked_asm;

use wintux_core::format::{self, Values};

use crate::api::{Export, export_c};
use crate::guest::Address;
use crate::state;

pub fn exports() -> Vec<Export> {
    vec![export_c("wsprintfA", wsprintf as extern "C" fn(_, _) -> _)]
}

/// Longest model or text accepted.
const MAX_TEXT: u32 = 0x1_0000;

/// The values come after the two first arguments, as many as the model says. Rust cannot declare such a function, so
/// this only finds where they are.
#[unsafe(naked)]
extern "C" fn wsprintf(to: Address, model: Address) -> i32 {
    naked_asm!(
        "lea eax, [esp + 12]",
        "push eax",
        "push [esp + 12]",
        "push [esp + 12]",
        "call {write}",
        "add esp, 12",
        "ret",
        write = sym write,
    )
}

/// The values, one after the other in the stack of the program.
struct Stack {
    next: Address,
}

impl Values for Stack {
    fn number(&mut self) -> Option<u32> {
        let number = self.next.read_u32().ok()?;
        self.next = self.next.after(4).ok()?;
        Some(number)
    }

    fn text(&mut self) -> Option<Vec<u8>> {
        Address(self.number()?).read_text(MAX_TEXT).ok()?
    }
}

/// Returns the length of the text.
extern "C" fn write(to: Address, model: Address, values: Address) -> i32 {
    let Ok(Some(model)) = model.read_text(MAX_TEXT) else { return 0 };
    let mut text = format::fill(&model, &mut Stack { next: values }).unwrap_or_else(|field| {
        state::get().report.add_not_found(format!("wsprintfA: the field \"{field}\""));
        Vec::new()
    });
    let length = i32::try_from(text.len()).unwrap_or(0);
    text.push(0);
    if to.write(&text).is_ok() { length } else { 0 }
}
