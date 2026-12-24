//! Reactions and comments: the documents a person writes on a post.

use serde_json::{json, Value};

use crate::circle::wire::date;
use crate::SCHEMA_VERSION;

/// One refusal: the status and its words.
pub type Refused = (u16, String);

fn refused(status: u16, detail: &str) -> Refused {
    (status, detail.to_string())
}

/// The Schema.org type of a reaction: a like is a `LikeAction`, every other key a `ReactAction`.
pub fn reaction_type(key: &str) -> &'static str {
    if key == "like" {
        "LikeAction"
    } else {
        "ReactAction"
    }
}

/// A person's first reaction to a post.
pub fn new_reaction(
    id: &str,
    post_id: &str,
    circle_id: &str,
    person: &str,
    key: &str,
    at: u64,
) -> Value {
    json!({
        "_id": id,
        "_schemaVersion": SCHEMA_VERSION,
        "schemaOrgType": reaction_type(key),
        "postId": post_id,
        "circleId": circle_id,
        "reactorPersonId": person,
        "reactorEntityId": person,
        "reactionKey": key,
        "createdAt": date(at),
        "updatedAt": date(at),
    })
}

/// The update that changes the key of a reaction that exists.
pub fn reaction_update(key: &str, at: u64) -> Value {
    json!({"$set": {
        "reactionKey": key,
        "schemaOrgType": reaction_type(key),
        "updatedAt": date(at),
    }})
}

/// The depth a reply takes under `parent` (a comment read back from the store): replies go one
/// level deep, so a reply to a reply is refused.
pub fn reply_depth(parent: &Value) -> Result<i64, Refused> {
    let depth = parent
        .get("threadDepth")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if depth >= 1 {
        return Err(refused(422, "Reply to the first comment in the thread"));
    }
    Ok(1)
}

/// The filter that finds the comment a reply answers: it must be on this post and published.
pub fn parent_query(parent_id: &str, post_id: &str) -> Value {
    json!({"_id": parent_id, "postId": post_id, "moderationStatus": "approved"})
}

/// A comment on a published post. `parent` is the id as the body sent it (an empty string is
/// stored as sent).
#[allow(clippy::too_many_arguments)]
pub fn new_comment(
    id: &str,
    post_id: &str,
    circle_id: &str,
    person: &str,
    text: &str,
    parent: Option<&str>,
    depth: i64,
    at: u64,
) -> Value {
    json!({
        "_id": id,
        "_schemaVersion": SCHEMA_VERSION,
        "schemaOrgType": "Comment",
        "postId": post_id,
        "circleId": circle_id,
        "commenterPersonId": person,
        "commenterEntityId": person,
        "text": text,
        "parentCommentId": parent,
        "threadDepth": depth,
        "moderationStatus": "approved",
        "isActive": true,
        "datePublished": date(at),
        "editedAt": Value::Null,
        "createdAt": date(at),
        "updatedAt": date(at),
    })
}

/// The update that takes a comment down. `reason` is the author's own word
/// (`deleted_by_author`) or the staff member's, trimmed.
pub fn removal_update(reason: Option<&str>, actor: &str, at: u64) -> Value {
    json!({"$set": {
        "moderationStatus": "removed",
        "isActive": false,
        "updatedAt": date(at),
        "moderationDecision": {
            "action": "remove",
            "reason": reason,
            "actorPersonId": actor,
            "decidedAt": date(at),
        },
    }})
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_like_is_a_like_action_and_the_rest_react() {
        assert_eq!(reaction_type("like"), "LikeAction");
        assert_eq!(reaction_type("love"), "ReactAction");
        let r = new_reaction("r", "p", "c", "u", "love", 5);
        assert_eq!(r["reactorEntityId"], "u");
        assert_eq!(r["createdAt"], date(5));
    }

    #[test]
    fn replies_go_one_level_deep() {
        assert_eq!(reply_depth(&json!({"threadDepth": 0})), Ok(1));
        assert_eq!(reply_depth(&json!({})), Ok(1));
        let e = reply_depth(&json!({"threadDepth": 1})).unwrap_err();
        assert_eq!(e.0, 422);
    }

    #[test]
    fn a_new_comment_is_published_and_active() {
        let c = new_comment("c", "p", "k", "u", "hi", None, 0, 9);
        assert_eq!(c["moderationStatus"], "approved");
        assert_eq!(c["isActive"], true);
        assert_eq!(c["parentCommentId"], Value::Null);
        assert_eq!(c["editedAt"], Value::Null);
    }

    #[test]
    fn a_removal_names_who_took_the_comment_down() {
        let u = removal_update(Some("deleted_by_author"), "u", 3);
        assert_eq!(u["$set"]["moderationStatus"], "removed");
        assert_eq!(u["$set"]["isActive"], false);
        assert_eq!(u["$set"]["moderationDecision"]["actorPersonId"], "u");
        assert_eq!(
            removal_update(None, "u", 3)["$set"]["moderationDecision"]["reason"],
            Value::Null
        );
    }
}
