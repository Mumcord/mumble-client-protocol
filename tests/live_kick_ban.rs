//! Kick and ban of a person against the local test server.
//! Start the server first, then:
//! `MUMBLE_LIVE=1 cargo test --test live_kick_ban -- --ignored --test-threads=1`
//!
//! What the run measures on mumble-server 1.5.735 with the default settings:
//! - the kicked client receives `UserRemove` with the reason and can connect again afterwards;
//! - a kick without the right is refused with `PermissionDenied`, and the server reports the Kick
//!   and Ban mask it checked, so a client can hide the action from that user;
//! - `UserRemove` with `ban = true` takes the server's own default length and both targets, which is
//!   why a chosen length or a single target goes through the ban list;
//! - an entry added to the list ends at start + duration and blocks that client for the length
//!   the client chose, while `UserRemove ban = true` uses the server's default length;
//! - `UserStats` carries the address only to admins.
//!
//! What the second test measures on mumble-server 1.6.1001 (`testenv/up.sh v16`):
//! - `UserRemove` with `ban_certificate` alone writes an entry with the certificate, and only that
//!   certificate is refused afterwards; the entry's address and prefix length are left unset by
//!   the server and read back as arbitrary values;
//! - `ban_ip` alone writes an entry with the address and no certificate;
//! - a certificate-only ban of a person without a certificate is dropped: no entry, no kick.
//!
//! The test server may be shared with other test runs, so the run clears the list at the start and after
//! every entry it writes.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use mumble_client_protocol::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use mumble_client_protocol::{
    ClientIdentity, ConnectConfig, DisconnectReason, Event, MumbleVersion, UserRemoveError, ban,
    cert_hash, connect, permissions, proto, wire_mask,
};
use tokio::sync::mpsc::UnboundedReceiver;

/// Port of the v15 server; `MUMBLE_PORT_BASE` moves it like `testenv/up.sh` does.
fn v15() -> u16 {
    std::env::var("MUMBLE_PORT_BASE")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(64738)
}
/// Port of the v16 server, four above the v15 one.
fn v16() -> u16 {
    v15() + 4
}
const WAIT: Duration = Duration::from_secs(10);

/// A certificate the same client can present again after it is kicked, so the ban entry matches it
/// on the second connect.
struct SameIdentity {
    name: String,
    cert: Vec<u8>,
    key: Vec<u8>,
    hash: String,
}

fn identity(name: &str) -> SameIdentity {
    let generated = rcgen::generate_simple_self_signed(vec![name.to_owned()]).expect("cert");
    SameIdentity {
        name: name.to_owned(),
        cert: generated.cert.der().to_vec(),
        key: generated.signing_key.serialize_der(),
        hash: cert_hash(&CertificateDer::from(generated.cert.der().to_vec())),
    }
}

impl SameIdentity {
    fn client(&self) -> ClientIdentity {
        ClientIdentity {
            chain: vec![CertificateDer::from(self.cert.clone())],
            key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key.clone())),
        }
    }

    fn config(&self, admin: bool) -> ConnectConfig {
        config(&self.name, self.client(), admin)
    }
}

fn raw_identity(name: &str) -> ClientIdentity {
    let generated = rcgen::generate_simple_self_signed(vec![name.to_owned()]).expect("cert");
    ClientIdentity {
        chain: vec![CertificateDer::clone(generated.cert.der())],
        key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            generated.signing_key.serialize_der(),
        )),
    }
}

fn superuser_password() -> Option<String> {
    let from_env = std::env::var("SUPERUSER_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty());
    from_env.or_else(|| {
        let dir = std::env::var("MUMBLE_TESTENV_DIR")
            .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/testenv").to_owned());
        std::fs::read_to_string(format!("{dir}/.env"))
            .ok()?
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| *key == "SUPERUSER_PASSWORD")
            .map(|(_, value)| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    })
}

fn config(name: &str, ident: ClientIdentity, admin: bool) -> ConnectConfig {
    ConnectConfig {
        host: "127.0.0.1".to_owned(),
        port: v15(),
        username: name.to_owned(),
        password: if admin { superuser_password() } else { None },
        tokens: Vec::new(),
        identity: Some(ident),
        verify_cert: Arc::new(|_| true),
        login_timeout: WAIT,
    }
}

async fn connect_admin() -> mumble_client_protocol::Connection {
    // SuperUser is the login name plus the password; the certificate only identifies the client.
    connect(config("SuperUser", raw_identity("kick-ban-admin"), true))
        .await
        .expect("SuperUser login")
}

async fn read_denial(events: &mut UnboundedReceiver<Event>) -> Event {
    tokio::time::timeout(WAIT, async {
        loop {
            match events.recv().await {
                Some(event @ Event::PermissionDenied(_)) => return event,
                Some(_) => {}
                None => panic!("stream ended"),
            }
        }
    })
    .await
    .expect("no refusal")
}

async fn read_list(events: &mut UnboundedReceiver<Event>) -> Vec<ban::Ban> {
    tokio::time::timeout(WAIT, async {
        loop {
            match events.recv().await {
                Some(Event::BanList(list)) => return list,
                Some(Event::PermissionDenied(denied)) => panic!("refused: {denied:?}"),
                Some(_) => {}
                None => panic!("stream ended"),
            }
        }
    })
    .await
    .expect("no ban list answer")
}

/// The person's own connection figures, as the server answers the admin's request.
async fn read_stats(
    events: &mut UnboundedReceiver<Event>,
) -> Box<mumble_client_protocol::proto::UserStats> {
    tokio::time::timeout(WAIT, async {
        loop {
            match events.recv().await {
                Some(Event::UserStats(stats)) => return stats,
                Some(Event::PermissionDenied(denied)) => panic!("refused: {denied:?}"),
                Some(_) => {}
                None => panic!("stream ended"),
            }
        }
    })
    .await
    .expect("no stats answer")
}

#[tokio::test]
#[ignore = "needs the local test server (testenv/up.sh v15)"]
async fn kicks_with_a_reason_and_bans_with_the_chosen_length() {
    if std::env::var("MUMBLE_LIVE").is_ok_and(|v| v != "1") {
        return;
    }
    let guest = identity("kick-ban-guest");
    let quick = identity("kick-ban-quick");
    let mut admin = connect_admin().await;
    // Every run starts and ends with an empty list: the entry below covers the address this test
    // environment connects from, so it must not be left standing for other test runs.
    admin.handle.send_ban_list(&[]).expect("clear");
    admin.handle.flush().await.expect("flush");

    // A user without the right is refused, and the server names the mask it checked.
    let admin_session = admin
        .handle
        .with_state(|state| state.session)
        .expect("admin session");
    let mut plain = connect(config(
        "kick-ban-plain",
        raw_identity("kick-ban-plain"),
        false,
    ))
    .await
    .expect("plain login");
    plain
        .handle
        .remove_user(admin_session, Some("no right"), false)
        .expect("send");
    let denied = read_denial(&mut plain.events).await;
    assert_eq!(
        match denied {
            Event::PermissionDenied(d) => d.permission,
            _ => panic!("expected a refusal"),
        },
        Some(permissions::KICK | permissions::BAN)
    );
    plain.handle.disconnect();

    let mut second = connect(guest.config(false))
        .await
        .expect("second client login");
    let session = second
        .handle
        .with_state(|state| state.session)
        .expect("session");

    // The address the ban entry needs is what only an admin gets in UserStats.
    admin
        .handle
        .request_user_stats(session, false)
        .expect("stats");
    let stats = read_stats(&mut admin.events).await;
    assert_eq!(stats.session, Some(session));
    let address = stats
        .address
        .as_deref()
        .and_then(ban::read_address)
        .expect("address");
    // A single address goes out in the length the server counts on the 16-byte wire form, which users
    // still read as /32.
    assert_eq!(wire_mask(address, 32), 128);

    // Kick with a reason: the person sees the reason and can come back. For the person who
    // is removed the message ends the connection as `DisconnectReason::Kicked`.
    admin
        .handle
        .remove_user(session, Some("spam"), false)
        .expect("kick");
    admin.handle.flush().await.expect("flush");
    let kicked = tokio::time::timeout(WAIT, async {
        loop {
            match second.events.recv().await {
                Some(Event::Disconnected(DisconnectReason::Kicked { reason, ban, .. })) => {
                    return (reason, ban);
                }
                Some(_) => {}
                None => panic!("stream ended"),
            }
        }
    })
    .await
    .expect("no kick delivered");
    assert_eq!(kicked.0.as_deref(), Some("spam"));
    assert!(!kicked.1, "a kick is not a ban");

    let again = connect(guest.config(false))
        .await
        .expect("the kicked client can reconnect");

    // Precise ban with a chosen length: the entry the client writes is what the server keeps,
    // its end is start plus the length, and the client is refused.
    let entry = ban::Ban {
        address,
        mask: 32,
        name: Some("kick-ban-second".into()),
        hash: Some(guest.hash.clone()),
        reason: Some("spam links".into()),
        start: Some(ban::format_start(SystemTime::now())),
        duration: 3600,
    };
    admin.handle.send_ban_list(&[entry]).expect("save");
    admin.handle.flush().await.expect("flush");
    admin.handle.query_ban_list().expect("query");
    let saved = read_list(&mut admin.events).await;
    assert_eq!(saved.len(), 1);
    assert_eq!(
        saved[0].duration, 3600,
        "the server keeps the chosen length"
    );
    assert_eq!(saved[0].mask, 32, "the family's own length reads back");
    assert!(
        saved[0].end_time().is_some(),
        "the entry has an end a client can show"
    );

    again.handle.disconnect();
    assert!(
        connect(guest.config(false)).await.is_err(),
        "the banned client cannot connect"
    );
    admin.handle.send_ban_list(&[]).expect("unban");
    admin.handle.flush().await.expect("flush");

    // Quick ban: the standard message takes the server's own default length, which the client cannot
    // choose, so a chosen length needs the list. On this server that default is 0, which
    // the client reads as permanent.
    let quick_conn = connect(quick.config(false)).await.expect("quick login");
    let quick_session = quick_conn
        .handle
        .with_state(|state| state.session)
        .expect("session");
    admin
        .handle
        .remove_user(quick_session, Some("default length"), true)
        .expect("quick ban");
    admin.handle.flush().await.expect("flush");
    admin.handle.query_ban_list().expect("query");
    let after = read_list(&mut admin.events).await;
    assert_eq!(after.len(), 1, "the quick ban wrote one entry");
    assert_eq!(
        after[0].duration, 0,
        "this server's default length is permanent, which is why the dialog cannot choose a length
         when the list cannot be read"
    );
    assert_eq!(after[0].hash.as_deref(), Some(quick.hash.as_str()));
    assert_eq!(after[0].mask, 32, "the entry covers exactly that address");

    admin.handle.send_ban_list(&[]).expect("clear");
    admin.handle.flush().await.expect("flush");
}

fn on_v16(config: ConnectConfig) -> ConnectConfig {
    ConnectConfig {
        port: v16(),
        ..config
    }
}

fn ban_by(session: u32, certificate: bool, address: bool) -> proto::UserRemove {
    proto::UserRemove {
        session,
        reason: Some("one method".to_owned()),
        ban: Some(true),
        ban_certificate: Some(certificate),
        ban_ip: Some(address),
        ..Default::default()
    }
}

/// The list as the server holds it once it has handled everything sent before.
async fn list_now(admin: &mut mumble_client_protocol::Connection) -> Vec<ban::Ban> {
    admin.handle.flush().await.expect("flush");
    admin.handle.query_ban_list().expect("query");
    read_list(&mut admin.events).await
}

#[tokio::test]
#[ignore = "needs the local test server (testenv/up.sh v16)"]
async fn bans_by_certificate_or_address_alone_on_mumble_1_6() {
    if std::env::var("MUMBLE_LIVE").is_ok_and(|v| v != "1") {
        return;
    }
    let guest = identity("ban-method-guest");
    let mut admin = connect(on_v16(config(
        "SuperUser",
        raw_identity("ban-method-admin"),
        true,
    )))
    .await
    .expect("SuperUser login");
    assert!(
        admin.handle.server_version() >= Some(MumbleVersion::new(1, 6, 0)),
        "older servers ignore the two fields"
    );
    // The address entry below covers the address this test environment connects from, so the
    // list is emptied at the start and after every entry.
    admin.handle.send_ban_list(&[]).expect("clear");

    let first = connect(on_v16(guest.config(false)))
        .await
        .expect("guest login");
    let session = first
        .handle
        .with_state(|state| state.session)
        .expect("session");
    admin
        .handle
        .request_user_stats(session, false)
        .expect("stats");
    let address = read_stats(&mut admin.events)
        .await
        .address
        .as_deref()
        .and_then(ban::read_address)
        .expect("address");

    // A ban that names no method is refused before it is sent; the server would drop it.
    assert_eq!(
        admin.handle.send_user_remove(ban_by(session, false, false)),
        Err(UserRemoveError::NoBanMethod)
    );
    assert!(list_now(&mut admin).await.is_empty());

    // Certificate only: the entry carries the certificate.
    admin
        .handle
        .send_user_remove(ban_by(session, true, false))
        .expect("certificate ban");
    let by_certificate = list_now(&mut admin).await;
    assert_eq!(by_certificate.len(), 1, "one entry");
    assert_eq!(by_certificate[0].hash.as_deref(), Some(guest.hash.as_str()));
    // The address and prefix length of this entry are not checked: mumble-server 1.6.1001 never
    // sets them for a certificate ban and answers with whatever its memory held. What counts is
    // that the address is not banned, which the second login below shows.
    assert!(
        connect(on_v16(guest.config(false))).await.is_err(),
        "the banned certificate cannot connect"
    );
    let other = connect(on_v16(config(
        "ban-method-other",
        raw_identity("ban-method-other"),
        false,
    )))
    .await
    .expect("another certificate from the same address still connects");
    other.handle.disconnect();
    admin.handle.send_ban_list(&[]).expect("clear");

    // Address only: the entry carries exactly that address and no certificate.
    let second = connect(on_v16(guest.config(false)))
        .await
        .expect("guest login after the unban");
    let session = second
        .handle
        .with_state(|state| state.session)
        .expect("session");
    admin
        .handle
        .send_user_remove(ban_by(session, false, true))
        .expect("address ban");
    let by_address = list_now(&mut admin).await;
    admin.handle.send_ban_list(&[]).expect("clear");
    assert_eq!(by_address.len(), 1, "one entry");
    assert!(
        !by_address[0].bans_hash(),
        "no certificate in an address ban"
    );
    assert_eq!(by_address[0].address, address);
    assert_eq!(
        wire_mask(address, by_address[0].mask),
        128,
        "that address only"
    );

    // A person without a certificate cannot be banned by certificate: the server drops the
    // message, so there is no entry and the person stays connected.
    let bare = connect(on_v16(ConnectConfig {
        identity: None,
        ..config("ban-method-bare", raw_identity("unused"), false)
    }))
    .await
    .expect("login without a certificate");
    let bare_session = bare
        .handle
        .with_state(|state| state.session)
        .expect("session");
    admin
        .handle
        .send_user_remove(ban_by(bare_session, true, false))
        .expect("send");
    assert!(list_now(&mut admin).await.is_empty(), "nothing was written");
    assert!(
        admin
            .handle
            .with_state(|state| state.users.contains_key(&bare_session)),
        "the person was not removed"
    );
    assert!(bare.handle.is_connected());

    admin.handle.send_ban_list(&[]).expect("clear");
    admin.handle.flush().await.expect("flush");
}
