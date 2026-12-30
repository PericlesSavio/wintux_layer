//! Installable drivers: libraries with one function, `DriverProc`, that takes messages. Video for Windows has its decoders
//! in them. The system's own list of drivers (screen, sound) is not here.

use crate::api::{Call, Impl};
use crate::kernel::{profile_value, read_ini, text_at};
use crate::program::modules;
use crate::program::ne::Import;
use crate::user;
use std::sync::Mutex;

const LOAD: u16 = 1;
const ENABLE: u16 = 2;
const OPEN: u16 = 3;
const CLOSE: u16 = 4;
const DISABLE: u16 = 5;
const FREE: u16 = 6;
const INSTALL: u16 = 9;
const REMOVE: u16 = 10;

#[derive(Clone, Copy)]
struct Driver {
    module: u16,
    procedure: u32,
    /// What the driver answered when it was opened, given back to it with each message.
    number: u32,
}

/// The open ones. The handle is the position plus 1.
static OPEN_ONES: Mutex<Vec<Option<Driver>>> = Mutex::new(Vec::new());

fn driver(handle: u16) -> Option<Driver> {
    *OPEN_ONES.lock().unwrap().get((handle as usize).wrapping_sub(1))?
}

fn send(d: Driver, handle: u16, message: u16, first: u32, second: u32) -> u32 {
    let halves = |v: u32| [(v >> 16) as u16, v as u16];
    let ([a, b], [e, f], [g, h]) = (halves(d.number), halves(first), halves(second));
    user::trans_call(d.procedure, &[a, b, handle, message, e, f, g, h])
}

/// Whether another one that is open is of the same library.
fn shared(module: u16) -> bool {
    OPEN_ONES.lock().unwrap().iter().flatten().any(|d| d.module == module)
}

/// Opens the driver of a file. What follows the name of the file is for the driver, and is not given to it.
fn open(line: &str, second: u32) -> Option<u16> {
    let module = modules::load_library(line.split_whitespace().next()?);
    let procedure = if module < 32 { 0 } else { modules::proc_address(module, Import::Name("DRIVERPROC")) };
    if procedure == 0 {
        return None;
    }
    let (first, mut new) = (!shared(module), Driver { module, procedure, number: 0 });
    let handle = {
        let mut all = OPEN_ONES.lock().unwrap();
        let at = all.iter().position(Option::is_none).unwrap_or(all.len());
        if at == all.len() {
            all.push(None);
        }
        all[at] = Some(new);
        at as u16 + 1
    };
    if !first || send(new, handle, LOAD, 0, 0) != 0 {
        if first {
            send(new, handle, ENABLE, 0, 0);
        }
        new.number = send(new, handle, OPEN, 0, second);
        if new.number == 0 && first {
            send(new, handle, DISABLE, 0, 0);
            send(new, handle, FREE, 0, 0);
        }
    }
    let opened = new.number != 0;
    OPEN_ONES.lock().unwrap()[handle as usize - 1] = opened.then_some(new);
    opened.then_some(handle)
}

/// OpenDriver(name, section, value): the name of a file, or of a line of SYSTEM.INI that has it.
fn open_driver(c: &mut Call) -> u32 {
    let (name, second) = (text_at(c.ptr(0)), c.l(2));
    let section = if c.ptr(1) == 0 { "Drivers".into() } else { text_at(c.ptr(1)) };
    let listed = profile_value(&read_ini("SYSTEM.INI"), &section, &name);
    let file = listed.unwrap_or_else(|| name.clone());
    open(&file, second).map_or_else(
        || {
            crate::cpu::journal::warn(&format!("the driver {name} did not open"));
            0
        },
        u32::from,
    )
}

/// CloseDriver(handle, value, value)
fn close_driver(c: &mut Call) -> u32 {
    let handle = c.w(0);
    let Some(d) = driver(handle) else { return 0 };
    let answer = send(d, handle, CLOSE, c.l(1), c.l(2));
    if answer != 0 {
        OPEN_ONES.lock().unwrap()[handle as usize - 1] = None;
        if !shared(d.module) {
            send(d, handle, DISABLE, 0, 0);
            send(d, handle, FREE, 0, 0);
        }
    }
    answer
}

/// SendDriverMessage(handle, message, value, value)
fn send_driver_message(c: &mut Call) -> u32 {
    driver(c.w(0)).map_or(0, |d| send(d, c.w(0), c.w(1), c.l(2), c.l(3)))
}

fn get_driver_module_handle(c: &mut Call) -> u32 {
    driver(c.w(0)).map_or(0, |d| d.module as u32)
}

/// DefDriverProc(number, handle, message, value, value): yes to what every driver goes through.
fn def_driver_proc(c: &mut Call) -> u32 {
    matches!(c.w(2), LOAD | ENABLE | DISABLE | FREE | INSTALL | REMOVE) as u32
}

pub const IMPLS: &[Impl] = &[
    Impl { module: "USER", name: "OPENDRIVER", sig: "ppl", f: open_driver },
    Impl { module: "USER", name: "CLOSEDRIVER", sig: "wll", f: close_driver },
    Impl { module: "USER", name: "SENDDRIVERMESSAGE", sig: "wwll", f: send_driver_message },
    Impl { module: "USER", name: "GETDRIVERMODULEHANDLE", sig: "w", f: get_driver_module_handle },
    Impl { module: "USER", name: "DEFDRIVERPROC", sig: "lwwll", f: def_driver_proc },
    // the same ones, for programs that use sound
    Impl { module: "MMSYSTEM", name: "DRVOPEN", sig: "ppl", f: open_driver },
    Impl { module: "MMSYSTEM", name: "DRVCLOSE", sig: "wll", f: close_driver },
    Impl { module: "MMSYSTEM", name: "DRVSENDMESSAGE", sig: "wwll", f: send_driver_message },
    Impl { module: "MMSYSTEM", name: "DRVGETMODULEHANDLE", sig: "w", f: get_driver_module_handle },
    Impl { module: "MMSYSTEM", name: "DRVDEFDRIVERPROC", sig: "lwwll", f: def_driver_proc },
];
