//! Request bodies, validated the way the pydantic models were. A body that breaks a bound is 422
//! with every failure listed; a field set to `null` counts as absent, as `exclude_none` made it.

use serde_json::{Map, Value};

use super::query::Invalid;
use crate::{valid_slug, CIRCLE_TYPES, POST_APPROVAL, RESERVED_SLUGS};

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

    fn missing(&mut self, name: &str) {
        self.errors.push(Invalid::body(name, "Field required"));
    }

    /// A string of `min..=max` characters. `None` when absent or null.
    fn string(&mut self, name: &str, min: usize, max: usize) -> Option<String> {
        match self.obj.get(name) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let n = s.chars().count();
                if n < min {
                    self.errors.push(Invalid::body(
                        name,
                        format!("String should have at least {min} character{}", plural(min)),
                    ));
                    None
                } else if n > max {
                    self.errors.push(Invalid::body(
                        name,
                        format!("String should have at most {max} character{}", plural(max)),
                    ));
                    None
                } else {
                    Some(s.clone())
                }
            }
            Some(_) => {
                self.errors
                    .push(Invalid::body(name, "Input should be a valid string"));
                None
            }
        }
    }

    fn required_string(&mut self, name: &str, min: usize, max: usize) -> Option<String> {
        if matches!(self.obj.get(name), None | Some(Value::Null)) {
            self.missing(name);
            return None;
        }
        self.string(name, min, max)
    }

    fn one_of(&mut self, name: &str, allowed: &[&str]) -> Option<String> {
        match self.obj.get(name) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if allowed.contains(&s.as_str()) => Some(s.clone()),
            Some(_) => {
                self.errors.push(Invalid::body(
                    name,
                    format!(
                        "Input should be {}",
                        allowed
                            .iter()
                            .map(|a| format!("'{a}'"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ));
                None
            }
        }
    }

    /// A list of strings of at most `max` items.
    fn strings(&mut self, name: &str, max: usize) -> Option<Vec<String>> {
        match self.obj.get(name) {
            None | Some(Value::Null) => None,
            Some(Value::Array(a)) => {
                if a.len() > max {
                    self.errors.push(Invalid::body(
                        name,
                        format!("List should have at most {max} items after validation"),
                    ));
                    return None;
                }
                let mut out = Vec::with_capacity(a.len());
                for item in a {
                    match item {
                        Value::String(s) => out.push(s.clone()),
                        _ => {
                            self.errors
                                .push(Invalid::body(name, "Input should be a valid string"));
                            return None;
                        }
                    }
                }
                Some(out)
            }
            Some(_) => {
                self.errors
                    .push(Invalid::body(name, "Input should be a valid list"));
                None
            }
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

/// The body of `POST /v1/circles`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CircleCreate {
    pub name: String,
    pub slug: String,
    pub description: Option<String>,
    pub circle_type: String,
    pub post_approval: String,
    pub in_language: String,
    pub interest_category_ids: Option<Vec<String>>,
    pub place_id: Option<String>,
    pub primary_event_id: Option<String>,
    pub rules: Option<Vec<String>>,
    pub tags: Option<Vec<String>>,
    pub surface_context: String,
    pub owner_entity_id: Option<String>,
}

pub fn parse_create(v: &Value) -> Result<CircleCreate, Vec<Invalid>> {
    let mut errors = Vec::new();
    let Some(mut r) = Reader::new(v, &mut errors) else {
        return Err(errors);
    };
    let name = r.required_string("name", 1, 120);
    let slug = r.required_string("slug", 1, 64);
    if let Some(s) = slug.as_deref() {
        if !valid_slug(s) {
            if RESERVED_SLUGS.contains(&s) {
                r.errors.push(Invalid::body(
                    "slug",
                    "Value error, That slug is reserved; choose another",
                ));
            } else if s.chars().count() <= 64 {
                r.errors.push(Invalid::body(
                    "slug",
                    "Value error, A slug is lower-case letters, digits and hyphens",
                ));
            }
        }
    }
    let description = r.string("description", 0, 2000);
    let circle_type = r.one_of("circle_type", &CIRCLE_TYPES);
    let post_approval = r.one_of("post_approval", &POST_APPROVAL);
    let in_language = r.string("in_language", 2, 16);
    let interest_category_ids = r.strings("interest_category_ids", 20);
    let place_id = r.string("place_id", 0, 128);
    let primary_event_id = r.string("primary_event_id", 0, 128);
    let rules = r.strings("rules", 30);
    let tags = r.strings("tags", 30);
    let surface_context = r.string("surface_context", 0, 64);
    let owner_entity_id = r.string("owner_entity_id", 0, 128);
    if !r.errors.is_empty() {
        return Err(r.errors);
    }
    // The checks above leave no `None` for a required field.
    Ok(CircleCreate {
        name: name.unwrap_or_default(),
        slug: slug.unwrap_or_default(),
        description,
        circle_type: circle_type.unwrap_or_else(|| "public".into()),
        post_approval: post_approval.unwrap_or_else(|| "off".into()),
        in_language: in_language.unwrap_or_else(|| "en".into()),
        interest_category_ids,
        place_id,
        primary_event_id,
        rules,
        tags,
        surface_context: surface_context.unwrap_or_else(|| "circles".into()),
        owner_entity_id,
    })
}

/// The body of `PATCH /v1/circles/{id}`: only the fields that were sent and not null.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CircleUpdate {
    pub name: Option<String>,
    pub description: Option<String>,
    pub rules: Option<Vec<String>>,
    pub tags: Option<Vec<String>>,
    pub circle_type: Option<String>,
    pub post_approval: Option<String>,
    pub in_language: Option<String>,
    pub interest_category_ids: Option<Vec<String>>,
}

impl CircleUpdate {
    pub fn is_empty(&self) -> bool {
        *self == CircleUpdate::default()
    }
}

pub fn parse_update(v: &Value) -> Result<CircleUpdate, Vec<Invalid>> {
    let mut errors = Vec::new();
    let Some(mut r) = Reader::new(v, &mut errors) else {
        return Err(errors);
    };
    let out = CircleUpdate {
        name: r.string("name", 1, 120),
        description: r.string("description", 0, 2000),
        rules: r.strings("rules", 30),
        tags: r.strings("tags", 30),
        circle_type: r.one_of("circle_type", &CIRCLE_TYPES),
        post_approval: r.one_of("post_approval", &POST_APPROVAL),
        in_language: r.string("in_language", 2, 16),
        interest_category_ids: r.strings("interest_category_ids", 20),
    };
    if r.errors.is_empty() {
        Ok(out)
    } else {
        Err(r.errors)
    }
}

/// `ReasonBody | None`: no body is fine; a body may carry `reason` (at most 500 characters). The
/// result is the reason as the routes use it: trimmed, `None` when empty.
pub fn parse_reason(v: Option<&Value>) -> Result<Option<String>, Vec<Invalid>> {
    let Some(v) = v else { return Ok(None) };
    let mut errors = Vec::new();
    let Some(mut r) = Reader::new(v, &mut errors) else {
        return Err(errors);
    };
    let reason = r.string("reason", 0, 500);
    if !r.errors.is_empty() {
        return Err(r.errors);
    }
    Ok(reason.and_then(|s| clean(&s)))
}

/// A person named in a body: `person_id`, 1 to 128 characters.
pub fn parse_person(v: &Value) -> Result<String, Vec<Invalid>> {
    let mut errors = Vec::new();
    let Some(mut r) = Reader::new(v, &mut errors) else {
        return Err(errors);
    };
    let id = r.required_string("person_id", 1, 128);
    match (id, r.errors.is_empty()) {
        (Some(id), true) => Ok(id),
        _ => Err(r.errors),
    }
}

/// The handle of `PUT /v1/circles/{id}/handle`: required, at most 64 characters.
pub fn parse_handle(v: &Value) -> Result<String, Vec<Invalid>> {
    let mut errors = Vec::new();
    let Some(mut r) = Reader::new(v, &mut errors) else {
        return Err(errors);
    };
    let handle = r.required_string("handle", 0, 64);
    match (handle, r.errors.is_empty()) {
        (Some(h), true) => Ok(h),
        _ => Err(r.errors),
    }
}

/// `_clean`: a string stripped of surrounding space, or `None` when nothing is left.
pub fn clean(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_create_needs_a_name_and_a_slug_and_defaults_the_rest() {
        let c = parse_create(&json!({"name": "Harare Runners", "slug": "harare-runners"})).unwrap();
        assert_eq!(c.circle_type, "public");
        assert_eq!(c.post_approval, "off");
        assert_eq!(c.in_language, "en");
        assert_eq!(c.surface_context, "circles");
        let e = parse_create(&json!({})).unwrap_err();
        assert_eq!(e.len(), 2);
        assert!(parse_create(&json!([])).is_err());
    }

    #[test]
    fn a_create_refuses_what_the_models_refused() {
        for bad in [
            json!({"name": "", "slug": "a"}),
            json!({"name": "n", "slug": "Upper"}),
            json!({"name": "n", "slug": "categories"}),
            json!({"name": "n", "slug": "a", "circle_type": "open"}),
            json!({"name": "n", "slug": "a", "in_language": "e"}),
            json!({"name": "n", "slug": "a", "tags": vec!["x"; 31]}),
            json!({"name": 5, "slug": "a"}),
        ] {
            assert!(parse_create(&bad).is_err(), "{bad}");
        }
        let e = parse_create(&json!({"name": "n", "slug": "categories"})).unwrap_err();
        assert!(e[0].message.contains("reserved"));
    }

    #[test]
    fn an_update_treats_null_as_absent() {
        let u = parse_update(&json!({"name": null, "tags": ["a"]})).unwrap();
        assert!(u.name.is_none());
        assert_eq!(u.tags, Some(vec!["a".to_string()]));
        assert!(parse_update(&json!({})).unwrap().is_empty());
        assert!(parse_update(&json!({"circle_type": "x"})).is_err());
    }

    #[test]
    fn a_reason_is_optional_trimmed_and_bounded() {
        assert_eq!(parse_reason(None), Ok(None));
        assert_eq!(
            parse_reason(Some(&json!({"reason": "  spam "}))),
            Ok(Some("spam".into()))
        );
        assert_eq!(parse_reason(Some(&json!({"reason": "  "}))), Ok(None));
        assert_eq!(parse_reason(Some(&json!({}))), Ok(None));
        assert!(parse_reason(Some(&json!({"reason": "x".repeat(501)}))).is_err());
    }

    #[test]
    fn a_person_and_a_handle_are_required() {
        assert_eq!(
            parse_person(&json!({"person_id": "p1"})),
            Ok("p1".to_string())
        );
        assert!(parse_person(&json!({})).is_err());
        assert!(parse_person(&json!({"person_id": ""})).is_err());
        assert!(parse_handle(&json!({"handle": "x".repeat(65)})).is_err());
        assert_eq!(
            parse_handle(&json!({"handle": "abc"})),
            Ok("abc".to_string())
        );
    }
}
