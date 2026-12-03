//! Server-defined context-menu entries ("context actions").
//!
//! A standard server sends `ContextActionModify` only when a server-side script asks it to (through
//! the server's Ice interface); the server never adds entries on its own. A client triggers an entry
//! with `ContextAction`, naming the server, one channel or one person as the target. The crate keeps
//! no list of entries: each change arrives as [`crate::Event::ContextAction`], and a new connection
//! starts without any, as it does on the server.
//!
//! `action` and `text` are server text: untrusted input, passed through unchanged (not cleaned,
//! not shortened) and never logged.

use crate::proto;
use crate::proto::context_action_modify::Operation;

/// Context bit: the entry belongs to the server (e.g. the server's menu).
pub const SERVER: u32 = 0x01;
/// Context bit: the entry belongs to channels.
pub const CHANNEL: u32 = 0x02;
/// Context bit: the entry belongs to people.
pub const USER: u32 = 0x04;

/// A context-menu entry the server added or removed for this connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextActionChange {
    /// An entry was added, or an existing one with the same `action` replaced. `context` holds the
    /// bits ([`SERVER`], [`CHANNEL`], [`USER`]) as sent; bits beyond these are kept, not dropped.
    Added {
        action: String,
        text: String,
        context: u32,
    },
    /// The entry with this `action` was removed.
    Removed { action: String },
}

/// What a triggered context action refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextActionTarget {
    /// The server itself: neither a session nor a channel is sent.
    Server,
    /// One channel, by id.
    Channel(u32),
    /// One person, by session.
    User(u32),
}

/// Reads a `ContextActionModify`. A message without `operation` counts as an addition, because
/// servers before Mumble 1.2.4 do not send the field. An unknown `operation` gives `None`.
pub fn from_message(m: proto::ContextActionModify) -> Option<ContextActionChange> {
    let operation = match m.operation {
        None => Operation::Add,
        Some(raw) => Operation::try_from(raw).ok()?,
    };
    Some(match operation {
        Operation::Add => ContextActionChange::Added {
            action: m.action,
            text: m.text.unwrap_or_default(),
            context: m.context.unwrap_or_default(),
        },
        Operation::Remove => ContextActionChange::Removed { action: m.action },
    })
}

/// The `ContextAction` that triggers `action` on `target`; only the field of that target is set.
pub fn to_message(action: &str, target: ContextActionTarget) -> proto::ContextAction {
    let (session, channel_id) = match target {
        ContextActionTarget::Server => (None, None),
        ContextActionTarget::Channel(id) => (None, Some(id)),
        ContextActionTarget::User(session) => (Some(session), None),
    };
    proto::ContextAction {
        session,
        channel_id,
        action: action.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use prost::Message;

    use super::*;

    fn modify(operation: Option<i32>) -> proto::ContextActionModify {
        proto::ContextActionModify {
            action: "kick_afk".into(),
            text: Some("Kick if idle".into()),
            context: Some(USER | CHANNEL),
            operation,
        }
    }

    #[test]
    fn an_add_becomes_added() {
        assert_eq!(
            from_message(modify(Some(Operation::Add as i32))),
            Some(ContextActionChange::Added {
                action: "kick_afk".into(),
                text: "Kick if idle".into(),
                context: USER | CHANNEL,
            })
        );
    }

    #[test]
    fn a_remove_becomes_removed() {
        assert_eq!(
            from_message(modify(Some(Operation::Remove as i32))),
            Some(ContextActionChange::Removed {
                action: "kick_afk".into()
            })
        );
    }

    #[test]
    fn a_message_without_operation_is_an_add() {
        assert!(matches!(
            from_message(modify(None)),
            Some(ContextActionChange::Added { .. })
        ));
    }

    #[test]
    fn an_unknown_operation_is_not_reported() {
        assert_eq!(from_message(modify(Some(7))), None);
    }

    #[test]
    fn missing_text_and_context_become_empty() {
        let m = proto::ContextActionModify {
            action: "a".into(),
            ..Default::default()
        };
        assert_eq!(
            from_message(m),
            Some(ContextActionChange::Added {
                action: "a".into(),
                text: String::new(),
                context: 0,
            })
        );
    }

    #[test]
    fn unknown_context_bits_and_long_text_pass_through() {
        let text = "<b>x</b>".repeat(10_000);
        let m = proto::ContextActionModify {
            action: "a".repeat(5_000),
            text: Some(text.clone()),
            context: Some(0xFFFF_FFF8 | SERVER),
            operation: None,
        };
        // Decoding from the wire, as the client does, must not change anything either.
        let decoded =
            proto::ContextActionModify::decode(m.encode_to_vec().as_slice()).expect("decode");
        assert_eq!(
            from_message(decoded),
            Some(ContextActionChange::Added {
                action: "a".repeat(5_000),
                text,
                context: 0xFFFF_FFF9,
            })
        );
    }

    #[test]
    fn each_target_sets_only_its_own_field() {
        let cases = [
            (ContextActionTarget::Server, None, None),
            (ContextActionTarget::Channel(0), None, Some(0)),
            (ContextActionTarget::Channel(12), None, Some(12)),
            (ContextActionTarget::User(0), Some(0), None),
            (ContextActionTarget::User(42), Some(42), None),
        ];
        for (target, session, channel_id) in cases {
            let m = to_message("kick_afk", target);
            assert_eq!(m.action, "kick_afk");
            assert_eq!(
                (m.session, m.channel_id),
                (session, channel_id),
                "{target:?}"
            );
        }
    }
}
