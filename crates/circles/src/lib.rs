//! The shared groundwork of Circles: the vocabulary and the pure rules every circles route
//! (person routes, operator routes, the paired Campfire chat, events that name a circle) reads.
//!
//! Nothing here touches a database or HTTP: a circle, a membership and a caller's place in it are
//! plain values, and every decision (may this caller read, who ranks above whom, may a post move
//! from this moderation state to that one) is a function over them. The routes and the MongoDB
//! store build on this module; they never restate a rule.
//!
//! The API is the only writer of the `circles` database. Stored field names are camelCase (the
//! schema is v3.1) and are the `FIELD_*` and collection constants below, so a store and a test
//! name them one way.
//!
//! - [`circle`]: discovery, a circle's create, read, edit and archive, and membership.
//! - [`feed`]: posts, comments, reactions, moderation, and changes of role and owner.
//! - [`chat`]: the Campfire conversation the circle sits around.

pub mod chat;
pub mod circle;
pub mod feed;

// The README's examples run as tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

/// `_schemaVersion` on every document this API writes.
pub const SCHEMA_VERSION: &str = "v3.1";

/// The MongoDB database and its collections.
pub const DATABASE: &str = "circles";
pub const COLL_CIRCLES: &str = "circles";
pub const COLL_MEMBERSHIPS: &str = "memberships";
pub const COLL_POSTS: &str = "posts";
pub const COLL_COMMENTS: &str = "comments";
pub const COLL_REACTIONS: &str = "reactions";
pub const COLL_MEMBERSHIP_HISTORY: &str = "membershipHistory";

/// Circle types, as stored.
pub const CIRCLE_TYPES: [&str; 4] = ["public", "private", "secret", "broadcast"];
/// Circles anyone may find and read (their public posts).
pub const OPEN_TYPES: [&str; 2] = ["public", "broadcast"];
/// Circles that appear in listings: secret ones never do.
pub const DISCOVERABLE_TYPES: [&str; 3] = ["public", "private", "broadcast"];

/// Roles a circle assigns, lowest rank first. `owner` is never assigned: it is set at creation and
/// moves only by a transfer of ownership.
pub const ROLES: [&str; 5] = ["guest", "member", "moderator", "admin", "owner"];
pub const STAFF_ROLES: [&str; 3] = ["owner", "admin", "moderator"];
pub const ASSIGNABLE_ROLES: [&str; 4] = ["admin", "moderator", "member", "guest"];

/// Whether new posts wait for staff (`all`) or go straight up (`off`).
pub const POST_APPROVAL: [&str; 2] = ["off", "all"];
pub const POST_VISIBILITY: [&str; 3] = ["public", "circle_members", "circle_admins_only"];
pub const POST_TYPES: [&str; 9] = [
    "discussion",
    "question",
    "announcement",
    "media",
    "poll",
    "link",
    "event_share",
    "place_share",
    "listing_share",
];
pub const REACTION_KEYS: [&str; 6] = [
    "like",
    "love",
    "celebrate",
    "support",
    "insightful",
    "curious",
];

/// A reported (`flagged`) post stays up until staff decide: both count as published, for readers
/// and for `postCount`.
pub const PUBLISHED: [&str; 2] = ["approved", "flagged"];

/// Slugs a circle cannot take: they are discovery routes.
pub const RESERVED_SLUGS: [&str; 1] = ["categories"];

/// `{ _id, ... }` ids a body names are 1 to 128 characters.
pub const MAX_ID_LEN: usize = 128;

/// The weight one circle contribution carries toward a person's Ubuntu score.
pub const UBUNTU_CONTRIBUTION_WEIGHT: f64 = 1.0;

/// The rank of a role: `guest` 0 up to `owner` 4. `None` for a word that is not a role.
pub fn role_rank(role: &str) -> Option<i32> {
    ROLES.iter().position(|r| *r == role).map(|i| i as i32)
}

pub fn is_staff_role(role: &str) -> bool {
    STAFF_ROLES.contains(&role)
}

pub fn is_open_type(circle_type: &str) -> bool {
    OPEN_TYPES.contains(&circle_type)
}

pub fn is_discoverable_type(circle_type: &str) -> bool {
    DISCOVERABLE_TYPES.contains(&circle_type)
}

/// A slug is 1 to 64 characters of lower-case letters, digits and hyphens, starting and ending
/// with a letter or digit, and not a reserved word.
pub fn valid_slug(slug: &str) -> bool {
    let b = slug.as_bytes();
    if b.is_empty() || b.len() > 64 || RESERVED_SLUGS.contains(&slug) {
        return false;
    }
    let edge = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    b.iter().all(|&c| edge(c) || c == b'-') && edge(b[0]) && edge(b[b.len() - 1])
}

/// The post approval policy of a circle, from its stored `moderationPolicy.postApproval`; anything
/// that is not a known value is `off`.
pub fn post_approval(stored: Option<&str>) -> &'static str {
    match stored {
        Some("all") => "all",
        _ => "off",
    }
}

/// The circle type of a stored document: a missing or unknown type reads as `public`.
pub fn circle_type_or_public(stored: Option<&str>) -> &str {
    stored
        .filter(|t| CIRCLE_TYPES.contains(t))
        .unwrap_or("public")
}

/// What a post moderation action does: the states it may start from and the state it lands in.
/// `flag` is a member's report; the rest are staff decisions.
pub fn moderation_rule(action: &str) -> Option<(&'static [&'static str], &'static str)> {
    match action {
        "approve" => Some((&["pending", "flagged"], "approved")),
        "reject" => Some((&["pending"], "rejected")),
        "remove" => Some((&["pending", "approved", "flagged"], "removed")),
        "restore" => Some((&["removed", "rejected"], "approved")),
        "flag" => Some((&["approved"], "flagged")),
        _ => None,
    }
}

/// Actions that must carry a reason.
pub fn reason_required(action: &str) -> bool {
    matches!(action, "reject" | "remove")
}

/// Why a moderation action cannot be taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModerationError {
    /// Not one of `approve`, `reject`, `remove`, `restore`, `flag`.
    UnknownAction,
    /// `reject` and `remove` need a reason.
    ReasonRequired,
    /// The post is not in a state this action starts from.
    WrongState,
}

/// The state a post lands in when `action` is applied to a post in `from`, or why it cannot be.
pub fn moderate(
    action: &str,
    from: &str,
    reason: Option<&str>,
) -> Result<&'static str, ModerationError> {
    let (starts, lands) = moderation_rule(action).ok_or(ModerationError::UnknownAction)?;
    if reason_required(action) && reason.map(str::trim).is_none_or(str::is_empty) {
        return Err(ModerationError::ReasonRequired);
    }
    if !starts.contains(&from) {
        return Err(ModerationError::WrongState);
    }
    Ok(lands)
}

/// Whether a moderation state counts toward `postCount` and is shown to readers.
pub fn is_published(state: &str) -> bool {
    PUBLISHED.contains(&state)
}

/// One caller's place in one circle: the fields a decision needs, read from the circle, the
/// caller's membership row, and (for a circle an organisation owns) the caller's role there.
///
/// A founder or admin of the organisation that owns the circle (`org_role`) acts with the circle
/// owner's rank whether or not they hold a membership: they edit, post (in a broadcast circle
/// too), announce, moderate and archive. Only the circle's owner person transfers ownership.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    pub circle_id: String,
    /// `public`, `private`, `secret` or `broadcast`.
    pub circle_type: String,
    /// The caller's `membershipStatus` (`active`, `invited`, `requested`, `banned`, `left`, ...).
    pub membership_status: Option<String>,
    pub membership_role: Option<String>,
    /// `founder` or `admin` of the owning organisation, when there is one and the caller holds it.
    pub org_role: Option<String>,
}

impl Access {
    fn active(&self) -> bool {
        self.membership_status.as_deref() == Some("active")
    }

    pub fn is_org_manager(&self) -> bool {
        self.org_role.is_some()
    }

    /// The circle's owner person, by an active owner membership.
    pub fn is_owner(&self) -> bool {
        self.active() && self.membership_role.as_deref() == Some("owner")
    }

    pub fn is_member(&self) -> bool {
        self.active() || self.is_org_manager()
    }

    pub fn is_staff(&self) -> bool {
        self.is_org_manager()
            || (self.is_member() && self.membership_role.as_deref().is_some_and(is_staff_role))
    }

    /// The caller's rank: the owner's for an organisation manager, their role's for an active
    /// member, and -1 for anyone else.
    pub fn rank(&self) -> i32 {
        if self.is_org_manager() {
            return 4;
        }
        if !self.active() {
            return -1;
        }
        self.membership_role
            .as_deref()
            .and_then(role_rank)
            .unwrap_or(-1)
    }

    /// May the caller read the circle's content (posts, events, calendars)?
    pub fn can_read(&self) -> bool {
        self.is_member() || is_open_type(&self.circle_type)
    }

    /// The post visibilities this caller may read.
    pub fn readable_visibilities(&self) -> Vec<&'static str> {
        if self.is_staff() {
            POST_VISIBILITY.to_vec()
        } else if self.is_member() {
            vec!["public", "circle_members"]
        } else {
            vec!["public"]
        }
    }

    /// A secret circle does not exist to anyone but its members, the people invited to it and
    /// the owning organisation's managers: to the rest it is a 404, so its existence does not
    /// leak.
    pub fn hidden_from_caller(&self) -> bool {
        self.circle_type == "secret"
            && !matches!(
                self.membership_status.as_deref(),
                Some("active") | Some("invited")
            )
            && !self.is_org_manager()
    }

    /// May the caller read? (The route answers 403 when not.)
    pub fn require_read(&self) -> Result<(), Denied> {
        self.can_read()
            .then_some(())
            .ok_or(Denied::ContentForMembers)
    }

    pub fn require_member(&self) -> Result<(), Denied> {
        self.is_member().then_some(()).ok_or(Denied::NotAMember)
    }

    pub fn require_staff(&self) -> Result<(), Denied> {
        self.is_staff().then_some(()).ok_or(Denied::StaffOnly)
    }

    /// The caller's rank must reach `minimum` (a role name).
    pub fn require_rank(&self, minimum: &str) -> Result<(), Denied> {
        match role_rank(minimum) {
            Some(r) if self.rank() >= r => Ok(()),
            _ => Err(Denied::RankBelow(minimum.to_owned())),
        }
    }
}

/// A refusal a route answers with 403 and the words it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Denied {
    ContentForMembers,
    NotAMember,
    StaffOnly,
    RankBelow(String),
}

impl Denied {
    pub fn detail(&self) -> String {
        match self {
            Denied::ContentForMembers => "This circle's content is for its members".into(),
            Denied::NotAMember => "You are not a member of this circle".into(),
            Denied::StaffOnly => {
                "Only the circle's owner, admins and moderators can do this".into()
            }
            Denied::RankBelow(r) => format!("Only a circle {r} or above can do this"),
        }
    }
}

/// The organisation that owns a circle, when one does: `ownerEntityId` names an entity rather than
/// the owner's own person id. `None` for a person-owned circle.
pub fn owning_org_id<'a>(
    owner_entity_id: Option<&'a str>,
    owner_person_id: Option<&str>,
) -> Option<&'a str> {
    owner_entity_id
        .filter(|e| !e.is_empty())
        .filter(|e| Some(*e) != owner_person_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access(t: &str, status: Option<&str>, role: Option<&str>, org: Option<&str>) -> Access {
        Access {
            circle_id: "c1".into(),
            circle_type: t.into(),
            membership_status: status.map(Into::into),
            membership_role: role.map(Into::into),
            org_role: org.map(Into::into),
        }
    }

    #[test]
    fn ranks_run_guest_to_owner_and_unknown_words_have_none() {
        assert_eq!(role_rank("guest"), Some(0));
        assert_eq!(role_rank("owner"), Some(4));
        assert_eq!(role_rank("overlord"), None);
    }

    #[test]
    fn slugs_are_lowercase_words_and_not_reserved() {
        assert!(valid_slug("harare-runners"));
        assert!(valid_slug("a"));
        assert!(!valid_slug(""));
        assert!(!valid_slug("-lead"));
        assert!(!valid_slug("trail-"));
        assert!(!valid_slug("Upper"));
        assert!(!valid_slug("categories"));
        assert!(!valid_slug(&"a".repeat(65)));
        assert!(valid_slug(&"a".repeat(64)));
    }

    #[test]
    fn moderation_follows_the_table() {
        assert_eq!(moderate("approve", "pending", None), Ok("approved"));
        assert_eq!(moderate("approve", "flagged", None), Ok("approved"));
        assert_eq!(
            moderate("approve", "removed", None),
            Err(ModerationError::WrongState)
        );
        assert_eq!(
            moderate("reject", "pending", None),
            Err(ModerationError::ReasonRequired)
        );
        assert_eq!(
            moderate("remove", "approved", Some("  ")),
            Err(ModerationError::ReasonRequired)
        );
        assert_eq!(moderate("remove", "approved", Some("spam")), Ok("removed"));
        assert_eq!(moderate("restore", "rejected", None), Ok("approved"));
        assert_eq!(moderate("flag", "approved", None), Ok("flagged"));
        assert_eq!(
            moderate("flag", "pending", None),
            Err(ModerationError::WrongState)
        );
        assert_eq!(
            moderate("delete", "approved", None),
            Err(ModerationError::UnknownAction)
        );
    }

    #[test]
    fn a_flagged_post_still_counts_as_published() {
        assert!(is_published("approved") && is_published("flagged"));
        assert!(!is_published("pending") && !is_published("removed"));
    }

    #[test]
    fn a_stranger_reads_only_open_circles_and_only_public_posts() {
        let open = access("public", None, None, None);
        assert!(open.can_read());
        assert_eq!(open.readable_visibilities(), vec!["public"]);
        assert!(access("broadcast", None, None, None).can_read());
        let private = access("private", None, None, None);
        assert!(!private.can_read());
        assert_eq!(private.require_read(), Err(Denied::ContentForMembers));
    }

    #[test]
    fn a_member_reads_their_circle_and_staff_read_everything() {
        let member = access("private", Some("active"), Some("member"), None);
        assert!(member.can_read() && !member.is_staff());
        assert_eq!(
            member.readable_visibilities(),
            vec!["public", "circle_members"]
        );
        let moderator = access("private", Some("active"), Some("moderator"), None);
        assert!(moderator.is_staff());
        assert_eq!(moderator.readable_visibilities().len(), 3);
        assert_eq!(member.require_staff(), Err(Denied::StaffOnly));
    }

    #[test]
    fn a_banned_or_invited_person_is_not_a_member() {
        for status in ["banned", "invited", "requested", "left"] {
            let a = access("public", Some(status), Some("admin"), None);
            assert!(!a.is_member() && !a.is_staff(), "{status}");
            assert_eq!(a.rank(), -1, "{status}");
        }
    }

    #[test]
    fn an_organisation_manager_acts_as_owner_without_a_membership() {
        let a = access("broadcast", None, None, Some("founder"));
        assert!(a.is_member() && a.is_staff() && !a.is_owner());
        assert_eq!(a.rank(), 4);
        assert_eq!(a.require_rank("admin"), Ok(()));
    }

    #[test]
    fn rank_gates_by_role_name() {
        let admin = access("public", Some("active"), Some("admin"), None);
        assert_eq!(admin.require_rank("moderator"), Ok(()));
        assert_eq!(
            admin.require_rank("owner"),
            Err(Denied::RankBelow("owner".into()))
        );
        assert_eq!(
            Denied::RankBelow("owner".into()).detail(),
            "Only a circle owner or above can do this"
        );
        assert!(admin.require_rank("nonsense").is_err());
    }

    #[test]
    fn a_secret_circle_is_hidden_from_everyone_but_its_people() {
        assert!(access("secret", None, None, None).hidden_from_caller());
        assert!(access("secret", Some("banned"), Some("member"), None).hidden_from_caller());
        assert!(!access("secret", Some("invited"), None, None).hidden_from_caller());
        assert!(!access("secret", Some("active"), Some("member"), None).hidden_from_caller());
        assert!(!access("secret", None, None, Some("admin")).hidden_from_caller());
        assert!(!access("private", None, None, None).hidden_from_caller());
    }

    #[test]
    fn an_org_owns_a_circle_only_when_the_entity_is_not_the_owner_person() {
        assert_eq!(owning_org_id(Some("org1"), Some("p1")), Some("org1"));
        assert_eq!(owning_org_id(Some("p1"), Some("p1")), None);
        assert_eq!(owning_org_id(None, Some("p1")), None);
        assert_eq!(owning_org_id(Some(""), Some("p1")), None);
    }

    #[test]
    fn unknown_types_and_policies_fall_back_as_the_python_does() {
        assert_eq!(circle_type_or_public(Some("weird")), "public");
        assert_eq!(circle_type_or_public(None), "public");
        assert_eq!(circle_type_or_public(Some("secret")), "secret");
        assert_eq!(post_approval(Some("all")), "all");
        assert_eq!(post_approval(Some("some")), "off");
        assert_eq!(post_approval(None), "off");
    }
}
