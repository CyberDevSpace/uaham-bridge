//! Whether another program already listens on a port.
//!
//! Linux and macOS refuse to bind a port that another socket holds on every
//! address. Windows does not: a socket on 127.0.0.1 may share a port with one
//! on 0.0.0.0 and takes that program's loopback packets from then on, even with
//! `SO_EXCLUSIVEADDRUSE` set, which protects only the socket that sets it. On
//! the lab PC (2026-12-04) N1MM+ listened on 0.0.0.0:12060 and the bridge was
//! let onto 127.0.0.1:12060 beside it. So on Windows the bridge reads the
//! system's own table of listeners and stays off a port it finds there.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Udp,
    Tcp,
}

/// Whether a program other than this one listens on `port`.
#[cfg(not(windows))]
pub fn held_by_another(_kind: Kind, _port: u16) -> bool {
    false
}

#[cfg(windows)]
pub fn held_by_another(kind: Kind, port: u16) -> bool {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6TABLE_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
        MIB_UDP6TABLE_OWNER_PID, MIB_UDPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
        UDP_TABLE_OWNER_PID,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

    if port == 0 {
        return false;
    }
    let me = std::process::id();
    // The table stores a port in network byte order in the low 16 bits.
    let other = |row_port: u32, pid: u32| u16::from_be(row_port as u16) == port && pid != me;

    for family in [AF_INET as u32, AF_INET6 as u32] {
        let table = read(|buffer, size| unsafe {
            match kind {
                Kind::Udp => GetExtendedUdpTable(buffer, size, 0, family, UDP_TABLE_OWNER_PID, 0),
                Kind::Tcp => {
                    GetExtendedTcpTable(buffer, size, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0)
                }
            }
        });
        if table.is_empty() {
            continue;
        }
        let pointer = table.as_ptr();
        // SAFETY: the system filled the buffer with a table of this class and
        // family, whose rows are counted by its first field.
        let held = unsafe {
            match (kind, family == AF_INET as u32) {
                (Kind::Udp, true) => {
                    let t = &*pointer.cast::<MIB_UDPTABLE_OWNER_PID>();
                    rows(t.table.as_ptr(), t.dwNumEntries)
                        .iter()
                        .any(|r| other(r.dwLocalPort, r.dwOwningPid))
                }
                (Kind::Udp, false) => {
                    let t = &*pointer.cast::<MIB_UDP6TABLE_OWNER_PID>();
                    rows(t.table.as_ptr(), t.dwNumEntries)
                        .iter()
                        .any(|r| other(r.dwLocalPort, r.dwOwningPid))
                }
                (Kind::Tcp, true) => {
                    let t = &*pointer.cast::<MIB_TCPTABLE_OWNER_PID>();
                    rows(t.table.as_ptr(), t.dwNumEntries)
                        .iter()
                        .any(|r| other(r.dwLocalPort, r.dwOwningPid))
                }
                (Kind::Tcp, false) => {
                    let t = &*pointer.cast::<MIB_TCP6TABLE_OWNER_PID>();
                    rows(t.table.as_ptr(), t.dwNumEntries)
                        .iter()
                        .any(|r| other(r.dwLocalPort, r.dwOwningPid))
                }
            }
        };
        if held {
            return true;
        }
    }
    false
}

/// The table, in a buffer aligned for its rows; empty if it cannot be read,
/// and then the bind itself has the last word, as on the other systems.
#[cfg(windows)]
fn read(fetch: impl Fn(*mut core::ffi::c_void, *mut u32) -> u32) -> Vec<u64> {
    use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
    let mut size = 0u32;
    let mut buffer: Vec<u64> = Vec::new();
    // The table can grow between asking its size and reading it.
    for _ in 0..4 {
        let pointer = if buffer.is_empty() {
            std::ptr::null_mut()
        } else {
            buffer.as_mut_ptr().cast()
        };
        match fetch(pointer, &mut size) {
            0 if !buffer.is_empty() => return buffer,
            0 => return Vec::new(),
            ERROR_INSUFFICIENT_BUFFER => buffer = vec![0; (size as usize).div_ceil(8) + 1],
            _ => return Vec::new(),
        }
    }
    Vec::new()
}

#[cfg(windows)]
unsafe fn rows<'a, T>(first: *const T, count: u32) -> &'a [T] {
    unsafe { std::slice::from_raw_parts(first, count as usize) }
}
