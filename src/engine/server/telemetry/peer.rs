use std::{ffi::c_void, net::SocketAddrV4, ptr};

const AF_INET: u32 = 2;
const OWNER_PID_CONNECTIONS: u32 = 4;
const INSUFFICIENT_BUFFER: u32 = 122;
const ESTABLISHED: u32 = 5;
const MAX_TABLE_BYTES: u32 = 4 * 1024 * 1024;

#[link(name = "iphlpapi")]
unsafe extern "system" {
    fn GetExtendedTcpTable(
        table: *mut c_void,
        bytes: *mut u32,
        order: i32,
        family: u32,
        class: u32,
        reserved: u32,
    ) -> u32;
}

pub(super) fn is_owned(server: SocketAddrV4, client: SocketAddrV4, pid: u32) -> bool {
    let mut size = 0;
    // SAFETY: the null-buffer size query has a valid writable size pointer.
    if unsafe {
        GetExtendedTcpTable(
            ptr::null_mut(),
            &mut size,
            0,
            AF_INET,
            OWNER_PID_CONNECTIONS,
            0,
        )
    } != INSUFFICIENT_BUFFER
    {
        return false;
    }
    // MIB_TCPTABLE_OWNER_PID is a DWORD count followed by six-DWORD rows.
    // Retry once if the system table grew between calls. Bound allocation.
    for _ in 0..2 {
        if !(4..=MAX_TABLE_BYTES).contains(&size) {
            return false;
        }
        let mut words = vec![0u32; size.div_ceil(4) as usize];
        // SAFETY: the aligned buffer is writable for at least `size` bytes;
        // all words are initialized, and the buffer and size do not alias.
        match unsafe {
            GetExtendedTcpTable(
                words.as_mut_ptr().cast(),
                &mut size,
                0,
                AF_INET,
                OWNER_PID_CONNECTIONS,
                0,
            )
        } {
            0 => {
                let count = words[0] as usize;
                let (rows, _) = words[1..].as_chunks::<6>();
                if count > rows.len() {
                    return false;
                }
                return rows.iter().take(count).any(|row| {
                    row[0] == ESTABLISHED
                        && row[1].to_ne_bytes() == server.ip().octets()
                        && u16::from_be(row[2] as u16) == server.port()
                        && row[3].to_ne_bytes() == client.ip().octets()
                        && u16::from_be(row[4] as u16) == client.port()
                        && row[5] == pid
                });
            }
            INSUFFICIENT_BUFFER => continue,
            _ => return false,
        }
    }
    false
}
