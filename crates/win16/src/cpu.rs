//! 16-bit code on the processor: its segments, the passage to and from 32 bits, the interrupts of DOS and what is told
//! of a crash.

pub mod coprocessor;
pub mod dosint;
pub mod journal;
pub mod ldt;
pub mod trans;
