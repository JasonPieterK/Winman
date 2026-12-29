//! Open TCP and UDP connections with their owners.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP_STATE_DELETE_TCB, MIB_TCP6ROW_OWNER_PID,
    MIB_TCPROW_LH, MIB_TCPROW_LH_0, MIB_TCPROW_OWNER_PID, MIB_UDP6ROW_OWNER_PID,
    MIB_UDPROW_OWNER_PID, SetTcpEntry, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};

use crate::connections::{Connection, State};

const INET: u32 = 2;
const INET6: u32 = 23;

/// Ask for a table and return its rows. Every table is a row count followed by
/// that many rows of four byte aligned fields.
fn rows<T: Copy>(fill: impl Fn(Option<*mut core::ffi::c_void>, &mut u32) -> u32) -> Vec<T> {
    let mut size = 0u32;
    fill(None, &mut size);
    // The table can grow between the two calls, so leave room.
    size += 4096;
    let mut buffer = vec![0u32; (size as usize).div_ceil(4)];
    if fill(Some(buffer.as_mut_ptr().cast()), &mut size) != 0 {
        return Vec::new();
    }
    let count = buffer[0] as usize;
    let room = (buffer.len() - 1) * 4 / size_of::<T>();
    // SAFETY: the rows start after the count, are four byte aligned, and no
    // more are taken than fit in the buffer.
    unsafe { std::slice::from_raw_parts(buffer.as_ptr().add(1).cast::<T>(), count.min(room)) }
        .to_vec()
}

fn tcp<T: Copy>(family: u32) -> Vec<T> {
    rows(|table, size| {
        // SAFETY: `table` is null or holds `size` bytes.
        unsafe { GetExtendedTcpTable(table, size, false, family, TCP_TABLE_OWNER_PID_ALL, 0) }
    })
}

fn udp<T: Copy>(family: u32) -> Vec<T> {
    rows(|table, size| {
        // SAFETY: `table` is null or holds `size` bytes.
        unsafe { GetExtendedUdpTable(table, size, false, family, UDP_TABLE_OWNER_PID, 0) }
    })
}

// Addresses and ports are stored in network order.
fn v4(address: u32, port: u32) -> SocketAddr {
    SocketAddr::new(
        IpAddr::V4(Ipv4Addr::from(address.to_ne_bytes())),
        u16::from_be(port as u16),
    )
}

fn v6(address: [u8; 16], port: u32) -> SocketAddr {
    SocketAddr::new(
        IpAddr::V6(Ipv6Addr::from(address)),
        u16::from_be(port as u16),
    )
}

pub fn list() -> Vec<Connection> {
    let mut all = Vec::new();
    all.extend(tcp::<MIB_TCPROW_OWNER_PID>(INET).into_iter().map(|r| {
        let state = State::from_tcp(r.dwState);
        Connection {
            tcp: true,
            local: v4(r.dwLocalAddr, r.dwLocalPort),
            remote: (state != State::Listening).then(|| v4(r.dwRemoteAddr, r.dwRemotePort)),
            state,
            pid: r.dwOwningPid,
        }
    }));
    all.extend(tcp::<MIB_TCP6ROW_OWNER_PID>(INET6).into_iter().map(|r| {
        let state = State::from_tcp(r.dwState);
        Connection {
            tcp: true,
            local: v6(r.ucLocalAddr, r.dwLocalPort),
            remote: (state != State::Listening).then(|| v6(r.ucRemoteAddr, r.dwRemotePort)),
            state,
            pid: r.dwOwningPid,
        }
    }));
    all.extend(
        udp::<MIB_UDPROW_OWNER_PID>(INET)
            .into_iter()
            .map(|r| Connection {
                tcp: false,
                local: v4(r.dwLocalAddr, r.dwLocalPort),
                remote: None,
                state: State::None,
                pid: r.dwOwningPid,
            }),
    );
    all.extend(
        udp::<MIB_UDP6ROW_OWNER_PID>(INET6)
            .into_iter()
            .map(|r| Connection {
                tcp: false,
                local: v6(r.ucLocalAddr, r.dwLocalPort),
                remote: None,
                state: State::None,
                pid: r.dwOwningPid,
            }),
    );
    all
}

/// Cut one IPv4 TCP connection. Needs administrator rights.
pub fn close(connection: &Connection) -> Result<(), String> {
    let (SocketAddr::V4(local), Some(SocketAddr::V4(remote))) =
        (connection.local, connection.remote)
    else {
        return Err("Windows can only close IPv4 TCP connections.".to_owned());
    };
    let row = MIB_TCPROW_LH {
        Anonymous: MIB_TCPROW_LH_0 {
            State: MIB_TCP_STATE_DELETE_TCB,
        },
        dwLocalAddr: u32::from_ne_bytes(local.ip().octets()),
        dwLocalPort: u32::from(local.port().to_be()),
        dwRemoteAddr: u32::from_ne_bytes(remote.ip().octets()),
        dwRemotePort: u32::from(remote.port().to_be()),
    };
    // SAFETY: the row is complete and lives for the call.
    match unsafe { SetTcpEntry(&row) } {
        0 => Ok(()),
        5 | 317 => Err("Needs administrator rights.".to_owned()),
        code => Err(format!("Windows refused, code {code}.")),
    }
}
