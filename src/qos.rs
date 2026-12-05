//! Marks the client's sockets as real-time traffic so routers, Wi-Fi access points and the
//! operating system's own send queue can put voice ahead of bulk downloads and uploads, as the
//! original Mumble client does.
//!
//! The marking only helps where it is honoured: on the user's own machine, Wi-Fi and router. It
//! cannot reserve bandwidth on a congested ISP link. Every step fails soft: a refused marking is
//! logged once and the connection keeps working unmarked.

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::net::{TcpStream, UdpSocket};

/// DSCP EF ("expedited forwarding", 46) in the TOS byte: the class for interactive voice.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) const VOICE_TOS: u32 = 0xB8;
/// DSCP CS5 (40) in the TOS byte for the TLS control channel, which also carries voice when
/// UDP is blocked. Same value as Mumble; below voice, above ordinary traffic.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) const CONTROL_TOS: u32 = 0xA0;

/// Keeps the marking of the voice socket alive. On Windows it owns the qWAVE flow, which ends
/// when this is dropped; elsewhere the marking is a plain socket option and this holds nothing.
pub(crate) struct VoiceMarking {
    #[cfg(windows)]
    _flow: Option<windows::Flow>,
}

/// Marks the connected UDP voice socket as voice traffic.
pub(crate) fn mark_voice(socket: &UdpSocket, server: SocketAddr) -> VoiceMarking {
    #[cfg(windows)]
    {
        let _ = server;
        let flow = windows::Flow::voice(socket)
            .map_err(|err| warn_once("voice", &err))
            .ok();
        VoiceMarking { _flow: flow }
    }
    #[cfg(not(windows))]
    {
        // Apple's service type also selects the Wi-Fi voice queue (WMM AC_VO); set it before
        // the TOS byte so the explicit DSCP value below is the one used.
        #[cfg(target_os = "macos")]
        if let Err(err) = apple::set_voice_service(socket) {
            warn_once("voice", &err);
        }
        if let Err(err) = set_tos(socket2::SockRef::from(socket), server, VOICE_TOS) {
            warn_once("voice", &err);
        }
        VoiceMarking {}
    }
}

/// Marks the TCP control connection. Windows ignores `IP_TOS` from applications and a qWAVE
/// flow would have to outlive the TLS stream, so the control channel stays unmarked there.
pub(crate) fn mark_control(stream: &TcpStream, server: SocketAddr) {
    #[cfg(windows)]
    let _ = (stream, server);
    #[cfg(not(windows))]
    if let Err(err) = set_tos(socket2::SockRef::from(stream), server, CONTROL_TOS) {
        warn_once("control", &err);
    }
}

#[cfg(not(windows))]
fn set_tos(socket: socket2::SockRef<'_>, server: SocketAddr, tos: u32) -> io::Result<()> {
    if server.is_ipv4() {
        socket.set_tos_v4(tos)
    } else {
        set_tclass_v6(&socket, tos)
    }
}

/// socket2 only offers `set_tclass_v6` on some Unix systems (not iOS, for one), so set
/// `IPV6_TCLASS` directly; every Unix the crate builds for defines it.
#[cfg(not(windows))]
fn set_tclass_v6(socket: &socket2::SockRef<'_>, tclass: u32) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    let value = libc::c_int::try_from(tclass)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "traffic class out of range"))?;
    // SAFETY: the descriptor is a live socket borrowed for the call, and the option value is a
    // c_int whose size is passed alongside it.
    let rc = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::IPPROTO_IPV6,
            libc::IPV6_TCLASS,
            (&raw const value).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// A refused marking is the same on every connection (policy, missing service, sandbox), so one
/// line per process is enough.
fn warn_once(socket: &str, err: &io::Error) {
    static WARNED: AtomicBool = AtomicBool::new(false);
    if !WARNED.swap(true, Ordering::Relaxed) {
        tracing::warn!("could not mark {socket} traffic as real-time, sending it unmarked: {err}");
    }
}

#[cfg(target_os = "macos")]
mod apple {
    use std::io;
    use std::os::fd::AsRawFd;

    use tokio::net::UdpSocket;

    // From <sys/socket.h>; the libc crate does not export them.
    pub(super) const SO_NET_SERVICE_TYPE: libc::c_int = 0x1116;
    pub(super) const NET_SERVICE_TYPE_VO: libc::c_int = 4;

    pub(super) fn set_voice_service(socket: &UdpSocket) -> io::Result<()> {
        let value = NET_SERVICE_TYPE_VO;
        // SAFETY: the descriptor is open for the lifetime of `socket`, and `value` is a live
        // c_int whose size is passed along.
        let rc = unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                SO_NET_SERVICE_TYPE,
                (&raw const value).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::io;
    use std::os::windows::io::AsRawSocket;
    use std::ptr;

    use tokio::net::UdpSocket;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::NetworkManagement::QoS::{
        QOS_NON_ADAPTIVE_FLOW, QOS_VERSION, QOSAddSocketToFlow, QOSCloseHandle, QOSCreateHandle,
        QOSTrafficTypeVoice,
    };

    /// A qWAVE handle with the voice socket in a voice flow. Windows ignores `IP_TOS` set by
    /// applications; qWAVE is the supported way (and what Mumble uses). Closing the handle
    /// removes the flow.
    pub(super) struct Flow {
        handle: HANDLE,
    }

    // SAFETY: a qWAVE handle is not tied to the thread that created it.
    unsafe impl Send for Flow {}

    impl Flow {
        pub(super) fn voice(socket: &UdpSocket) -> io::Result<Self> {
            let version = QOS_VERSION {
                MajorVersion: 1,
                MinorVersion: 0,
            };
            let mut handle: HANDLE = ptr::null_mut();
            // SAFETY: both pointers refer to live locals.
            if unsafe { QOSCreateHandle(&version, &mut handle) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let flow = Self { handle };
            let mut flow_id = 0u32;
            // SAFETY: the handle is valid, the socket is open, and a connected socket needs no
            // destination address (null), so only `flow_id` is written.
            let added = unsafe {
                QOSAddSocketToFlow(
                    flow.handle,
                    socket.as_raw_socket() as usize,
                    ptr::null(),
                    QOSTrafficTypeVoice,
                    QOS_NON_ADAPTIVE_FLOW,
                    &mut flow_id,
                )
            };
            if added == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(flow)
        }
    }

    impl Drop for Flow {
        fn drop(&mut self) {
            // SAFETY: the handle came from QOSCreateHandle and is closed only here.
            if unsafe { QOSCloseHandle(self.handle) } == 0 {
                tracing::debug!(
                    "closing the qWAVE handle failed: {}",
                    io::Error::last_os_error()
                );
            }
        }
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use socket2::SockRef;
    use tokio::net::TcpListener;

    use super::*;

    async fn connected_udp(local: SocketAddr, peer: SocketAddr) -> Option<UdpSocket> {
        let socket = UdpSocket::bind(local).await.ok()?;
        socket.connect(peer).await.ok()?;
        Some(socket)
    }

    #[tokio::test]
    async fn ipv4_voice_socket_is_marked_expedited_forwarding() {
        let server: SocketAddr = (Ipv4Addr::LOCALHOST, 64738).into();
        let socket = connected_udp((Ipv4Addr::LOCALHOST, 0).into(), server)
            .await
            .expect("IPv4 loopback socket");
        let _marking = mark_voice(&socket, server);
        assert_eq!(SockRef::from(&socket).tos_v4().expect("IP_TOS"), VOICE_TOS);
    }

    #[tokio::test]
    async fn ipv6_voice_socket_is_marked_expedited_forwarding() {
        let server: SocketAddr = (Ipv6Addr::LOCALHOST, 64738).into();
        let Some(socket) = connected_udp((Ipv6Addr::LOCALHOST, 0).into(), server).await else {
            eprintln!("skipped: no IPv6 loopback");
            return;
        };
        let _marking = mark_voice(&socket, server);
        assert_eq!(tclass_v6(&socket), VOICE_TOS);
    }

    /// Reads `IPV6_TCLASS` directly, as `set_tclass_v6` writes it (socket2 lacks it on iOS).
    fn tclass_v6(socket: &impl std::os::fd::AsRawFd) -> u32 {
        let mut value: libc::c_int = -1;
        let mut len = size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: a live socket, and a c_int buffer whose size is passed alongside it.
        let rc = unsafe {
            libc::getsockopt(
                socket.as_raw_fd(),
                libc::IPPROTO_IPV6,
                libc::IPV6_TCLASS,
                (&raw mut value).cast(),
                &raw mut len,
            )
        };
        assert_eq!(rc, 0, "IPV6_TCLASS: {}", std::io::Error::last_os_error());
        u32::try_from(value).expect("traffic class")
    }

    #[tokio::test]
    async fn control_connection_is_marked_below_voice() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("listener");
        let server = listener.local_addr().expect("listener address");
        let stream = TcpStream::connect(server).await.expect("connect");
        mark_control(&stream, server);
        assert_eq!(
            SockRef::from(&stream).tos_v4().expect("IP_TOS"),
            CONTROL_TOS
        );
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn macos_voice_socket_uses_the_voice_service_type() {
        use std::os::fd::AsRawFd;

        let server: SocketAddr = (Ipv4Addr::LOCALHOST, 64738).into();
        let socket = connected_udp((Ipv4Addr::LOCALHOST, 0).into(), server)
            .await
            .expect("IPv4 loopback socket");
        let _marking = mark_voice(&socket, server);
        let mut value: libc::c_int = -1;
        let mut len = size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: the descriptor is open and `value`/`len` are live locals of matching size.
        let rc = unsafe {
            libc::getsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                apple::SO_NET_SERVICE_TYPE,
                (&raw mut value).cast(),
                &mut len,
            )
        };
        assert_eq!(rc, 0, "{}", io::Error::last_os_error());
        assert_eq!(value, apple::NET_SERVICE_TYPE_VO);
    }
}
