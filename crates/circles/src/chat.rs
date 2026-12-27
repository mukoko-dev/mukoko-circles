//! A circle around the campfire: the one group conversation a circle has in Campfire, and who has a
//! seat in it. A circle's chat belongs to the circle, so it is opened here and never by Campfire's
//! own `create`; Campfire then re-checks each reader with [`may_sit`]'s answer through
//! `Store::still_eligible`.
//!
//! The documents are in the stored shape ([`crate::circle::wire`]), and the caller owns the I/O:
//! find or insert [`conversation`] by [`conversation_filter`], look for a seat by [`seat_filter`],
//! then insert [`seat`] or, when [`must_reseat`], apply [`reseat_update`]; either way apply
//! [`count_seat_update`] to the conversation.

use serde_json::{json, Value};

use crate::circle::wire::date;
use crate::{Access, SCHEMA_VERSION};

/// Whether the caller may sit at the circle's chat: its members, and the managers of the
/// organisation that owns it.
pub fn may_sit(access: &Access) -> bool {
    access.is_member()
}

/// Finds a circle's conversation: there is one, of type `group`.
pub fn conversation_filter(circle_id: &str) -> Value {
    json!({"circleId": circle_id, "conversationType": "group"})
}

/// What a new conversation holds beside the fields of [`conversation_filter`], which the upsert
/// writes. Nobody is seated yet.
pub fn conversation(circle: &Value, person: &str, id: &str, at: u64) -> Value {
    json!({
        "_id": id,
        "_schemaVersion": SCHEMA_VERSION,
        "name": circle.get("name").cloned().unwrap_or(Value::Null),
        "topic": Value::Null,
        "eventId": Value::Null,
        "createdByPersonId": person,
        "encryptionMode": "none",
        "visibility": "private",
        "isActive": true,
        "messageCount": 0,
        "participantCount": 0,
        "lastMessageAt": Value::Null,
        "mukoko": {"routingSource": "circles"},
        "createdAt": date(at),
        "updatedAt": date(at),
    })
}

/// Finds a person's seat, whatever its status.
pub fn seat_filter(conversation_id: &str, person: &str) -> Value {
    json!({"conversationId": conversation_id, "participantPersonId": person})
}

/// A first seat.
pub fn seat(conversation_id: &str, person: &str, id: &str, at: u64) -> Value {
    json!({
        "_id": id,
        "_schemaVersion": SCHEMA_VERSION,
        "conversationId": conversation_id,
        "participantPersonId": person,
        "participantEntityId": person,
        "membershipStatus": "join",
        "powerLevel": 0,
        "isActive": true,
        "notificationsEnabled": true,
        "joinedAt": date(at),
        "createdAt": date(at),
        "updatedAt": date(at),
    })
}

/// Whether a seat was left (or taken away) and the person, a member again, sits back down in it.
pub fn must_reseat(seat: &Value) -> bool {
    seat.get("membershipStatus").and_then(Value::as_str) != Some("join")
}

/// The update that seats a returning person.
pub fn reseat_update(at: u64) -> Value {
    json!({"$set": {
        "membershipStatus": "join",
        "isActive": true,
        "joinedAt": date(at),
        "updatedAt": date(at),
    }})
}

/// The update that counts one more seated person on the conversation.
pub fn count_seat_update(at: u64) -> Value {
    json!({"$inc": {"participantCount": 1}, "$set": {"updatedAt": date(at)}})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_conversation_is_empty_private_and_never_restates_its_filter() {
        let c = conversation(&json!({"name": "Cousins"}), "p1", "cc", 7);
        assert_eq!(c["name"], "Cousins");
        assert_eq!(c["participantCount"], 0);
        assert_eq!(c["visibility"], "private");
        // An upsert refuses a field that is in both the filter and the insert.
        for k in ["circleId", "conversationType"] {
            assert!(c.get(k).is_none(), "{k}");
            assert!(conversation_filter("c1").get(k).is_some(), "{k}");
        }
    }

    #[test]
    fn a_person_who_left_is_reseated_and_a_seated_one_is_not() {
        let s = seat("cc", "p1", "s1", 7);
        assert!(!must_reseat(&s));
        for gone in ["leave", "ban"] {
            assert!(must_reseat(&json!({"membershipStatus": gone})), "{gone}");
        }
        assert_eq!(reseat_update(9)["$set"]["membershipStatus"], "join");
    }

    // Campfire's in-memory store is I/O-free. Poll its ready futures directly
    // so this cross-crate contract test adds no async runtime to Circles.
    fn ready<T>(future: impl std::future::Future<Output = T>) -> T {
        use std::task::{Context, Poll, Waker};
        let mut future = std::pin::pin!(future);
        match std::future::Future::poll(future.as_mut(), &mut Context::from_waker(Waker::noop())) {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("the in-memory Campfire store must not wait for I/O"),
        }
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn paired_chat_keeps_read_boundaries_and_rechecks_circle_membership() {
        use nyuchi_campfire::{self as campfire, Env, MemoryStore, MessageInput};
        use std::sync::atomic::{AtomicU32, Ordering};

        let store = MemoryStore::new();
        let mut chat = conversation(&json!({"name": "Community"}), "p1", "cc", 1);
        chat["circleId"] = json!("c1");
        chat["conversationType"] = json!("group");
        chat["participantCount"] = json!(2);
        store.seed(
            chat,
            vec![seat("cc", "p1", "s1", 1), seat("cc", "p2", "s2", 1)],
        );
        store.allow("c1", "p1");
        store.allow("c1", "p2");

        let next = AtomicU32::new(0);
        let id = || format!("test-{}", next.fetch_add(1, Ordering::Relaxed));
        let env = Env {
            now_ms: 2,
            new_id: &id,
        };
        let input = MessageInput {
            content: "Hello".into(),
            message_type: "text".into(),
            reply_to_message_id: None,
        };
        let first = ready(campfire::send(&store, &env, "cc", "p1", &input)).unwrap();
        let last = ready(campfire::send(&store, &env, "cc", "p1", &input)).unwrap();
        let first_id = first["_id"].as_str().unwrap();
        let last_id = last["_id"].as_str().unwrap();
        let latest = ready(campfire::read(&store, &env, "cc", "p2", last_id)).unwrap();
        let replay = ready(campfire::read(&store, &env, "cc", "p2", first_id)).unwrap();
        assert_eq!(latest["lastReadSequence"], 2);
        assert_eq!(replay, latest);
        assert!(ready(campfire::read(&store, &env, "cc", "stranger", last_id)).is_err());

        store.disallow("c1", "p2");
        assert!(ready(campfire::read(&store, &env, "cc", "p2", last_id)).is_err());
    }

    #[test]
    fn only_the_circles_people_sit() {
        let mut a = Access {
            circle_id: "c1".into(),
            circle_type: "public".into(),
            membership_status: None,
            membership_role: None,
            org_role: None,
        };
        // Anyone may read a public circle; only its members sit at its chat.
        assert!(a.can_read() && !may_sit(&a));
        a.membership_status = Some("active".into());
        assert!(may_sit(&a));
        a.membership_status = Some("banned".into());
        assert!(!may_sit(&a));
    }
}
