//! Query strings, and the MongoDB filters and sorts the routes run. FastAPI answered a query
//! string that broke its declared bounds with 422; [`Params`] does the same.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::{DISCOVERABLE_TYPES, OPEN_TYPES};

/// A validation failure on one input: the location (`query`, `body`) and field, and the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid {
    pub loc: &'static str,
    pub field: String,
    pub message: String,
}

impl Invalid {
    pub fn query(field: &str, message: impl Into<String>) -> Self {
        Self {
            loc: "query",
            field: field.to_string(),
            message: message.into(),
        }
    }

    pub fn body(field: &str, message: impl Into<String>) -> Self {
        Self {
            loc: "body",
            field: field.to_string(),
            message: message.into(),
        }
    }

    /// The `detail` a problem carries for a list of these.
    pub fn detail(list: &[Invalid]) -> String {
        list.iter()
            .map(|i| format!("{}.{}: {}", i.loc, i.field, i.message))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn as_json(list: &[Invalid]) -> Value {
        Value::Array(
            list.iter()
                .map(|i| json!({"loc": [i.loc, i.field], "msg": i.message}))
                .collect(),
        )
    }
}

/// The query string of one request. A repeated name takes its last value, as FastAPI does for a
/// scalar.
#[derive(Debug, Default)]
pub struct Params(HashMap<String, String>);

impl Params {
    /// From the decoded `name=value` pairs of a query string, in order.
    pub fn from_pairs(pairs: Vec<(String, String)>) -> Params {
        Params(pairs.into_iter().collect())
    }

    /// A tiny parser for tests: `a=1&b=2`, no percent-decoding.
    #[cfg(test)]
    pub fn parse(raw: Option<&str>) -> Params {
        Params(
            raw.unwrap_or("")
                .split('&')
                .filter_map(|p| p.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
    }

    /// An optional string of at most `max` characters.
    pub fn text(&self, name: &str, max: usize) -> Result<Option<String>, Invalid> {
        match self.0.get(name) {
            None => Ok(None),
            Some(v) if v.chars().count() > max => Err(Invalid::query(
                name,
                format!("String should have at most {max} characters"),
            )),
            Some(v) => Ok(Some(v.clone())),
        }
    }

    /// An integer within `min..=max`, `default` when absent.
    pub fn int(&self, name: &str, default: i64, min: i64, max: i64) -> Result<i64, Invalid> {
        let Some(v) = self.0.get(name) else {
            return Ok(default);
        };
        let n: i64 = v.trim().parse().map_err(|_| {
            Invalid::query(
                name,
                "Input should be a valid integer, unable to parse string as an integer",
            )
        })?;
        if n < min {
            return Err(Invalid::query(
                name,
                format!("Input should be greater than or equal to {min}"),
            ));
        }
        if n > max {
            return Err(Invalid::query(
                name,
                format!("Input should be less than or equal to {max}"),
            ));
        }
        Ok(n)
    }

    /// A boolean as pydantic reads one from a string.
    pub fn flag(&self, name: &str) -> Result<bool, Invalid> {
        let Some(v) = self.0.get(name) else {
            return Ok(false);
        };
        match v.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "t" | "yes" | "y" | "on" => Ok(true),
            "0" | "false" | "f" | "no" | "n" | "off" => Ok(false),
            _ => Err(Invalid::query(
                name,
                "Input should be a valid boolean, unable to interpret input",
            )),
        }
    }

    /// An optional string that must be one of `allowed`.
    pub fn one_of(&self, name: &str, allowed: &[&str]) -> Result<Option<String>, Invalid> {
        match self.0.get(name) {
            None => Ok(None),
            Some(v) if allowed.contains(&v.as_str()) => Ok(Some(v.clone())),
            Some(_) => Err(Invalid::query(
                name,
                format!(
                    "Input should be {}",
                    allowed
                        .iter()
                        .map(|a| format!("'{a}'"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )),
        }
    }
}

/// A cursor this API did not issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadCursor;

/// How far a discovery cursor may reach.
pub const DISCOVERY_MAX_OFFSET: u64 = 10_000;

/// The opaque cursor of the discovery routes is an offset today; clients must not rely on that.
/// `None` is the first page. An error is a cursor this API did not issue (422).
pub fn offset_of(cursor: Option<&str>) -> Result<u64, BadCursor> {
    match cursor {
        None | Some("") => Ok(0),
        Some(c) if c.bytes().all(|b| b.is_ascii_digit()) => match c.parse::<u64>() {
            Ok(n) if n <= DISCOVERY_MAX_OFFSET => Ok(n),
            _ => Err(BadCursor),
        },
        Some(_) => Err(BadCursor),
    }
}

/// Python's `re.escape`: every character the regex syntax or whitespace could read specially.
pub fn regex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        if "()[]{}?*+-|^$\\.&~# \t\n\r\x0b\x0c".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Active circles anyone may find: public and broadcast.
pub fn discoverable() -> Value {
    json!({"isActive": true, "circleType": {"$in": OPEN_TYPES}})
}

/// The `discover` listing filter.
pub fn discover_filter(q: Option<&str>, category: Option<&str>, featured: bool) -> Value {
    let mut f = discoverable();
    if let Some(c) = category.filter(|c| !c.is_empty()) {
        f["interestCategoryIds"] = json!(c);
    }
    if featured {
        f["featured"] = json!(true);
    }
    if let Some(q) = q.map(str::trim).filter(|q| !q.is_empty()) {
        let pattern = json!({"$regex": regex_escape(q), "$options": "i"});
        f["$or"] = json!([{"name": pattern.clone()}, {"description": pattern}]);
    }
    f
}

/// Posts a stranger may read in an open circle.
pub fn public_posts_query(circle_id: &str) -> Value {
    json!({"circleId": circle_id, "moderationStatus": "approved", "visibility": "public"})
}

/// Active circles that appear in listings (secret ones never do).
pub fn listed() -> Value {
    json!({"isActive": true, "circleType": {"$in": DISCOVERABLE_TYPES}})
}

/// The slugs a discovery key is looked up under: as sent, then lower-cased.
pub fn slug_candidates(key: &str) -> Vec<String> {
    let lower = key.to_lowercase();
    let mut v = vec![key.to_string(), lower];
    v.sort();
    v.dedup();
    v
}

/// A handle is 3 to 30 of `[A-Za-z0-9_]`.
pub fn is_handle(s: &str) -> bool {
    (3..=30).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The handle registry's key: NFKC then lower case. A handle is ASCII (see [`is_handle`]), where
/// NFKC changes nothing, so lower-casing is the whole of it.
pub fn normalise_handle(s: &str) -> String {
    s.trim().to_lowercase()
}

/// Handles nobody may claim.
pub const RESERVED_HANDLES: [&str; 30] = [
    "admin",
    "administrator",
    "support",
    "help",
    "api",
    "www",
    "mukoko",
    "nyuchi",
    "bundu",
    "news",
    "learn",
    "play",
    "settings",
    "profile",
    "login",
    "logout",
    "signup",
    "register",
    "account",
    "user",
    "users",
    "public",
    "private",
    "test",
    "system",
    "root",
    "null",
    "undefined",
    "mod",
    "moderator",
];

/// Why a handle cannot be claimed on format grounds.
pub fn handle_problem(handle: &str) -> Option<&'static str> {
    if !is_handle(handle) {
        return Some("Handles are 3\u{2013}30 characters: letters, digits and underscores");
    }
    if RESERVED_HANDLES.contains(&normalise_handle(handle).as_str()) {
        return Some("That handle is reserved");
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn bounds_are_422_inputs_and_a_repeated_name_takes_the_last() {
        let p = Params::parse(Some("limit=0"));
        assert!(p.int("limit", 24, 1, 50).is_err());
        let p = Params::parse(Some("limit=51"));
        assert!(p.int("limit", 24, 1, 50).is_err());
        let p = Params::parse(Some("limit=x"));
        assert!(p.int("limit", 24, 1, 50).is_err());
        let p = Params::parse(Some("limit=5&limit=7"));
        assert_eq!(p.int("limit", 24, 1, 50), Ok(7));
        assert_eq!(Params::parse(None).int("limit", 24, 1, 50), Ok(24));
        assert!(Params::parse(Some("featured=maybe"))
            .flag("featured")
            .is_err());
        assert_eq!(
            Params::parse(Some("featured=Yes")).flag("featured"),
            Ok(true)
        );
        let long = format!("q={}", "a".repeat(101));
        assert!(Params::parse(Some(&long)).text("q", 100).is_err());
        assert!(Params::parse(Some("t=secret"))
            .one_of("t", &["public", "private"])
            .is_err());
    }

    #[test]
    fn a_cursor_is_an_offset_we_issued() {
        assert_eq!(offset_of(None), Ok(0));
        assert_eq!(offset_of(Some("24")), Ok(24));
        assert_eq!(offset_of(Some("10000")), Ok(10_000));
        assert!(offset_of(Some("10001")).is_err());
        assert!(offset_of(Some("-1")).is_err());
        assert!(offset_of(Some("2x")).is_err());
        assert!(offset_of(Some("99999999999999999999999")).is_err());
    }

    #[test]
    fn discover_never_lists_a_private_or_secret_circle_and_escapes_the_search() {
        let f = discover_filter(Some(" a.b+c "), Some("music"), true);
        assert_eq!(f["circleType"]["$in"], json!(["public", "broadcast"]));
        assert_eq!(f["isActive"], json!(true));
        assert_eq!(f["interestCategoryIds"], "music");
        assert_eq!(f["featured"], json!(true));
        assert_eq!(f["$or"][0]["name"]["$regex"], "a\\.b\\+c");
        assert_eq!(f["$or"][1]["description"]["$options"], "i");
        assert!(discover_filter(Some("  "), None, false)
            .get("$or")
            .is_none());
        assert_eq!(regex_escape("a b"), "a\\ b");
    }

    #[test]
    fn handles_follow_the_registry_rules() {
        assert!(handle_problem("harare_runners").is_none());
        assert!(handle_problem("ab").is_some());
        assert!(handle_problem("has-dash").is_some());
        assert_eq!(handle_problem("Admin"), Some("That handle is reserved"));
        assert_eq!(normalise_handle(" HaRaRe "), "harare");
    }
}
