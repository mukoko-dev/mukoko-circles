//! The person routes of Circles, first half (`circles-a`): discovery, a circle's create, read,
//! edit, archive and handle, and membership (join, leave, invites, requests, remove).
//!
//! Everything here is pure: it builds the MongoDB filters and updates the routes run, validates
//! bodies and query strings the way FastAPI and pydantic did, shapes the public views, decides a
//! membership transition and redacts person ids from a public answer. The caller owns the I/O.
//! Roles, ranks and a caller's `Access` are at the crate root (the shared groundwork).
//!
//! A stored document is a `serde_json::Value` in MongoDB shape with every timestamp as
//! `{"$date": <unix ms>}` ([`wire`]); [`wire::to_wire`] turns that into what the Nyuchi APIs answer.

pub mod body;
pub mod membership;
pub mod query;
pub mod redact;
pub mod view;
pub mod wire;

/// The database holding the organisation entities and their memberships.
pub const DB_ENTITY: &str = "entity";
/// The database holding persons and the handle registry (`username`).
pub const DB_IDENTITY: &str = "identity";
/// The database holding the audit log.
pub const DB_PLATFORM: &str = "platform";
/// The database holding interest categories.
pub const DB_ENGAGEMENT: &str = "engagement";
/// The database holding places.
pub const DB_PLACES: &str = "places";
/// The database holding the paired group chat.
pub const DB_CAMPFIRE: &str = "campfire";

/// Where a circle's ActivityPub actor is minted, the join link and the public host. Owner-held:
/// read from the environment at startup, never written in code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Links {
    /// `https://circles.mukoko.com/c` in production: no trailing slash.
    pub actor_base: String,
    /// The join link of a circle, with `{id}` and `{slug}` placeholders.
    pub join_template: String,
    /// The host a handle's WebFinger address is on (`circles.mukoko.com`).
    pub host: String,
}

impl Links {
    pub fn actor_uri(&self, slug: &str) -> String {
        format!("{}/{}", self.actor_base, slug)
    }

    pub fn join_url(&self, id: &str, slug: &str) -> String {
        self.join_template
            .replace("{id}", id)
            .replace("{slug}", slug)
    }
}
