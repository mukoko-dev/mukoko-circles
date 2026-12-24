//! What each route answers: the public shape of a circle and of a post, the caller's place in a
//! circle, and the small summaries the feed and the invitations carry.

use std::collections::HashMap;

use serde_json::{json, Map, Value};

use super::wire::{as_date, python_iso};
use super::Links;
use crate::Access;

fn str_of<'a>(doc: &'a Value, key: &str) -> Option<&'a str> {
    doc.get(key).and_then(Value::as_str)
}

fn iso(v: Option<&Value>) -> Value {
    match v {
        Some(d) => match as_date(d) {
            Some(ms) => Value::String(python_iso(ms, false)),
            None => d.clone(),
        },
        None => Value::Null,
    }
}

/// An ImageObject's https URL (`url` or `contentUrl`), or null.
pub fn image_url(image: Option<&Value>) -> Value {
    let url = match image {
        Some(Value::Object(m)) => m
            .get("url")
            .filter(|u| !is_falsy(u))
            .or_else(|| m.get("contentUrl"))
            .cloned(),
        Some(other) => Some(other.clone()),
        None => None,
    };
    match url {
        Some(Value::String(s)) if s.starts_with("https://") => Value::String(s),
        _ => Value::Null,
    }
}

fn is_falsy(v: &Value) -> bool {
    matches!(v, Value::Null) || v.as_str().is_some_and(str::is_empty)
}

/// The active handle of a circle: `preferredUsername` when it is a well-formed handle.
pub fn handle_of(circle: &Value) -> Option<String> {
    str_of(circle, "preferredUsername")
        .filter(|h| super::query::is_handle(h))
        .map(str::to_string)
}

/// Everything the public view needs besides the circle itself.
#[derive(Debug, Default)]
pub struct Lookups {
    /// `engagement.interestCategories` by slug: the category's name.
    pub categories: HashMap<String, String>,
    /// `places.places` by id: the place's name.
    pub places: HashMap<String, String>,
    /// Posts a stranger may read, by circle id.
    pub post_counts: HashMap<String, u64>,
    /// Retired handles in display form, oldest claim first, by circle id.
    pub retired: HashMap<String, Vec<String>>,
}

/// The public shape of each circle: the listed fields and nothing else.
pub fn public_view(circle: &Value, lookups: &Lookups, links: &Links) -> Value {
    let id = str_of(circle, "_id").unwrap_or_default();
    let slug = str_of(circle, "slug").unwrap_or_default();
    let handle = handle_of(circle);
    let aliases: Vec<Value> = if handle.is_some() {
        std::iter::once(slug.to_string())
            .chain(lookups.retired.get(id).cloned().unwrap_or_default())
            .map(Value::String)
            .collect()
    } else {
        Vec::new()
    };
    let categories: Vec<Value> = circle
        .get("interestCategoryIds")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter_map(|s| {
                    lookups.categories.get(s).map(
                        |name| json!({"slug": s, "name": if name.is_empty() { s } else { name }}),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let place = str_of(circle, "placeId")
        .and_then(|p| lookups.places.get(p))
        .map(|name| json!({ "name": name }))
        .unwrap_or(Value::Null);
    let actor_uri = match str_of(circle, "actorUri") {
        Some(u) if !u.is_empty() => Value::String(u.to_string()),
        _ => Value::String(links.actor_uri(slug)),
    };
    let updated = circle
        .get("updatedAt")
        .filter(|v| !is_falsy(v))
        .or_else(|| circle.get("createdAt"));
    json!({
        "id": id,
        "slug": slug,
        "handle": handle,
        "aliases": aliases,
        "name": circle.get("name").cloned().unwrap_or(Value::Null),
        "description": circle.get("description").cloned().unwrap_or(Value::Null),
        "circleType": circle.get("circleType").cloned().unwrap_or(Value::Null),
        "memberCount": circle.get("memberCount").filter(|v| !is_falsy(v) && v.as_i64() != Some(0)).cloned().unwrap_or(json!(0)),
        "postCount": lookups.post_counts.get(id).copied().unwrap_or(0),
        "inLanguage": circle.get("inLanguage").cloned().unwrap_or(Value::Null),
        "categories": categories,
        "imageUrl": image_url(circle.get("image")),
        "featured": circle.get("featured").map(truthy).unwrap_or(false),
        "createdAt": iso(circle.get("createdAt")),
        "updatedAt": iso(updated),
        "place": place,
        "actorUri": actor_uri,
        "links": {"join": links.join_url(id, slug), "app": Value::Null},
    })
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// A public post with no author: on the fediverse it is the circle's.
pub fn public_post(post: &Value) -> Value {
    let body = match post.get("articleBody") {
        Some(v) if truthy(v) => v.clone(),
        _ => json!(""),
    };
    let tags = match post.get("tags") {
        Some(v) if truthy(v) => v.clone(),
        _ => json!([]),
    };
    json!({
        "id": post.get("_id").cloned().unwrap_or(Value::Null),
        "headline": post.get("headline").cloned().unwrap_or(Value::Null),
        "articleBody": body,
        "datePublished": iso(post.get("datePublished")),
        "inLanguage": post.get("inLanguage").cloned().unwrap_or(Value::Null),
        "tags": tags,
    })
}

/// `viewerMembership`: the caller's role and status, and the organisation role when they manage
/// the owning organisation. Null for a caller with neither.
pub fn viewer(access: &Access, membership: Option<&Value>) -> Value {
    if membership.is_none() && access.org_role.is_none() {
        return Value::Null;
    }
    let mut out = Map::new();
    out.insert(
        "role".into(),
        membership
            .and_then(|m| m.get("role"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    out.insert(
        "membershipStatus".into(),
        membership
            .and_then(|m| m.get("membershipStatus"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    if let Some(r) = &access.org_role {
        out.insert("organizationRole".into(), json!(r));
    }
    Value::Object(out)
}

/// The feed's one-line summary of a circle.
pub fn circle_summary(circle: &Value) -> Value {
    json!({
        "_id": circle.get("_id").cloned().unwrap_or(Value::Null),
        "name": circle.get("name").cloned().unwrap_or(Value::Null),
        "slug": circle.get("slug").cloned().unwrap_or(Value::Null),
        "circleType": circle.get("circleType").cloned().unwrap_or(Value::Null),
    })
}

/// One invitation, with the circle's name. Dates stay stored-form; the route renders them.
pub fn invitation(invite: &Value, circle: &Value) -> Value {
    let pick = |k: &str| circle.get(k).cloned().unwrap_or(Value::Null);
    json!({
        "circleId": invite.get("circleId").cloned().unwrap_or(Value::Null),
        "invitedByPersonId": invite.get("invitedByPersonId").cloned().unwrap_or(Value::Null),
        "invitedAt": invite.get("updatedAt").cloned().unwrap_or(Value::Null),
        "circle": {
            "_id": pick("_id"), "name": pick("name"), "slug": pick("slug"),
            "circleType": pick("circleType"), "description": pick("description"),
            "memberCount": pick("memberCount"),
        },
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::circle::wire::date;

    fn links() -> Links {
        Links {
            actor_base: "https://circles.example/c".into(),
            join_template: "https://events.example/circles/{id}".into(),
            host: "circles.example".into(),
        }
    }

    #[test]
    fn the_public_view_has_the_listed_fields_and_no_person() {
        let circle = json!({
            "_id": "c1", "slug": "harare", "name": "Harare", "description": null,
            "circleType": "public", "memberCount": 3, "inLanguage": "en",
            "interestCategoryIds": ["run", "gone"], "placeId": "pl1",
            "image": {"url": "https://img.example/a.png"},
            "createdAt": date(1_000), "ownerPersonId": "secret-person",
            "preferredUsername": "harare_run", "featured": true,
        });
        let mut l = Lookups::default();
        l.categories.insert("run".into(), "Running".into());
        l.places.insert("pl1".into(), "Harare".into());
        l.post_counts.insert("c1".into(), 7);
        l.retired.insert("c1".into(), vec!["old_name".into()]);
        let v = public_view(&circle, &l, &links());
        assert_eq!(v["aliases"], json!(["harare", "old_name"]));
        assert_eq!(v["categories"], json!([{"slug": "run", "name": "Running"}]));
        assert_eq!(v["postCount"], 7);
        assert_eq!(v["place"], json!({"name": "Harare"}));
        assert_eq!(v["actorUri"], "https://circles.example/c/harare");
        assert_eq!(v["links"]["join"], "https://events.example/circles/c1");
        assert_eq!(v["imageUrl"], "https://img.example/a.png");
        assert_eq!(v["updatedAt"], v["createdAt"]);
        assert!(v.to_string().find("secret-person").is_none());
        // No handle, no aliases: until then the slug is its name.
        let bare = json!({"_id": "c2", "slug": "s", "circleType": "broadcast"});
        let v = public_view(&bare, &Lookups::default(), &links());
        assert_eq!(v["aliases"], json!([]));
        assert_eq!(v["handle"], Value::Null);
        assert_eq!(v["memberCount"], 0);
        assert_eq!(v["imageUrl"], Value::Null);
    }

    #[test]
    fn only_an_https_image_is_shown() {
        assert_eq!(image_url(Some(&json!("http://x/a.png"))), Value::Null);
        assert_eq!(
            image_url(Some(&json!({"contentUrl": "https://x/a.png"}))),
            json!("https://x/a.png")
        );
        assert_eq!(image_url(None), Value::Null);
    }

    #[test]
    fn a_public_post_names_no_author() {
        let post =
            json!({"_id": "p", "headline": "h", "authorPersonId": "who", "datePublished": date(0)});
        let v = public_post(&post);
        assert_eq!(v["articleBody"], "");
        assert_eq!(v["tags"], json!([]));
        assert_eq!(v["datePublished"], "1970-01-01T00:00:00");
        assert!(v.to_string().find("who").is_none());
    }

    #[test]
    fn the_viewer_is_null_for_a_stranger() {
        let a = Access {
            circle_id: "c".into(),
            circle_type: "public".into(),
            membership_status: None,
            membership_role: None,
            org_role: None,
        };
        assert_eq!(viewer(&a, None), Value::Null);
        let m = json!({"role": "member", "membershipStatus": "active"});
        assert_eq!(viewer(&a, Some(&m)), m);
        let org = Access {
            org_role: Some("founder".into()),
            ..a
        };
        assert_eq!(viewer(&org, None)["organizationRole"], "founder");
    }
}
