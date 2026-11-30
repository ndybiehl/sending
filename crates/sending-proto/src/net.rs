//! UDP bind. An IPv6 socket is dual-stack, so IPv4 peers are reached with
//! IPv4-mapped addresses. Windows leaves that off unless it is set before bind.

use std::io;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};

/// Bind a UDP socket. Tries each resolved address, like [`UdpSocket::bind`].
pub fn bind_udp<A: ToSocketAddrs>(addr: A) -> io::Result<UdpSocket> {
    let mut last = io::Error::new(io::ErrorKind::InvalidInput, "no address");
    let mut any = false;
    for addr in addr.to_socket_addrs()? {
        any = true;
        match bind_one(addr) {
            Ok(sock) => return Ok(sock),
            Err(e) => last = e,
        }
    }
    if any {
        Err(last)
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidInput, "no address"))
    }
}

fn bind_one(addr: SocketAddr) -> io::Result<UdpSocket> {
    #[cfg(not(windows))]
    {
        UdpSocket::bind(addr)
    }
    #[cfg(windows)]
    {
        if addr.is_ipv4() {
            UdpSocket::bind(addr)
        } else {
            bind_dual_stack(addr)
        }
    }
}

/// `IPV6_V6ONLY` defaults to on. Set it off, then bind, or the socket never
/// sees IPv4 and cannot send to a v4-mapped address.
#[cfg(windows)]
fn bind_dual_stack(addr: SocketAddr) -> io::Result<UdpSocket> {
    use std::net::SocketAddrV6;
    use std::os::windows::io::FromRawSocket;
    use std::os::windows::raw::SOCKET;

    #[link(name = "ws2_32")]
    extern "system" {
        fn WSAStartup(version: u16, data: *mut u8) -> i32;
        fn WSAGetLastError() -> i32;
        fn socket(af: i32, ty: i32, protocol: i32) -> SOCKET;
        fn setsockopt(s: SOCKET, level: i32, opt: i32, val: *const u8, len: i32) -> i32;
        fn bind(s: SOCKET, name: *const u8, namelen: i32) -> i32;
        fn closesocket(s: SOCKET) -> i32;
    }

    const AF_INET6: i32 = 23;
    const SOCK_DGRAM: i32 = 2;
    const IPPROTO_UDP: i32 = 17;
    const IPPROTO_IPV6: i32 = 41;
    const IPV6_V6ONLY: i32 = 27;

    let SocketAddr::V6(addr) = addr else {
        return UdpSocket::bind(addr);
    };

    // Winsock is process-wide and reference counted. A plain UdpSocket::bind
    // would start it too, but socket() below runs first.
    let mut data = [0u8; 512];
    let started = unsafe { WSAStartup(0x0202, data.as_mut_ptr()) };
    if started != 0 {
        return Err(io::Error::from_raw_os_error(started));
    }

    let sock = unsafe { socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP) };
    if sock == !0 {
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
    }
    let fail = |sock| {
        let err = io::Error::from_raw_os_error(unsafe { WSAGetLastError() });
        unsafe { closesocket(sock) };
        err
    };

    let off: i32 = 0;
    let set = unsafe {
        setsockopt(
            sock,
            IPPROTO_IPV6,
            IPV6_V6ONLY,
            &off as *const i32 as *const u8,
            4,
        )
    };
    if set != 0 {
        return Err(fail(sock));
    }
    let name = sockaddr_v6(&addr);
    let bound = unsafe { bind(sock, name.as_ptr(), name.len() as i32) };
    if bound != 0 {
        return Err(fail(sock));
    }
    // Safety: sock is a freshly created Winsock UDP socket, not yet owned.
    Ok(unsafe { UdpSocket::from_raw_socket(sock) })
}

#[cfg(windows)]
fn sockaddr_v6(addr: &std::net::SocketAddrV6) -> [u8; 28] {
    let mut raw = [0u8; 28];
    raw[0..2].copy_from_slice(&23u16.to_ne_bytes());
    raw[2..4].copy_from_slice(&addr.port().to_be_bytes());
    raw[8..24].copy_from_slice(&addr.ip().octets());
    raw[24..28].copy_from_slice(&addr.scope_id().to_ne_bytes());
    raw
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn an_ipv6_socket_can_name_an_ipv4_target() {
        let sock = bind_udp("[::]:0").unwrap();
        assert!(sock.local_addr().unwrap().is_ipv6());
        let mapped = SocketAddr::new(Ipv4Addr::LOCALHOST.to_ipv6_mapped().into(), 9);
        sock.connect(mapped)
            .expect("a dual-stack socket accepts an IPv4-mapped address");
    }
}
