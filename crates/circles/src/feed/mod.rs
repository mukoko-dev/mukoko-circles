//! The person routes of Circles, second half (`circles-b`): bans, roles and ownership, the post
//! stream, moderation, reactions, comments, a circle's events and calendars and its paired chat.
//!
//! Everything here is pure, like [`crate::circle`]: it validates bodies the way the pydantic
//! models did, decides who may read a post, and builds the documents and MongoDB filters and updates
//! the routes run. The caller owns the I/O. The shared vocabulary (roles, `Access`, the moderation
//! table) is the crate root; timestamps are [`crate::circle::wire`].

pub mod body;
pub mod comment;
pub mod post;
pub mod role;

/// The collections the routes of this half name. The comments and reactions of a post live in
/// `postComments` and `postReactions`; the
/// `COLL_COMMENTS` and `COLL_REACTIONS` constants in the crate root name collections that do
/// not exist.
pub const COLL_POST_COMMENTS: &str = "postComments";
pub const COLL_POST_REACTIONS: &str = "postReactions";

/// The database holding events and calendars (`events.events`, `events.calendars`).
pub const DB_EVENTS: &str = "events";
/// The database holding the Ubuntu contributions a public post records.
pub const DB_UBUNTU: &str = "ubuntu";
