//! Posts: who may read one, the stream and moderation-queue filters, a new post, an edit and a
//! moderation decision.

use serde_json::{json, Value};

use super::body::{PostCreate, PostUpdate};
use super::comment::Refused;
use crate::circle::body::clean;
use crate::circle::wire::date;
use crate::{
    is_open_type, is_published, moderation_rule, reason_required, Access, PUBLISHED,
    SCHEMA_VERSION, UBUNTU_CONTRIBUTION_WEIGHT,
};

fn refused(status: u16, detail: impl Into<String>) -> Refused {
    (status, detail.into())
}

/// Whether new posts wait for staff (`all`) or go straight up (`off`): the circle's
/// `moderationPolicy.postApproval`; anything else is `off`.
pub fn post_approval_of(circle: &Value) -> &'static str {
    let stored = circle
        .get("moderationPolicy")
        .and_then(|p| p.get("postApproval"))
        .and_then(Value::as_str);
    match stored {
        Some("all") => "all",
        _ => "off",
    }
}

fn status_of(post: &Value) -> Option<&str> {
    post.get("moderationStatus").and_then(Value::as_str)
}

fn author_of(post: &Value) -> Option<&str> {
    post.get("authorPersonId").and_then(Value::as_str)
}

/// May the caller read this post? The circle's content first, then the post's visibility, then its
/// state: a published post is for every reader, staff read every state, and an author reads their
/// own post while it waits.
pub fn can_read_post(access: &Access, post: &Value, person: Option<&str>) -> bool {
    if !access.can_read() {
        return false;
    }
    let visibility = post
        .get("visibility")
        .and_then(Value::as_str)
        .unwrap_or("circle_members");
    if !access.readable_visibilities().contains(&visibility) {
        return false;
    }
    let status = status_of(post);
    if status.is_some_and(is_published) {
        return true;
    }
    if access.is_staff() {
        return true;
    }
    status == Some("pending") && author_of(post) == person
}

/// The moderation reason is for circle staff and the post's author only, and who acted is for staff
/// only: on a reported post that is the member who reported it.
pub fn hide_moderation(post: &mut Value, staff: bool, person: Option<&str>) {
    if staff {
        return;
    }
    let author = author_of(post).is_some_and(|a| Some(a) == person);
    let Some(o) = post.as_object_mut() else {
        return;
    };
    if !author {
        o.remove("moderationDecision");
    } else if let Some(d) = o
        .get_mut("moderationDecision")
        .and_then(Value::as_object_mut)
    {
        d.remove("actorPersonId");
    }
}

/// [`hide_moderation`] for a reader whose access to the circle is known.
pub fn staff_view(mut post: Value, access: &Access, person: Option<&str>) -> Value {
    hide_moderation(&mut post, access.is_staff(), person);
    post
}

/// The order of the stream: pinned first, then newest.
pub const STREAM_SORT: [(&str, i32); 2] = [("isPinned", -1), ("datePublished", -1)];

/// The circle's stream: published posts the caller may read; a member also sees their own posts
/// that wait for approval.
pub fn stream_query(circle_id: &str, access: &Access, person: Option<&str>) -> Value {
    let visible = json!({
        "circleId": circle_id,
        "moderationStatus": {"$in": PUBLISHED},
        "visibility": {"$in": access.readable_visibilities()},
    });
    if access.is_member() {
        return json!({"$or": [visible, {
            "circleId": circle_id,
            "moderationStatus": "pending",
            "authorPersonId": person,
        }]});
    }
    visible
}

/// Posts awaiting a decision: pending and flagged.
pub fn queue_query(circle_id: &str) -> Value {
    json!({"circleId": circle_id, "moderationStatus": {"$in": ["pending", "flagged"]}})
}

/// A post that has been written, and whether it waits for approval.
pub struct NewPost {
    pub doc: Value,
    pub held: bool,
}

/// Builds a post for `person` in the circle `access` describes (`insert_post`). Refuses an empty
/// post, a public post in a private or secret circle and a staff-only post by anyone but staff.
pub fn new_post(
    circle: &Value,
    access: &Access,
    body: &PostCreate,
    person: &str,
    id: &str,
    at: u64,
) -> Result<NewPost, Refused> {
    let headline = body.headline.as_deref().and_then(clean);
    let article = body.article_body.as_deref().and_then(clean);
    if headline.is_none() && article.is_none() {
        return Err(refused(422, "Write something before posting"));
    }
    let open = is_open_type(&access.circle_type);
    let visibility = body
        .visibility
        .clone()
        .unwrap_or_else(|| if open { "public" } else { "circle_members" }.to_string());
    if visibility == "public" && !open {
        return Err(refused(
            422,
            "A post in a private or secret circle cannot be public",
        ));
    }
    if visibility == "circle_admins_only" && !access.is_staff() {
        return Err(refused(403, "Only staff post to staff"));
    }
    let held = post_approval_of(circle) == "all" && !access.is_staff();
    let doc = json!({
        "_id": id,
        "_schemaVersion": SCHEMA_VERSION,
        "circleId": access.circle_id,
        "authorPersonId": person,
        "authorEntityId": person,
        "schemaOrgType": if body.post_type == "question" { "Question" } else { "SocialMediaPosting" },
        "postType": body.post_type,
        "headline": headline,
        "articleBody": article,
        "tags": body.tags.clone().unwrap_or_default(),
        "visibility": visibility,
        "inLanguage": body.in_language,
        "linkedEntityId": body.linked_entity_id,
        "linkedReferenceType": body.linked_reference_type,
        "moderationStatus": if held { "pending" } else { "approved" },
        // When the post was first published: set once, so a re-approved edit is never counted as a
        // new post.
        "firstPublishedAt": if held { Value::Null } else { date(at) },
        "isPinned": false,
        "commentCount": 0,
        "reactionCount": 0,
        "viewCount": 0,
        "datePublished": date(at),
        "editedAt": Value::Null,
        "createdAt": date(at),
        "updatedAt": date(at),
    });
    Ok(NewPost { doc, held })
}

/// An edit that is decided: the state the post must still be in, the fields to set, and whether it
/// goes back for approval.
pub struct EditPlan {
    pub before: Option<String>,
    pub set: Value,
    pub resubmit: bool,
}

/// The author edits their post. In a circle that approves posts, a non-staff edit of a published
/// post goes back for approval.
pub fn edit_plan(
    circle: &Value,
    access: &Access,
    post: &Value,
    person: &str,
    body: &PostUpdate,
    at: u64,
) -> Result<EditPlan, Refused> {
    if author_of(post) != Some(person) {
        return Err(refused(403, "Only the author edits a post"));
    }
    // A post is a voice in the circle. They may still take it down.
    if access.membership_status.as_deref() == Some("banned") {
        return Err(refused(403, "You have been banned from this circle"));
    }
    let status = status_of(post);
    if !matches!(status, Some("approved" | "flagged" | "pending")) {
        return Err(refused(409, "This post can no longer be edited"));
    }
    if body.is_empty() {
        return Err(refused(400, "No fields to update"));
    }
    let mut set = json!({"editedAt": date(at), "updatedAt": date(at)});
    if let Some(h) = &body.headline {
        set["headline"] = json!(clean(h));
    }
    if let Some(a) = &body.article_body {
        set["articleBody"] = json!(clean(a));
    }
    if let Some(t) = &body.tags {
        set["tags"] = json!(t);
    }
    let resubmit =
        post_approval_of(circle) == "all" && !access.is_staff() && status.is_some_and(is_published);
    if resubmit {
        set["moderationStatus"] = json!("pending");
        set["isPinned"] = json!(false);
    }
    Ok(EditPlan {
        before: status.map(str::to_string),
        set,
        resubmit,
    })
}

/// Only a published (approved) post can be pinned.
pub fn pin_check(post: &Value, pinned: bool) -> Result<(), Refused> {
    if pinned && status_of(post) != Some("approved") {
        return Err(refused(409, "Only a published post can be pinned"));
    }
    Ok(())
}

/// A moderation decision, planned: the compare-and-set on the post's state and what follows it.
pub struct ModPlan {
    pub before: Option<String>,
    pub to_state: &'static str,
    pub set: Value,
    /// The change to the circle's `postCount`: a post counts while it is published.
    pub count_delta: i64,
    /// The event name suffix (`circles.post.<event>`).
    pub event: &'static str,
    /// The post is approved from a state that was not published: a contribution to record.
    pub newly_approved: bool,
    /// The post is published for the first time (it carries `firstPublishedAt: null`).
    pub first_publication: bool,
}

/// Plans `action` on `post` by `actor`. Unknown action and a missing reason are 422, a post in the
/// wrong state is 409 (the words, "cannot be {action}d", are the Python's).
pub fn moderation_plan(
    post: &Value,
    action: &str,
    actor: Option<&str>,
    reason: Option<&str>,
    at: u64,
) -> Result<ModPlan, Refused> {
    let Some((from_states, to_state)) = moderation_rule(action) else {
        return Err(refused(
            422,
            format!("Unknown moderation action '{action}'"),
        ));
    };
    let trimmed = reason.map(str::trim).filter(|r| !r.is_empty());
    if reason_required(action) && trimmed.is_none() {
        return Err(refused(422, format!("Say why when you {action} a post")));
    }
    let before = status_of(post);
    if !before.is_some_and(|b| from_states.contains(&b)) {
        return Err(refused(
            409,
            format!(
                "This post is {}; it cannot be {action}d from there",
                before.unwrap_or("None")
            ),
        ));
    }
    let mut set = json!({
        "moderationStatus": to_state,
        "moderationDecision": {
            "action": action,
            "reason": trimmed,
            "actorPersonId": actor,
            "decidedAt": date(at),
        },
        "updatedAt": date(at),
    });
    if to_state != "approved" {
        set["isPinned"] = json!(false);
    }
    let was_published = before.is_some_and(is_published);
    let now_published = is_published(to_state);
    let event = match action {
        "approve" => "approved",
        "reject" => "rejected",
        "remove" => "removed",
        "restore" => "restored",
        _ => "flagged",
    };
    let first_publication =
        now_published && !was_published && post.get("firstPublishedAt").is_some_and(Value::is_null);
    Ok(ModPlan {
        before: before.map(str::to_string),
        to_state,
        set,
        count_delta: i64::from(now_published) - i64::from(was_published),
        event,
        newly_approved: to_state == "approved" && !was_published,
        first_publication,
    })
}

/// The Ubuntu contribution a post published in a public or broadcast circle is: a cultural
/// contribution, ids and measures only. Private and secret circle activity is never recorded
/// (`None`), and neither is a post that is not approved.
pub fn contribution_doc(circle: &Value, post: &Value, id: &str, now_ms: u64) -> Option<Value> {
    let open = circle
        .get("circleType")
        .and_then(Value::as_str)
        .is_some_and(is_open_type);
    if !open || status_of(post) != Some("approved") {
        return None;
    }
    let author = author_of(post)?;
    let entity = post
        .get("authorEntityId")
        .and_then(Value::as_str)
        .filter(|e| !e.is_empty())
        .unwrap_or(author);
    let occurred = match post.get("datePublished") {
        Some(d) if !d.is_null() => d.clone(),
        _ => date(now_ms),
    };
    Some(json!({
        "_id": id,
        "_schemaVersion": SCHEMA_VERSION,
        "contributorPersonId": author,
        "contributorEntityId": entity,
        "contributionType": "circle_post",
        "sourceDomain": "circles",
        "sourceRecordId": post.get("_id").cloned().unwrap_or(Value::Null),
        "category": "cultural",
        "weight": UBUNTU_CONTRIBUTION_WEIGHT,
        "occurredAt": occurred,
        "verificationStatus": "unverified",
        "createdAt": date(now_ms),
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn access(kind: &str, status: Option<&str>, role: Option<&str>) -> Access {
        Access {
            circle_id: "c1".into(),
            circle_type: kind.into(),
            membership_status: status.map(Into::into),
            membership_role: role.map(Into::into),
            org_role: None,
        }
    }

    fn body(v: Value) -> PostCreate {
        super::super::body::parse_post_create(&v).unwrap()
    }

    #[test]
    fn a_published_post_is_for_readers_a_pending_one_for_staff_and_its_author() {
        let stranger = access("public", None, None);
        let member = access("public", Some("active"), Some("member"));
        let mod_ = access("public", Some("active"), Some("moderator"));
        let published =
            json!({"visibility": "public", "moderationStatus": "approved", "authorPersonId": "a"});
        let flagged =
            json!({"visibility": "public", "moderationStatus": "flagged", "authorPersonId": "a"});
        let pending =
            json!({"visibility": "public", "moderationStatus": "pending", "authorPersonId": "a"});
        let removed =
            json!({"visibility": "public", "moderationStatus": "removed", "authorPersonId": "a"});
        assert!(can_read_post(&stranger, &published, None));
        assert!(can_read_post(&stranger, &flagged, None));
        assert!(!can_read_post(&stranger, &pending, None));
        assert!(!can_read_post(&member, &pending, Some("b")));
        assert!(can_read_post(&member, &pending, Some("a")));
        assert!(can_read_post(&mod_, &pending, Some("b")));
        assert!(can_read_post(&mod_, &removed, Some("b")));
        assert!(!can_read_post(&member, &removed, Some("a")));
    }

    #[test]
    fn visibility_gates_a_post_and_a_closed_circle_gates_everything() {
        let member = access("private", Some("active"), Some("member"));
        let staff_only =
            json!({"visibility": "circle_admins_only", "moderationStatus": "approved"});
        let members = json!({"visibility": "circle_members", "moderationStatus": "approved"});
        assert!(!can_read_post(&member, &staff_only, Some("x")));
        assert!(can_read_post(&member, &members, Some("x")));
        let outsider = access("private", None, None);
        assert!(!can_read_post(&outsider, &members, None));
        // A post with no visibility reads as circle_members.
        assert!(can_read_post(
            &member,
            &json!({"moderationStatus": "approved"}),
            None
        ));
    }

    #[test]
    fn the_moderation_reason_is_for_staff_and_the_author() {
        let post = json!({"authorPersonId": "a",
            "moderationDecision": {"reason": "spam", "actorPersonId": "r"}});
        let member = access("public", Some("active"), Some("member"));
        assert!(staff_view(post.clone(), &member, Some("b"))
            .get("moderationDecision")
            .is_none());
        // The author reads why, never who: on a report that is the person who reported it.
        assert_eq!(
            staff_view(post.clone(), &member, Some("a"))["moderationDecision"],
            json!({"reason": "spam"})
        );
        let admin = access("public", Some("active"), Some("admin"));
        assert_eq!(
            staff_view(post, &admin, Some("b"))["moderationDecision"]["actorPersonId"],
            "r"
        );
        // A post with no author is nobody's own.
        let orphan = json!({"moderationDecision": {"reason": "spam"}});
        assert!(staff_view(orphan, &member, None)
            .get("moderationDecision")
            .is_none());
    }

    #[test]
    fn the_stream_adds_a_members_own_pending_posts() {
        let q = stream_query("c1", &access("public", None, None), None);
        assert_eq!(q["visibility"]["$in"], json!(["public"]));
        let m = stream_query(
            "c1",
            &access("public", Some("active"), Some("member")),
            Some("u"),
        );
        assert_eq!(m["$or"][1]["moderationStatus"], "pending");
        assert_eq!(m["$or"][1]["authorPersonId"], "u");
    }

    #[test]
    fn a_new_post_needs_words_and_follows_the_circles_rules() {
        let circle = json!({"circleType": "public"});
        let member = access("public", Some("active"), Some("member"));
        let e = new_post(
            &circle,
            &member,
            &body(json!({"headline": "  "})),
            "u",
            "p1",
            5,
        );
        assert_eq!(e.err().unwrap().0, 422);
        let ok = new_post(
            &circle,
            &member,
            &body(json!({"headline": " Hi "})),
            "u",
            "p1",
            5,
        )
        .unwrap();
        assert_eq!(ok.doc["headline"], "Hi");
        assert_eq!(ok.doc["visibility"], "public");
        assert_eq!(ok.doc["moderationStatus"], "approved");
        assert_eq!(ok.doc["firstPublishedAt"], date(5));
        assert!(!ok.held);
        let private = access("private", Some("active"), Some("member"));
        let e = new_post(
            &circle,
            &private,
            &body(json!({"headline": "x", "visibility": "public"})),
            "u",
            "p",
            5,
        );
        assert_eq!(
            e.err().unwrap().1,
            "A post in a private or secret circle cannot be public"
        );
        let dflt = new_post(
            &circle,
            &private,
            &body(json!({"headline": "x"})),
            "u",
            "p",
            5,
        )
        .unwrap();
        assert_eq!(dflt.doc["visibility"], "circle_members");
        let e = new_post(
            &circle,
            &member,
            &body(json!({"headline": "x", "visibility": "circle_admins_only"})),
            "u",
            "p",
            5,
        );
        assert_eq!(e.err().unwrap().0, 403);
        let q = new_post(
            &circle,
            &member,
            &body(json!({"headline": "x", "post_type": "question"})),
            "u",
            "p",
            5,
        )
        .unwrap();
        assert_eq!(q.doc["schemaOrgType"], "Question");
    }

    #[test]
    fn a_circle_that_approves_holds_a_members_post_but_not_staffs() {
        let circle = json!({"moderationPolicy": {"postApproval": "all"}});
        let member = access("public", Some("active"), Some("member"));
        let held = new_post(
            &circle,
            &member,
            &body(json!({"headline": "x"})),
            "u",
            "p",
            5,
        )
        .unwrap();
        assert!(held.held);
        assert_eq!(held.doc["moderationStatus"], "pending");
        assert_eq!(held.doc["firstPublishedAt"], Value::Null);
        let admin = access("public", Some("active"), Some("admin"));
        assert!(
            !new_post(
                &circle,
                &admin,
                &body(json!({"headline": "x"})),
                "u",
                "p",
                5
            )
            .unwrap()
            .held
        );
        assert_eq!(
            post_approval_of(&json!({"moderationPolicy": {"postApproval": "weird"}})),
            "off"
        );
        assert_eq!(post_approval_of(&json!({})), "off");
    }

    #[test]
    fn an_edit_is_the_authors_and_a_published_edit_goes_back_for_approval() {
        let circle = json!({"moderationPolicy": {"postApproval": "all"}});
        let member = access("public", Some("active"), Some("member"));
        let post = json!({"authorPersonId": "u", "moderationStatus": "approved"});
        let upd = |v: Value| super::super::body::parse_post_update(&v).unwrap();
        assert_eq!(
            edit_plan(
                &circle,
                &member,
                &post,
                "x",
                &upd(json!({"headline": "n"})),
                9
            )
            .err()
            .unwrap()
            .0,
            403
        );
        assert_eq!(
            edit_plan(&circle, &member, &post, "u", &upd(json!({})), 9)
                .err()
                .unwrap()
                .0,
            400
        );
        let removed = json!({"authorPersonId": "u", "moderationStatus": "removed"});
        assert_eq!(
            edit_plan(
                &circle,
                &member,
                &removed,
                "u",
                &upd(json!({"headline": "n"})),
                9
            )
            .err()
            .unwrap()
            .0,
            409
        );
        let p = edit_plan(
            &circle,
            &member,
            &post,
            "u",
            &upd(json!({"headline": " n "})),
            9,
        )
        .unwrap();
        assert!(p.resubmit);
        assert_eq!(p.set["headline"], "n");
        assert_eq!(p.set["moderationStatus"], "pending");
        assert_eq!(p.set["isPinned"], false);
        let admin = access("public", Some("active"), Some("admin"));
        let a = edit_plan(&circle, &admin, &post, "u", &upd(json!({"tags": ["a"]})), 9).unwrap();
        assert!(!a.resubmit);
        assert!(a.set.get("moderationStatus").is_none());
    }

    #[test]
    fn a_public_post_is_a_cultural_contribution_and_a_private_one_never_is() {
        let post = json!({"_id": "p", "authorPersonId": "u", "moderationStatus": "approved", "datePublished": {"$date": 3}});
        let c = contribution_doc(&json!({"circleType": "public"}), &post, "k", 9).unwrap();
        assert_eq!(c["sourceRecordId"], "p");
        assert_eq!(c["contributorEntityId"], "u");
        assert_eq!(c["occurredAt"], date(3));
        assert_eq!(c["category"], "cultural");
        assert!(contribution_doc(&json!({"circleType": "private"}), &post, "k", 9).is_none());
        let pending = json!({"_id": "p", "authorPersonId": "u", "moderationStatus": "pending"});
        assert!(contribution_doc(&json!({"circleType": "broadcast"}), &pending, "k", 9).is_none());
    }

    #[test]
    fn only_a_published_post_is_pinned() {
        assert!(pin_check(&json!({"moderationStatus": "approved"}), true).is_ok());
        assert_eq!(
            pin_check(&json!({"moderationStatus": "flagged"}), true)
                .err()
                .unwrap()
                .0,
            409
        );
        assert!(pin_check(&json!({"moderationStatus": "removed"}), false).is_ok());
    }

    #[test]
    fn moderation_follows_the_table_and_counts_published_posts() {
        let pending = json!({"moderationStatus": "pending", "firstPublishedAt": null});
        let p = moderation_plan(&pending, "approve", Some("m"), None, 4).unwrap();
        assert_eq!(p.to_state, "approved");
        assert_eq!(p.count_delta, 1);
        assert!(p.newly_approved && p.first_publication);
        assert_eq!(p.event, "approved");
        assert!(p.set.get("isPinned").is_none());
        let live = json!({"moderationStatus": "approved", "firstPublishedAt": {"$date": 1}});
        let r = moderation_plan(&live, "remove", Some("m"), Some(" spam "), 4).unwrap();
        assert_eq!(r.count_delta, -1);
        assert_eq!(r.set["isPinned"], false);
        assert_eq!(r.set["moderationDecision"]["reason"], "spam");
        let f = moderation_plan(&live, "flag", Some("m"), Some("reported"), 4).unwrap();
        assert_eq!(f.count_delta, 0, "a flagged post still counts");
        let e = moderation_plan(&live, "reject", Some("m"), Some("x"), 4)
            .err()
            .unwrap();
        assert_eq!(
            (e.0, e.1.as_str()),
            (
                409,
                "This post is approved; it cannot be rejectd from there"
            )
        );
        assert_eq!(
            moderation_plan(&pending, "reject", None, Some("  "), 4)
                .err()
                .unwrap()
                .1,
            "Say why when you reject a post"
        );
        assert_eq!(
            moderation_plan(&pending, "delete", None, None, 4)
                .err()
                .unwrap()
                .0,
            422
        );
        // A post made before `firstPublishedAt` existed is never counted as new.
        let old = json!({"moderationStatus": "pending"});
        assert!(
            !moderation_plan(&old, "approve", None, None, 4)
                .unwrap()
                .first_publication
        );
    }
}
