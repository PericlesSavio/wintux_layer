//! The connection: what is sent to the desktop and what comes from it, with the files that go along.

use super::*;

#[repr(C)]
struct IoVec {
    base: *mut u8,
    len: usize,
}

#[repr(C)]
struct MsgHdr {
    name: *mut c_void,
    name_len: u32,
    iov: *mut IoVec,
    iov_len: i32,
    control: *mut u32,
    control_len: u32,
    flags: i32,
}

unsafe extern "C" {
    fn sendmsg(fd: i32, msg: *const MsgHdr, flags: i32) -> isize;
    fn recvmsg(fd: i32, msg: *mut MsgHdr, flags: i32) -> isize;
    fn memfd_create(name: *const c_char, flags: u32) -> i32;
}

const SOL_SOCKET: u32 = 1;
const SCM_RIGHTS: u32 = 1;
/// Length, level and type.
const CMSG_HEADER: usize = 12;
const MSG_NOSIGNAL: i32 = 0x4000;
const MSG_CMSG_CLOEXEC: i32 = 0x4000_0000;

/// Argument of a request.
pub(super) enum Arg<'a> {
    N(u32),
    S(&'a str),
}
pub(super) use Arg::{N, S};

pub(super) fn int(v: i32) -> Arg<'static> {
    N(v as u32)
}

/// A file in memory, which the compositor also sees.
pub(super) fn shared_file(bytes: usize) -> std::io::Result<File> {
    let fd = unsafe { memfd_create(c"window".as_ptr(), 1) }; // MFD_CLOEXEC
    if fd < 0 {
        return Err(Error::last_os_error());
    }
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_len(bytes as u64)?;
    Ok(file)
}

pub(super) fn bytes_of(px: &[u32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(px.as_ptr().cast(), px.len() * 4) }
}

pub(super) struct Conn {
    pub(super) s: UnixStream,
    pub(super) last_id: u32,
    pub(super) input: Vec<u8>,
    /// Files that came with the events, in order.
    pub(super) files: std::collections::VecDeque<File>,
}

impl Conn {
    pub(super) fn connect() -> Result<Conn, String> {
        let name =
            std::env::var_os("WAYLAND_DISPLAY").filter(|n| !n.is_empty()).ok_or("this is not a Wayland session")?;
        let path = std::path::Path::new(&std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join(name);
        let s = UnixStream::connect(&path).map_err(|e| format!("could not connect to {}: {e}", path.display()))?;
        s.set_read_timeout(Some(Duration::from_millis(8))).map_err(|e| e.to_string())?;
        Ok(Conn { s, last_id: 1, input: Vec::new(), files: Default::default() })
    }

    pub(super) fn id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    pub(super) fn req(&mut self, object: u32, opcode: u32, args: &[Arg]) -> std::io::Result<()> {
        self.send(object, opcode, args, None)
    }

    pub(super) fn send(&mut self, object: u32, opcode: u32, args: &[Arg], file: Option<&File>) -> std::io::Result<()> {
        let mut m = Vec::with_capacity(8 + args.len() * 4);
        m.extend_from_slice(&object.to_le_bytes());
        m.extend_from_slice(&[0; 4]);
        for a in args {
            match a {
                N(v) => m.extend_from_slice(&v.to_le_bytes()),
                S(text) => {
                    m.extend_from_slice(&(text.len() as u32 + 1).to_le_bytes());
                    m.extend_from_slice(text.as_bytes());
                    m.push(0);
                    m.resize(m.len().next_multiple_of(4), 0);
                }
            }
        }
        let head = (m.len() as u32) << 16 | opcode;
        m[4..8].copy_from_slice(&head.to_le_bytes());
        let mut control = [CMSG_HEADER as u32 + 4, SOL_SOCKET, SCM_RIGHTS, file.map_or(0, |f| f.as_raw_fd()) as u32];
        let mut sent = 0;
        while sent < m.len() {
            let mut iov = IoVec { base: m[sent..].as_mut_ptr(), len: m.len() - sent };
            let with_file = file.is_some() && sent == 0;
            let msg = MsgHdr {
                name: std::ptr::null_mut(),
                name_len: 0,
                iov: &mut iov,
                iov_len: 1,
                control: if with_file { control.as_mut_ptr() } else { std::ptr::null_mut() },
                control_len: if with_file { 16 } else { 0 },
                flags: 0,
            };
            match unsafe { sendmsg(self.s.as_raw_fd(), &msg, MSG_NOSIGNAL) } {
                n if n >= 0 => sent += n as usize,
                _ => {
                    let e = Error::last_os_error();
                    if e.kind() != ErrorKind::Interrupted {
                        return Err(e);
                    }
                }
            }
        }
        Ok(())
    }

    /// Waits a moment for events. `false` when the compositor is gone.
    pub(super) fn read(&mut self) -> std::io::Result<bool> {
        let mut data = [0u8; 16384];
        let mut control = [0u32; 32];
        let mut iov = IoVec { base: data.as_mut_ptr(), len: data.len() };
        let mut msg = MsgHdr {
            name: std::ptr::null_mut(),
            name_len: 0,
            iov: &mut iov,
            iov_len: 1,
            control: control.as_mut_ptr(),
            control_len: size_of_val(&control) as u32,
            flags: 0,
        };
        let n = unsafe { recvmsg(self.s.as_raw_fd(), &mut msg, MSG_CMSG_CLOEXEC) };
        if n < 0 {
            let e = Error::last_os_error();
            return match e.kind() {
                ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted => Ok(true),
                _ => Err(e),
            };
        }
        let words = msg.control_len as usize / 4;
        let mut at = 0;
        while at + 3 <= words {
            let len = control[at] as usize;
            if len < CMSG_HEADER {
                break;
            }
            let end = (at + len.div_ceil(4)).min(words);
            if control[at + 1..at + 3] == [SOL_SOCKET, SCM_RIGHTS] {
                for fd in &control[at + 3..end] {
                    self.files.push_back(unsafe { File::from_raw_fd(*fd as i32) });
                }
            }
            at = end;
        }
        self.input.extend_from_slice(&data[..n as usize]);
        Ok(n > 0)
    }

    /// The next whole event: object, opcode and arguments.
    pub(super) fn event(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        let head = self.input.get(..8)?;
        let (object, word) = (u32le(head, 0), u32le(head, 4));
        let len = ((word >> 16) as usize).max(8);
        let body = self.input.get(8..len)?.to_vec();
        self.input.drain(..len);
        Some((object, word & 0xFFFF, body))
    }
}

/// 0 past the end: a compositor never sends less than the protocol says.
pub(super) fn u32le(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map_or(0, |v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
}

pub(super) fn i32le(b: &[u8], o: usize) -> i32 {
    u32le(b, o) as i32
}

/// Text at `o`, and where the next argument is.
pub(super) fn text(b: &[u8], o: usize) -> (String, usize) {
    let len = u32le(b, o) as usize;
    let bytes = b.get(o + 4..(o + 4 + len).saturating_sub(1)).unwrap_or(&[]);
    (String::from_utf8_lossy(bytes).into_owned(), o + 4 + len.next_multiple_of(4))
}
