// Whether something has come by a connection, waiting a while for it. (The time limit that a connection
// has of its own is no use for sound: Windows makes half a second of anything shorter.)
use std::net::TcpStream;

#[cfg(unix)]
use std::os::fd::{AsRawFd as Its, RawFd as Socket};
#[cfg(windows)]
use std::os::windows::io::{AsRawSocket as Its, RawSocket as Socket};

#[repr(C)]
struct One {
    socket: Socket,
    events: i16,
    seen: i16,
}
#[cfg(unix)]
extern "C" {
    fn poll(all: *mut One, n: u32, ms: i32) -> i32;
}
#[cfg(windows)]
#[link(name = "ws2_32")]
extern "system" {
    #[link_name = "WSAPoll"]
    fn poll(all: *mut One, n: u32, ms: i32) -> i32;
}

/// There is something to read, or nobody at the other end, before `ms` have passed.
pub fn ready(s: &TcpStream, ms: i32) -> bool {
    #[cfg(unix)]
    let (socket, events) = (Its::as_raw_fd(s), 1); // POLLIN
    #[cfg(windows)]
    let (socket, events) = (Its::as_raw_socket(s), 0x300);
    let mut one = One { socket, events, seen: 0 };
    // SAFETY: one of them, alive for the call, of a connection that is open.
    unsafe { poll(&mut one, 1, ms) > 0 }
}
