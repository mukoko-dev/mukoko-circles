# nyuchi-circles

A circle is a community, and Campfire is the fire it sits around. This crate is the rules of the
circle: its types (`public`, `private`, `secret`, `broadcast`), roles, membership, posts and
moderation, and who has a seat at its chat. `nyuchi-campfire` is the rules of the chat itself.

Everything is a pure function. The crate builds the documents, filters and updates (in MongoDB's
JSON shape) and your app runs them, in a server or in a Cloudflare Worker
(`wasm32-unknown-unknown`).

| Module       | What it decides                                                        |
| ------------ | ---------------------------------------------------------------------- |
| (crate root) | Roles and ranks, one caller's `Access` to one circle, moderation steps |
| `circle`     | Finding, creating, editing and archiving a circle, and membership      |
| `feed`       | Posts, comments, reactions, changes of role and of owner               |
| `chat`       | The Campfire conversation a circle sits around, and its seats          |

```rust
use nyuchi_circles::{chat, Access};
use serde_json::json;

let rudo = Access {
    circle_id: "cousins".into(),
    circle_type: "private".into(),
    membership_status: Some("active".into()),
    membership_role: Some("member".into()),
    org_role: None,
};
assert!(rudo.can_read() && !rudo.is_staff());

// A member sits at the circle's chat: find or insert the conversation, then seat them.
assert!(chat::may_sit(&rudo));
let find = chat::conversation_filter("cousins");
let insert = chat::conversation(&json!({"name": "Cousins"}), "rudo", "chat-1", 1_800_000_000_000);
let seat = chat::seat("chat-1", "rudo", "seat-1", 1_800_000_000_000);
assert_eq!(find["circleId"], "cousins");
assert_eq!(insert["name"], "Cousins");
assert_eq!(seat["participantPersonId"], "rudo");

// Someone who is not a member does not.
let stranger = Access { membership_status: None, membership_role: None, ..rudo };
assert!(!stranger.can_read() && !chat::may_sit(&stranger));
```

A circle has one conversation today. Several channels feeding one Campfire is planned, not built.

## Licence

Apache-2.0. © 2026 Nyuchi.
