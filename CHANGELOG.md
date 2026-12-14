# Changelog

All notable changes to this project are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project follows [Semantic Versioning](https://semver.org/). Below 1.0, interface changes may happen in any release and are listed here.

## [Unreleased]

## [0.5.0] - 2026-12-14

### Changed

- **Breaking (build):** the TLS connection uses aws-lc-rs instead of ring, the crypto library rustls now recommends. It needs a C compiler on every platform, and some targets also need CMake. The API is unchanged.

### Security

- The control channel offers the post-quantum key exchange X25519MLKEM768 and uses it when the server supports it (OpenSSL 3.5 or newer). Older servers keep working with the classical key exchanges. The key of the encrypted voice channel is sent over this connection, so it benefits as well.

## [0.4.1] - 2026-12-05

### Fixed

- The crate builds for iOS again. 0.4.0 set the IPv6 traffic class through a socket2 function that does not exist on iOS; it is now set directly.

## [0.4.0] - 2026-12-05

### Changed

- **Breaking:** the ban-list helpers `from_message` and `to_message` are no longer re-exported at the crate root, where they were easy to confuse with the functions of the same names in `context_action`. Migration: call `mumble_client_protocol::ban::from_message` / `ban::to_message` (or `use mumble_client_protocol::ban;`). The other ban helpers (`query_message`, `parse_iso`, `format_start`, `wire_mask`, `ADDRESS_LEN`, `Ban`) stay at the root.

### Documentation

- The crate docs now state the limits: the voice transport never reports its own connection quality (call `Handle::report_voice_link`), and context actions have unit tests only, no live test.
- The live tests use one switch: they run only with `MUMBLE_LIVE=1`; before, `live.rs` and `live_drain.rs` ignored it and the other files treated an unset variable as on. Documented in the README, `CONTRIBUTING.md` and `testenv/README.md`. The wrong autoban warning in `tests/live.rs` is removed (the test servers have it off).

### Fixed

- Voice is now marked as real-time traffic, as the original Mumble client does, so routers, Wi-Fi access points and the operating system can send it ahead of large downloads. The UDP voice socket gets DSCP EF (`IP_TOS`/`IPV6_TCLASS` 0xB8; on macOS also the voice service type `NET_SERVICE_TYPE_VO`, on Windows a qWAVE `QOSTrafficTypeVoice` flow instead, because Windows ignores `IP_TOS` from applications). The TLS control channel, which carries voice when UDP is blocked, gets DSCP CS5 (0xA0) on Linux and macOS. A refused marking is logged once and the connection keeps working unmarked.

## [0.3.0] - 2026-12-03

### Added

- Server-defined context-menu entries (context actions). An incoming `ContextActionModify` arrives as the new `Event::ContextAction` with a `ContextActionChange` (`Added { action, text, context }` or `Removed { action }`); a message without `operation` counts as `Added`, as on servers before Mumble 1.2.4, and one with an unknown `operation` is skipped. `action` and `text` are passed through unchanged. The context bits are `context_action::SERVER`, `CHANNEL` and `USER`. `Handle::send_context_action(action, target)` triggers an entry on a `ContextActionTarget` (`Server`, `Channel(id)` or `User(session)`) and sends only that target's field. The crate keeps no list of entries.

### Changed

- **Breaking:** `Event` has the new variant `ContextAction`. Code that matches `Event` without a wildcard arm has to be adjusted.

## [0.2.1] - 2026-12-01

### Added

- `Handle::send_user_remove` sends a `proto::UserRemove` as given, so a client can ban by certificate or by address alone on a Mumble 1.6 server (`ban_certificate`, `ban_ip`). A ban that switches off both methods is refused with the new `UserRemoveError::NoBanMethod`, because a 1.6 server drops it without a ban or a kick. `Handle::remove_user` is unchanged.
- A Mumble 1.6 server (`v16`) in `testenv/` for the live tests, with a live test of the two single-method bans.

## [0.2.0] - 2026-12-01

### Added

- Mumble 1.6 protocol additions, from `src/Mumble.proto` of Mumble's `1.6.x` branch: `RejectReason::NoNewConnections` (a server that takes no new connections), the `ban_certificate` and `ban_ip` fields of `proto::UserRemove`, and the rolling packet statistics in `proto::UserStats` (`rolling_stats`, `proto::user_stats::RollingStats`). `Handle::remove_user` sends neither ban field, which a 1.6 server treats as a ban on certificate and address, as before.

### Changed

- **Breaking:** the additions above extend public types. Code that matches `RejectReason` or `proto::reject::RejectType` without a wildcard arm, or builds `proto::UserRemove` or `proto::UserStats` without `..Default::default()`, has to be adjusted.

## [0.1.0] - 2026-11-14

First release.

### Added

- Control channel: TLS with an optional client certificate, a server-certificate check that hands the decision to the caller, login, keep-alive pings and an event stream with typed errors.
- Server state: channel tree, users and server settings, built from the server's messages.
- Commands: text messages, channels, whisper and shout targets, channel listening, ACL queries, kick and ban, the ban list, registered users, permission queries and plugin data.
- Client-side pacing for messages the server rate-limits, with `Handle::flush`, `Handle::disconnect` and `Handle::closed`.
- Voice transport: OCB2-AES128 encrypted UDP in the legacy and protobuf packet formats, with fallback to the TCP tunnel and back.
- Server query through the UDP ping, in the protobuf and the legacy format.
- A packet tap for debugging tools.
- `examples/text_bot.rs`, a minimal bot that answers `!ping`.
- Local Mumble 1.5, 1.4 and 1.3 test servers in `testenv/` for the live tests.

### Changed

- Extracted from the Mumcord `crates/protocol` crate (`mumcord-protocol`) and relicensed under `MIT OR Apache-2.0`.
- The default client release name servers show is now `mumble-client-protocol <version>`; `set_client_release` still overrides it.
