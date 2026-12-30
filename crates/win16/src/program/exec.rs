//! Other programs started by the program (WinExec, LoadModule, ShellExecute): each one runs in a process of its own, as
//! all that this layer keeps is of a single program. They do not see the windows of each other.

use crate::api::{Call, Impl};
use crate::host::files;
use crate::kernel::kernel_ext::path_arg;
use crate::kernel::with_process;
use crate::user::{rdu16, wr16};
use std::ffi::OsString;
use std::process::{Child, Command};
use std::sync::Mutex;

/// Errors of WinExec, below 32.
const NOT_FOUND: u32 = 2;
const NOT_A_PROGRAM: u32 = 11;
/// Instance of a program that already ended.
const ENDED: u16 = 0xDFFF;

/// The command line that runs a program of this layer, to which its path and its arguments are added.
static LAUNCHER: Mutex<Vec<OsString>> = Mutex::new(Vec::new());
static CHILDREN: Mutex<Vec<Running>> = Mutex::new(Vec::new());

/// A program that this one started.
struct Running {
    instance: u16,
    module: String,
    process: Child,
}

pub fn set_launcher(command: &[OsString]) {
    *LAUNCHER.lock().unwrap() = command.to_vec();
}

/// The program and the arguments of a command line. The program may have quotes.
fn split(line: &str) -> (&str, &str) {
    let line = line.trim();
    let (program, rest) = match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
        None => line.split_once([' ', '\t']).unwrap_or((line, "")),
    };
    (program, rest.trim())
}

/// Starts a program: its instance, or an error.
fn start(program: &str, arguments: &str) -> u32 {
    let launcher = LAUNCHER.lock().unwrap();
    let Some((command, options)) = launcher.split_first() else {
        return NOT_FOUND;
    };
    let has_extension = program.rsplit(['\\', '/', ':']).next().is_some_and(|name| name.contains('.'));
    let name = if has_extension { program.to_string() } else { format!("{program}.EXE") };
    let Some(path) = files::find(&name).map(|p| files::host_path(&p)).filter(|p| p.is_file()) else {
        let is =
            |known: &str| name.rsplit(['\\', '/', ':']).next().is_some_and(|file| file.eq_ignore_ascii_case(known));
        if is("NOTEPAD.EXE") {
            // the text that an installer offers to show opens in the editor of the desktop
            let file = files::find(arguments).map(|file| files::host_path(&file));
            if let Some(Err(e)) = file.map(|file| Command::new("xdg-open").arg(file).spawn()) {
                crate::cpu::journal::warn(&format!("{arguments} did not open: {e}"));
            }
            return ENDED as u32;
        }
        if is("REGEDIT.EXE") {
            // what installers ask of the registry editor is to take in a file, in silence
            let file = arguments.split_whitespace().find(|word| !word.starts_with('/'));
            match file.map(|file| std::fs::read(files::host_path(file))) {
                Some(Ok(data)) => crate::kernel::registry::import(&data),
                _ => crate::cpu::journal::warn(&format!("no file for the registry: {arguments}")),
            }
            return ENDED as u32;
        }
        crate::cpu::journal::warn(&format!("the program {name} does not exist"));
        return NOT_FOUND;
    };
    let Some(data) = std::fs::read(&path).ok().filter(|data| crate::is_program(data)) else {
        crate::cpu::journal::warn(&format!("{name} is not a 16-bit Windows program"));
        return NOT_A_PROGRAM;
    };
    match Command::new(command).args(options).arg(path).args(arguments.split_whitespace()).spawn() {
        Ok(process) => {
            let mut children = CHILDREN.lock().unwrap();
            // like the selectors of the program, but above those that it reaches
            let instance = 0xE007 + 8 * (children.len() as u16 % 0x300);
            children.push(Running { instance, module: module_name(&data), process });
            instance as u32
        }
        Err(e) => {
            crate::cpu::journal::warn(&format!("{name} did not start: {e}"));
            NOT_FOUND
        }
    }
}

/// Waits for the programs that this one started, so that who runs it without windows sees all of it.
pub fn wait() {
    let children = std::mem::take(&mut *CHILDREN.lock().unwrap());
    children.into_iter().for_each(|mut child| drop(child.process.wait()));
}

fn win_exec(c: &mut Call) -> u32 {
    let line = path_arg(c, 0);
    let (program, arguments) = split(&line);
    start(program, arguments)
}

/// LoadModule(program, parameters): the arguments come after their length, in one byte.
fn load_module(c: &mut Call) -> u32 {
    let block = c.ptr(1);
    // SAFETY: the program gives a block with, at 2, a far pointer to the arguments.
    let far = |p: u32| unsafe { crate::cpu::ldt::linear(rdu16(p + 4), rdu16(p + 2)) };
    let line = if block == 0 { 0 } else { far(block).unwrap_or(0) };
    let text = if line == 0 {
        String::new()
    } else {
        // SAFETY: the program gives a byte with the length and that many letters.
        let bytes = unsafe {
            let length = *(line as usize as *const u8) as usize;
            std::slice::from_raw_parts((line + 1) as usize as *const u8, length)
        };
        crate::gui::text::from_ansi(bytes)
    };
    start(&path_arg(c, 0), text.trim_matches(['\0', '\r', ' ']))
}

/// ShellExecute(window, operation, file, parameters, folder, show)
fn shell_execute(c: &mut Call) -> u32 {
    start(&path_arg(c, 2), &path_arg(c, 3))
}

/// FindExecutable: only programs, which are their own.
fn find_executable(_c: &mut Call) -> u32 {
    NOT_FOUND
}

/// GetModuleUsage: a program that this one started counts while it runs.
fn get_module_usage(c: &mut Call) -> u32 {
    if c.w(0) == ENDED {
        return 0;
    }
    let mut children = CHILDREN.lock().unwrap();
    let child = children.iter_mut().find(|child| child.instance == c.w(0));
    child.is_none_or(|child| matches!(child.process.try_wait(), Ok(None))) as u32
}

/// The handle of a program that this one started and still runs, by the name that it gives to itself: installers ask for
/// it to know when to delete the files of the program.
pub(crate) fn running_module(name: &str) -> Option<u16> {
    let name = name.rsplit(['\\', '/', ':']).next()?.split('.').next()?;
    tasks().into_iter().skip(1).find(|t| t.module.eq_ignore_ascii_case(name)).map(|t| t.instance)
}

pub(crate) fn is_task(c: &mut Call) -> u32 {
    tasks().iter().any(|t| t.number == c.w(0)) as u32
}

struct Task {
    number: u16,
    instance: u16,
    module: String,
}

/// The tasks: the program and the ones it started that still run.
fn tasks() -> Vec<Task> {
    let (number, instance, path) = with_process(|p| (p.psp_sel, p.dgroup_sel, p.exe_name.clone()));
    let module = std::fs::read(files::host_path(&files::beside_program(&path)))
        .map(|data| module_name(&data))
        .unwrap_or_default();
    let mut children = CHILDREN.lock().unwrap();
    let running = children.iter_mut().filter_map(|child| {
        let runs = matches!(child.process.try_wait(), Ok(None));
        runs.then(|| Task { number: child.instance, instance: child.instance, module: child.module.clone() })
    });
    std::iter::once(Task { number, instance, module }).chain(running).collect()
}

/// The name that a program gives to itself, the first one of its table of names.
fn module_name(data: &[u8]) -> String {
    let word = |at: usize| data.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let name = || {
        let header = word(0x3C)?;
        let table = header + word(header + 0x26)?;
        data.get(table + 1..table + 1 + *data.get(table)? as usize)
    };
    name().map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default()
}

fn get_num_tasks(_c: &mut Call) -> u32 {
    tasks().len() as u32
}

/// Fills a TASKENTRY, whose size the program gives: at 4 the task, at 8 its instance, at 10 its module, at 26 the name of
/// the module and at 38 the next task. The stack is left empty.
fn tell_task(entry: u32, all: &[Task], position: Option<usize>) -> u32 {
    const NAME: usize = 8;
    let Some((i, task)) = position.and_then(|i| Some((i, all.get(i)?))) else { return 0 };
    if entry == 0 {
        return 0;
    }
    let next = all.get(i + 1).map_or(0, |t| t.number);
    // SAFETY: the program gives a TASKENTRY, of 40 bytes.
    unsafe {
        (6..38).step_by(2).for_each(|at| wr16(entry + at, 0));
        let numbers = [(4, task.number), (8, task.instance), (10, task.instance), (38, next)];
        numbers.iter().for_each(|&(at, v)| wr16(entry + at, v));
        let name = task.module.as_bytes();
        std::ptr::copy_nonoverlapping(name.as_ptr(), (entry + 26) as usize as *mut u8, name.len().min(NAME));
    }
    1
}

fn task_first(c: &mut Call) -> u32 {
    tell_task(c.ptr(0), &tasks(), Some(0))
}

/// TaskNext: the one that the last answer said to be the next.
fn task_next(c: &mut Call) -> u32 {
    let entry = c.ptr(0);
    // SAFETY: as in `tell_task`.
    let next = if entry == 0 { 0 } else { unsafe { rdu16(entry + 38) } };
    let all = tasks();
    tell_task(entry, &all, all.iter().position(|t| next != 0 && t.number == next))
}

fn task_find_handle(c: &mut Call) -> u32 {
    let (all, task) = (tasks(), c.w(1));
    tell_task(c.ptr(0), &all, all.iter().position(|t| t.number == task))
}

pub const IMPLS: &[Impl] = &[
    Impl { module: "KERNEL", name: "WINEXEC", sig: "pw", f: win_exec },
    Impl { module: "KERNEL", name: "LOADMODULE", sig: "pp", f: load_module },
    Impl { module: "KERNEL", name: "GETMODULEUSAGE", sig: "w", f: get_module_usage },
    Impl { module: "KERNEL", name: "GETNUMTASKS", sig: "", f: get_num_tasks },
    Impl { module: "TOOLHELP", name: "ORD63", sig: "p", f: task_first },
    Impl { module: "TOOLHELP", name: "ORD64", sig: "p", f: task_next },
    Impl { module: "TOOLHELP", name: "ORD65", sig: "pw", f: task_find_handle },
    Impl { module: "SHELL", name: "ORD20", sig: "wppppw", f: shell_execute },
    Impl { module: "SHELL", name: "ORD21", sig: "ppp", f: find_executable },
];

#[cfg(test)]
mod tests {
    use super::{Task, module_name, split, tell_task};
    use crate::user::rdu16;

    #[test]
    fn the_tasks_are_told_one_by_one() {
        let entry = [0xFFFFu16; 20];
        let p = entry.as_ptr() as usize as u32;
        let all = [(0x4F, "SETUP1"), (0xE007, "UNWIP")].map(|(number, module)| Task {
            number,
            instance: number,
            module: module.into(),
        });
        let field = |at: u32| unsafe { rdu16(p + at) };
        assert_eq!(tell_task(p, &all, Some(0)), 1);
        assert_eq!([4, 6, 8, 38].map(field), [0x4F, 0, 0x4F, 0xE007]);
        assert_eq!(tell_task(p, &all, Some(1)), 1);
        assert_eq!([4, 26, 30, 38].map(field), [0xE007, 0x4E55, 0x50, 0]);
        assert_eq!(tell_task(p, &all, None), 0);
    }

    #[test]
    fn the_name_of_a_module_comes_from_its_table() {
        let mut data = vec![0u8; 0x80];
        (data[0x3C], data[0x66]) = (0x40, 0x30);
        data[0x70..0x76].copy_from_slice(b"\x05UNWIP");
        assert_eq!(module_name(&data), "UNWIP");
        assert_eq!(module_name(b"MZ"), "");
    }

    #[test]
    fn a_command_line_is_a_program_and_its_arguments() {
        assert_eq!(split(" GAME.EXE  /a b "), ("GAME.EXE", "/a b"));
        assert_eq!(split("\"C:\\MY GAMES\\X.EXE\" /a"), ("C:\\MY GAMES\\X.EXE", "/a"));
        assert_eq!(split("GAME"), ("GAME", ""));
        assert_eq!(split(""), ("", ""));
    }
}
