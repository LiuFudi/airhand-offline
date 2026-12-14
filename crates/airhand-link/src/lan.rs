//! Direct LAN sessions: the host listens on a fixed UDP port and the controller connects to its IP.
//! No relay, registry, control code, or server trust is involved. The authentication code is used as the
//! password for the existing SPAKE2 + Noise end-to-end handshake, so it never crosses the network in clear text.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use airhand_proto::handshake::{ControllerIntro, MAX_MSG};
use airhand_proto::session::ByeReason;
use airhand_proto::signal::Peer;
use anyhow::{Context, Result, bail};
use quinn::{Connection, Endpoint};
use tokio::sync::watch;
use tracing::{debug, info};

use crate::controller::{Established, establish};
use crate::direct::tls::{self, Cert, SERVER_NAME};
use crate::host::Incoming;
use crate::lanes::Router;
use crate::secure::{self, Identity, InitiatorParams};
use crate::tasks::OwnedTask;
use crate::wire::{read_frame, write_frame};

/// Default UDP port used by every host for offline LAN sessions. The controller may enter `IP:port` to
/// override it. Keep this separate from the relay's default 4433 so online mode never connects back to
/// Airhand's own LAN listener.
pub const PORT: u16 = 4434;

/// Port used by earlier offline builds. A controller explicitly entering `IP:4433` is retried on
/// [`PORT`] so old saved addresses keep working without reserving the relay port again.
pub const LEGACY_PORT: u16 = 4433;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// The host-side QUIC listener. One QUIC connection carries exactly one remote-control session.
pub struct LanListener {
    endpoint: Endpoint,
}

/// A newly accepted LAN connection. `guard` must be kept alive for as long as the session runs; it owns
/// the task that dispatches session lanes and datagrams.
pub struct LanAccepted {
    conn: Connection,
    router: std::sync::Arc<Router>,
    router_task: OwnedTask<()>,
    session_id: u64,
    init: Vec<u8>,
    peer: Peer,
}

/// Keeps the LAN router alive for the duration of a session.
pub struct LanRouterGuard(#[allow(dead_code)] OwnedTask<()>);

impl LanAccepted {
    /// Convert the accepted connection into the input consumed by [`crate::host::serve`].
    pub fn into_incoming(self, kick: watch::Receiver<ByeReason>) -> (Incoming, LanRouterGuard) {
        let Self {
            conn,
            router,
            router_task,
            session_id,
            init,
            peer,
        } = self;
        (
            Incoming {
                conn,
                router,
                session_id,
                init,
                code: 0,
                peer,
                kick,
                direct: None,
                file_limit: None,
            },
            LanRouterGuard(router_task),
        )
    }
}

impl LanListener {
    /// Listen on `addr` (normally `0.0.0.0:4434`).
    pub fn bind(addr: SocketAddr) -> Result<Self> {
        let cert = Cert::generate()?;
        let endpoint = Endpoint::server(tls::server_config(&cert)?, addr)
            .with_context(|| format!("can't listen for LAN connections on {addr}"))?;
        info!(addr = %endpoint.local_addr()?, "LAN listener started");
        Ok(Self { endpoint })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.endpoint.local_addr().map_err(Into::into)
    }

    /// Wait for one controller, accept its TLS connection, and read the framed end-to-end handshake init.
    pub async fn accept(&self) -> Result<LanAccepted> {
        let incoming = self
            .endpoint
            .accept()
            .await
            .context("the LAN listener stopped")?;
        let conn = incoming
            .accept()?
            .await
            .context("LAN QUIC handshake failed")?;
        let remote = conn.remote_address();
        let mut recv = tokio::time::timeout(HANDSHAKE_TIMEOUT, conn.accept_uni())
            .await
            .context("timed out waiting for the LAN handshake")??;
        let mut init = Vec::new();
        let read =
            tokio::time::timeout(HANDSHAKE_TIMEOUT, read_frame(&mut recv, MAX_MSG, &mut init))
                .await
                .context("timed out reading the LAN handshake")??;
        if !read || init.len() <= 8 {
            let _ = conn.close(0u32.into(), b"no handshake");
            bail!("the LAN controller closed before sending its handshake");
        }
        let session_id = u64::from_le_bytes(init[..8].try_into().unwrap());
        let init = init.split_off(8);
        debug!(peer = %remote, session_id, "LAN controller connected");
        let (router, router_task) = Router::start(&conn);
        Ok(LanAccepted {
            conn,
            router,
            router_task,
            session_id,
            init,
            peer: Peer {
                name: String::new(),
                ip: remote.ip(),
            },
        })
    }
}

/// Controller side: connect to `addr`, send the handshake init, and finish the end-to-end handshake.
/// `auth` is the six-digit authentication code shown by the host.
pub async fn connect_controller(
    addr: SocketAddr,
    auth: &str,
    identity: &Identity,
    intro: &ControllerIntro,
) -> Result<Established> {
    let bind: SocketAddr = if addr.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let mut endpoint = Endpoint::client(bind)?;
    let cert = Cert::generate()?;
    endpoint.set_default_client_config(tls::client_config_any(&cert)?);
    let conn = tokio::time::timeout(CONNECT_TIMEOUT, endpoint.connect(addr, SERVER_NAME)?)
        .await
        .with_context(|| format!("connecting to {addr} timed out"))?
        .with_context(|| format!("can't connect to the LAN host at {addr}"))?;

    // Build the initiator before sending: only the framed init travels on this first uni stream.
    let (initiator, init) = secure::initiate(InitiatorParams {
        code: 0,
        me: identity,
        host_key: None,
        pairing: Some(auth),
        intro,
    })?;
    let session_id = loop {
        let id = rand::random::<u64>();
        if id != 0 {
            break id;
        }
    };
    let mut payload = Vec::with_capacity(8 + init.len());
    payload.extend_from_slice(&session_id.to_le_bytes());
    payload.extend_from_slice(&init);
    let mut send = tokio::time::timeout(CONNECT_TIMEOUT, conn.open_uni())
        .await
        .context("opening the LAN handshake stream timed out")??;
    write_frame(&mut send, &payload).await?;
    send.finish()?;

    let (router, router_task) = Router::start(&conn);
    let established = establish(&router, &conn, session_id, initiator)
        .await
        .with_context(|| format!("LAN session with {addr} failed"))?;
    // Keep the endpoint, router task and connection alive until the session closes.
    let keep_conn = conn.clone();
    tokio::spawn(async move {
        let _endpoint = endpoint;
        let _router = router_task;
        let _cert = cert;
        let _ = keep_conn.closed().await;
    });
    Ok(established)
}

/// Parse `192.168.1.5`, `192.168.1.5:4434`, or `[fd00::1]:4434`.
pub fn parse_target(text: &str) -> Result<SocketAddr, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("enter the host IP address".into());
    }
    if let Ok(addr) = text.parse::<SocketAddr>() {
        return Ok(addr);
    }
    if let Ok(ip) = text.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, PORT));
    }
    Err("enter a valid IP address, optionally followed by :port".into())
}

/// Local addresses on which a controller can reach this host.
pub async fn local_addresses(port: u16) -> Vec<String> {
    let Ok(interfaces) = tokio::task::spawn_blocking(if_addrs::get_if_addrs).await else {
        return Vec::new();
    };
    let Ok(interfaces) = interfaces else {
        return Vec::new();
    };
    let mut out: Vec<String> = interfaces
        .into_iter()
        .filter(|i| i.is_oper_up())
        .filter_map(|i| {
            let ip = i.ip().to_canonical();
            if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
                return None;
            }
            Some(match ip {
                IpAddr::V4(ip) => format!("{ip}:{port}"),
                IpAddr::V6(ip) if ip.is_unicast_link_local() => return None,
                IpAddr::V6(ip) => format!("[{ip}]:{port}"),
            })
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Gate, HostStreams};
    use crate::secure::{PairingAttempt, hex};
    use airhand_proto::handshake::PublicKey;
    use std::sync::Mutex;
    use tokio::sync::oneshot;

    struct TestGate {
        identity: Identity,
        code: String,
        known: Mutex<bool>,
    }

    struct Attempt(String);

    impl PairingAttempt for Attempt {
        fn code(&self) -> &str {
            &self.0
        }

        fn complete(self: Box<Self>, _: PublicKey, _: &str) -> bool {
            true
        }
    }

    impl Gate for TestGate {
        fn identity(&self) -> Identity {
            self.identity.clone()
        }

        fn begin_pairing(&self) -> Option<Box<dyn PairingAttempt + '_>> {
            Some(Box::new(Attempt(self.code.clone())))
        }

        fn is_known(&self, _: &PublicKey) -> bool {
            *self.known.lock().unwrap()
        }
    }

    #[tokio::test]
    async fn lan_host_and_controller_complete_the_authenticated_session() {
        let listener = LanListener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = listener.local_addr().unwrap();
        let host_identity = Identity::generate();
        let expected_host = hex(host_identity.public());
        let (opened_tx, opened_rx) = oneshot::channel();
        let (finish_tx, finish_rx) = oneshot::channel();
        let host = tokio::spawn(async move {
            let accepted = listener.accept().await.unwrap();
            let (_kick_tx, kick) = watch::channel(ByeReason::Kicked);
            let (inc, guard) = accepted.into_incoming(kick);
            let session_id = inc.session_id;
            let gate = TestGate {
                identity: host_identity,
                code: "482913".into(),
                known: Mutex::new(false),
            };
            let (streams, admitted) = HostStreams::open(&inc, 2, 2, &gate).await.unwrap();
            assert_eq!(admitted.name, "controller");
            assert_eq!(admitted.admission, crate::secure::Admission::Paired);
            opened_tx.send(hex(&admitted.key)).unwrap();
            let _ = finish_rx.await;
            drop(streams);
            drop(guard);
            session_id
        });

        let controller = Identity::generate();
        let intro = secure::controller_intro(
            "controller",
            "windows",
            Default::default(),
            false,
            Vec::new(),
            false,
        );
        let established = connect_controller(addr, "482913", &controller, &intro)
            .await
            .unwrap();
        let controller_key = opened_rx.await.unwrap();
        assert_eq!(controller_key, hex(controller.public()));
        assert_eq!(hex(&established.peer), expected_host);
        let _ = finish_tx.send(());
        assert_eq!(established.session_id, host.await.unwrap());
    }

    #[tokio::test]
    async fn wrong_authentication_code_is_rejected() {
        let listener = LanListener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = listener.local_addr().unwrap();
        let host = tokio::spawn(async move {
            let accepted = listener.accept().await.unwrap();
            let (_kick_tx, kick) = watch::channel(ByeReason::Kicked);
            let (inc, guard) = accepted.into_incoming(kick);
            let gate = TestGate {
                identity: Identity::generate(),
                code: "482913".into(),
                known: Mutex::new(false),
            };
            let result = HostStreams::open(&inc, 2, 2, &gate).await;
            drop(guard);
            result.is_err()
        });

        let controller = Identity::generate();
        let intro = secure::controller_intro(
            "controller",
            "windows",
            Default::default(),
            false,
            Vec::new(),
            false,
        );
        let err = match connect_controller(addr, "000000", &controller, &intro).await {
            Ok(_) => panic!("a wrong authentication code was accepted"),
            Err(e) => e,
        };
        assert_eq!(
            crate::Problem::from_error(err, crate::Problem::failed),
            crate::Problem::PairingFailed
        );
        assert!(host.await.unwrap());
    }

    #[test]
    fn parses_lan_targets() {
        assert_eq!(
            parse_target("192.168.1.20").unwrap(),
            "192.168.1.20:4434".parse().unwrap()
        );
        assert_eq!(
            parse_target("192.168.1.20:5000").unwrap(),
            "192.168.1.20:5000".parse().unwrap()
        );
        assert_eq!(
            parse_target("[fd00::20]:5000").unwrap(),
            "[fd00::20]:5000".parse().unwrap()
        );
        assert_eq!(
            parse_target("fd00::20").unwrap(),
            "[fd00::20]:4434".parse().unwrap()
        );
        assert!(parse_target("not an ip").is_err());
    }
}
