//! Exceptions of the processor, as Linux reports them and as Windows describes them to a program.
//! Codes and structures from Microsoft's `winnt.h`; trap numbers from Intel's manual, volume 3, chapter 6.

/// Codes of the exceptions that can come from the processor.
pub mod code {
    pub const BREAKPOINT: u32 = 0x8000_0003;
    pub const SINGLE_STEP: u32 = 0x8000_0004;
    pub const ACCESS_VIOLATION: u32 = 0xC000_0005;
    pub const ILLEGAL_INSTRUCTION: u32 = 0xC000_001D;
    pub const FLOAT_DENORMAL_OPERAND: u32 = 0xC000_008D;
    pub const FLOAT_DIVIDE_BY_ZERO: u32 = 0xC000_008E;
    pub const FLOAT_INEXACT_RESULT: u32 = 0xC000_008F;
    pub const FLOAT_INVALID_OPERATION: u32 = 0xC000_0090;
    pub const FLOAT_OVERFLOW: u32 = 0xC000_0091;
    pub const FLOAT_STACK_CHECK: u32 = 0xC000_0092;
    pub const FLOAT_UNDERFLOW: u32 = 0xC000_0093;
    pub const INTEGER_DIVIDE_BY_ZERO: u32 = 0xC000_0094;
    pub const INTEGER_OVERFLOW: u32 = 0xC000_0095;
}

/// What the processor tells about a fault.
#[derive(Clone, Copy, Debug, Default)]
pub struct Trap {
    pub number: u32,
    pub error: u32,
    /// The memory that could not be used, in a page fault.
    pub address: u32,
    pub float_control: u32,
    pub float_status: u32,
}

/// An exception, with the two numbers that explain an access violation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exception {
    pub code: u32,
    /// Whether the access was a write, and its address.
    pub access: Option<(bool, u32)>,
}

impl Trap {
    pub fn describe(&self) -> Exception {
        let code = match self.number {
            0 => code::INTEGER_DIVIDE_BY_ZERO,
            1 => code::SINGLE_STEP,
            3 => code::BREAKPOINT,
            4 => code::INTEGER_OVERFLOW,
            6 => code::ILLEGAL_INSTRUCTION,
            16 => self.describe_float(),
            14 => {
                let is_write = self.error & 2 != 0;
                return Exception { code: code::ACCESS_VIOLATION, access: Some((is_write, self.address)) };
            }
            // For the other protection faults Windows does not know the address and says this.
            _ => return Exception { code: code::ACCESS_VIOLATION, access: Some((false, u32::MAX)) },
        };
        Exception { code, access: None }
    }

    fn describe_float(&self) -> u32 {
        const STACK_FAULT: u32 = 0x40;
        // The control word has a 1 for each exception that the program does not want.
        let raised = self.float_status & !self.float_control;
        match raised & 0x3F {
            bits if bits & 0x01 != 0 && self.float_status & STACK_FAULT != 0 => code::FLOAT_STACK_CHECK,
            bits if bits & 0x01 != 0 => code::FLOAT_INVALID_OPERATION,
            bits if bits & 0x04 != 0 => code::FLOAT_DIVIDE_BY_ZERO,
            bits if bits & 0x02 != 0 => code::FLOAT_DENORMAL_OPERAND,
            bits if bits & 0x08 != 0 => code::FLOAT_OVERFLOW,
            bits if bits & 0x10 != 0 => code::FLOAT_UNDERFLOW,
            _ => code::FLOAT_INEXACT_RESULT,
        }
    }
}

/// The name of an exception, for messages to the user.
pub fn name(code: u32) -> &'static str {
    match code {
        code::BREAKPOINT => "breakpoint",
        code::SINGLE_STEP => "single step",
        code::ACCESS_VIOLATION => "access to invalid memory",
        code::ILLEGAL_INSTRUCTION => "illegal instruction",
        code::FLOAT_DENORMAL_OPERAND..=code::FLOAT_UNDERFLOW => "floating point error",
        code::INTEGER_DIVIDE_BY_ZERO => "division by zero",
        code::INTEGER_OVERFLOW => "integer overflow",
        0xE06D_7363 => "C++ exception",
        _ => "exception of the program",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_faults_tell_the_address_and_the_kind_of_access() {
        let trap = Trap { number: 14, error: 6, address: 0x1234, ..Trap::default() };
        assert_eq!(trap.describe(), Exception { code: 0xC000_0005, access: Some((true, 0x1234)) });
        assert_eq!(Trap { error: 4, ..trap }.describe().access, Some((false, 0x1234)));
        assert_eq!(Trap { number: 13, ..trap }.describe().access, Some((false, u32::MAX)));
    }

    #[test]
    fn only_float_exceptions_that_the_program_wants_are_reported() {
        let float = |float_control, float_status| Trap { number: 16, float_control, float_status, ..Trap::default() };
        // Inexact and divide by zero happened; only the second is wanted.
        assert_eq!(float(0x27B, 0x24).describe().code, code::FLOAT_DIVIDE_BY_ZERO);
        assert_eq!(float(0x27E, 0x41).describe().code, code::FLOAT_STACK_CHECK);
        assert_eq!(float(0x27E, 0x01).describe().code, code::FLOAT_INVALID_OPERATION);
    }
}
