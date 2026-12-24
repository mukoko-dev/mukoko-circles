//! Request bodies, validated the way the pydantic models were. A body that breaks a bound is 422
//! with every failure listed; a field set to `null` counts as absent, as `exclude_none` made it.

use serde_json::{Map, Value};

use crate::circle::query::Invalid;
use crate::{ASSIGNABLE_ROLES, POST_TYPES, POST_VISIBILITY, REACTION_KEYS};

/// The `linked_reference_type` values of a post.
pub const LINKED_REFERENCE_TYPES: [&str; 6] =
    ["event", "place", "product", "article", "circle", "post"];
/// The moderation actions a staff member may take through the route (`flag` is a member's report).
pub const MODERATION_ACTIONS: [&str; 4] = ["approve", "reject", "remove", "restore"];

/// A reader over one JSON object that collects every failure.
struct Reader<'a> {
    obj: &'a Map<String, Value>,
    errors: Vec<Invalid>,
}

impl<'a> Reader<'a> {
    fn new(v: &'a Value, errors: &mut Vec<Invalid>) -> Option<Reader<'a>> {
        match v.as_object() {
            Some(obj) => Some(Reader {
                obj,
                errors: Vec::new(),
            }),
            None => {
                errors.push(Invalid::body(
                    "",
                    "Input should be a valid dictionary or object",
                ));
                None
            }
        }
    }

    fn absent(&self, name: &str) -> bool {
        matches!(self.obj.get(name), None | Some(Value::Null))
    }

    fn fail(&mut self, name: &str, message: impl Into<String>) {
        self.errors.push(Invalid::body(name, message));
    }

    /// A string of `min..=max` characters. `None` when absent, null or invalid.
    fn string(&mut self, name: &str, min: usize, max: usize) -> Option<String> {
        match self.obj.get(name) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let n = s.chars().count();
                if n < min {
                    self.fail(
                        name,
                        format!("String should have at least {min} character{}", plural(min)),
                    );
                    None
                } else if n > max {
                    self.fail(
                        name,
                        format!("String should have at most {max} character{}", plural(max)),
                    );
                    None
                } else {
                    Some(s.clone())
                }
            }
            Some(_) => {
                self.fail(name, "Input should be a valid string");
                None
            }
        }
    }

    fn required_string(&mut self, name: &str, min: usize, max: usize) -> Option<String> {
        if self.absent(name) {
            self.fail(name, "Field required");
            return None;
        }
        self.string(name, min, max)
    }

    /// One of `allowed`, as pydantic's `Literal` words it.
    fn one_of(&mut self, name: &str, allowed: &[&str]) -> Option<String> {
        match self.obj.get(name) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if allowed.contains(&s.as_str()) => Some(s.clone()),
            Some(_) => {
                self.fail(name, literal_error(allowed));
                None
            }
        }
    }

    fn required_one_of(&mut self, name: &str, allowed: &[&str]) -> Option<String> {
        if self.absent(name) {
            self.fail(name, "Field required");
            return None;
        }
        self.one_of(name, allowed)
    }

    /// A list of strings of at most `max` items.
    fn strings(&mut self, name: &str, max: usize) -> Option<Vec<String>> {
        match self.obj.get(name) {
            None | Some(Value::Null) => None,
            Some(Value::Array(a)) => {
                if a.len() > max {
                    self.fail(
                        name,
                        format!("List should have at most {max} items after validation"),
                    );
                    return None;
                }
                let mut out = Vec::with_capacity(a.len());
                for item in a {
                    match item {
                        Value::String(s) => out.push(s.clone()),
                        _ => {
                            self.fail(name, "Input should be a valid string");
                            return None;
                        }
                    }
                }
                Some(out)
            }
            Some(_) => {
                self.fail(name, "Input should be a valid list");
                None
            }
        }
    }

    fn done<T>(self, out: T) -> Result<T, Vec<Invalid>> {
        if self.errors.is_empty() {
            Ok(out)
        } else {
            Err(self.errors)
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// `Input should be 'a', 'b' or 'c'`.
fn literal_error(allowed: &[&str]) -> String {
    let quoted: Vec<String> = allowed.iter().map(|a| format!("'{a}'")).collect();
    match quoted.split_last() {
        Some((last, rest)) if !rest.is_empty() => {
            format!("Input should be {} or {}", rest.join(", "), last)
        }
        Some((last, _)) => format!("Input should be {last}"),
        None => "Input should be a valid value".into(),
    }
}

/// The role of `PUT .../members/{person_id}/role`: required, one of the assignable roles.
pub fn parse_role(v: &Value) -> Result<String, Vec<Invalid>> {
    let mut errors = Vec::new();
    let Some(mut r) = Reader::new(v, &mut errors) else {
        return Err(errors);
    };
    let role = r.required_one_of("role", &ASSIGNABLE_ROLES);
    match role {
        Some(role) if r.errors.is_empty() => Ok(role),
        _ => Err(r.errors),
    }
}

/// The body of `POST /v1/circles/{circle_id}/posts` (`PostCreate`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostCreate {
    pub post_type: String,
    pub headline: Option<String>,
    pub article_body: Option<String>,
    pub tags: Option<Vec<String>>,
    pub visibility: Option<String>,
    pub in_language: String,
    pub linked_entity_id: Option<String>,
    pub linked_reference_type: Option<String>,
}

pub fn parse_post_create(v: &Value) -> Result<PostCreate, Vec<Invalid>> {
    let mut errors = Vec::new();
    let Some(mut r) = Reader::new(v, &mut errors) else {
        return Err(errors);
    };
    let out = PostCreate {
        post_type: r
            .one_of("post_type", &POST_TYPES)
            .unwrap_or_else(|| "discussion".into()),
        headline: r.string("headline", 0, 300),
        article_body: r.string("article_body", 0, 10_000),
        tags: r.strings("tags", 20),
        visibility: r.one_of("visibility", &POST_VISIBILITY),
        in_language: r
            .string("in_language", 2, 16)
            .unwrap_or_else(|| "en".into()),
        linked_entity_id: r.string("linked_entity_id", 0, 128),
        linked_reference_type: r.one_of("linked_reference_type", &LINKED_REFERENCE_TYPES),
    };
    r.done(out)
}

/// The body of `PATCH /v1/circles/{circle_id}/posts/{post_id}` (`PostUpdate`). A field set to
/// `null` is absent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PostUpdate {
    pub headline: Option<String>,
    pub article_body: Option<String>,
    pub tags: Option<Vec<String>>,
}

impl PostUpdate {
    pub fn is_empty(&self) -> bool {
        self.headline.is_none() && self.article_body.is_none() && self.tags.is_none()
    }
}

pub fn parse_post_update(v: &Value) -> Result<PostUpdate, Vec<Invalid>> {
    let mut errors = Vec::new();
    let Some(mut r) = Reader::new(v, &mut errors) else {
        return Err(errors);
    };
    let out = PostUpdate {
        headline: r.string("headline", 0, 300),
        article_body: r.string("article_body", 0, 10_000),
        tags: r.strings("tags", 20),
    };
    r.done(out)
}

/// The body of `POST .../posts/{post_id}/moderate` (`ModerationBody`). The reason is as sent: the
/// rules trim it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moderation {
    pub action: String,
    pub reason: Option<String>,
}

pub fn parse_moderation(v: &Value) -> Result<Moderation, Vec<Invalid>> {
    let mut errors = Vec::new();
    let Some(mut r) = Reader::new(v, &mut errors) else {
        return Err(errors);
    };
    let action = r.required_one_of("action", &MODERATION_ACTIONS);
    let reason = r.string("reason", 0, 500);
    match action {
        Some(action) if r.errors.is_empty() => Ok(Moderation { action, reason }),
        _ => Err(r.errors),
    }
}

/// The reaction key of `PUT .../reaction` (`ReactionBody`): `like` when none is named.
pub fn parse_reaction(v: &Value) -> Result<String, Vec<Invalid>> {
    let mut errors = Vec::new();
    let Some(mut r) = Reader::new(v, &mut errors) else {
        return Err(errors);
    };
    let key = r.one_of("key", &REACTION_KEYS);
    r.done(key.unwrap_or_else(|| "like".into()))
}

/// The body of `POST .../comments` (`CommentCreate`). The text is as sent: the route trims it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentCreate {
    pub text: String,
    pub parent_comment_id: Option<String>,
}

pub fn parse_comment(v: &Value) -> Result<CommentCreate, Vec<Invalid>> {
    let mut errors = Vec::new();
    let Some(mut r) = Reader::new(v, &mut errors) else {
        return Err(errors);
    };
    let text = r.required_string("text", 1, 4000);
    let parent = r.string("parent_comment_id", 0, 128);
    match text {
        Some(text) if r.errors.is_empty() => Ok(CommentCreate {
            text,
            parent_comment_id: parent,
        }),
        _ => Err(r.errors),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_role_is_required_and_never_owner() {
        assert_eq!(
            parse_role(&json!({"role": "moderator"})),
            Ok("moderator".into())
        );
        assert!(parse_role(&json!({})).is_err());
        let e = parse_role(&json!({"role": "owner"})).unwrap_err();
        assert_eq!(
            e[0].message,
            "Input should be 'admin', 'moderator', 'member' or 'guest'"
        );
        assert!(parse_role(&json!([])).is_err());
    }

    #[test]
    fn a_post_defaults_and_keeps_its_bounds() {
        let p = parse_post_create(&json!({"headline": "Hi"})).unwrap();
        assert_eq!(p.post_type, "discussion");
        assert_eq!(p.in_language, "en");
        assert_eq!(p.headline.as_deref(), Some("Hi"));
        assert!(p.visibility.is_none());
        for bad in [
            json!({"post_type": "essay"}),
            json!({"headline": "x".repeat(301)}),
            json!({"article_body": "x".repeat(10_001)}),
            json!({"tags": vec!["t"; 21]}),
            json!({"visibility": "everyone"}),
            json!({"in_language": "e"}),
            json!({"linked_reference_type": "city"}),
            json!({"headline": 5}),
        ] {
            assert!(parse_post_create(&bad).is_err(), "{bad}");
        }
        assert!(parse_post_create(&json!({"headline": null}))
            .unwrap()
            .headline
            .is_none());
    }

    #[test]
    fn an_edit_treats_null_as_absent() {
        assert!(parse_post_update(&json!({"headline": null}))
            .unwrap()
            .is_empty());
        let u = parse_post_update(&json!({"tags": [], "headline": ""})).unwrap();
        assert_eq!(u.tags, Some(vec![]));
        assert_eq!(u.headline.as_deref(), Some(""));
        assert!(!u.is_empty());
    }

    #[test]
    fn moderation_needs_a_known_action_and_bounds_the_reason() {
        let m = parse_moderation(&json!({"action": "reject", "reason": " spam "})).unwrap();
        assert_eq!(m.action, "reject");
        assert_eq!(m.reason.as_deref(), Some(" spam "));
        assert!(parse_moderation(&json!({"action": "flag"})).is_err());
        assert!(parse_moderation(&json!({})).is_err());
        assert!(parse_moderation(&json!({"action": "remove", "reason": "x".repeat(501)})).is_err());
    }

    #[test]
    fn a_reaction_is_a_like_unless_it_names_another_key() {
        assert_eq!(parse_reaction(&json!({})), Ok("like".into()));
        assert_eq!(parse_reaction(&json!({"key": "love"})), Ok("love".into()));
        assert!(parse_reaction(&json!({"key": "angry"})).is_err());
    }

    #[test]
    fn a_comment_needs_text() {
        let c = parse_comment(&json!({"text": " hi ", "parent_comment_id": "c1"})).unwrap();
        assert_eq!(c.text, " hi ");
        assert_eq!(c.parent_comment_id.as_deref(), Some("c1"));
        assert!(parse_comment(&json!({})).is_err());
        assert!(parse_comment(&json!({"text": ""})).is_err());
        assert!(parse_comment(&json!({"text": "x".repeat(4001)})).is_err());
    }
}
