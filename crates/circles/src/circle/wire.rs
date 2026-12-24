//! Timestamps. A stored document keeps a timestamp as `{"$date": <unix ms>}`; on the wire
//! the Nyuchi APIs answer what Python's `datetime.isoformat()` writes: `YYYY-MM-DDTHH:MM:SS`, then
//! `.ffffff` when there is a sub-second part, then `+00:00` for an aware instant. MongoDB keeps
//! milliseconds, so a document read back is naive with three significant digits; one built in the
//! request (a new circle, a new membership) still carries its aware clock reading.

use serde_json::{json, Map, Value};

use nyuchi_campfire::time::{parse_rfc3339, rfc3339};

/// The stored form of a timestamp.
pub fn date(unix_ms: u64) -> Value {
    json!({ "$date": unix_ms })
}

/// The milliseconds of a stored timestamp.
pub fn as_date(v: &Value) -> Option<u64> {
    let m = v.as_object()?;
    if m.len() != 1 {
        return None;
    }
    m.get("$date")?.as_u64()
}

/// `datetime.isoformat()` of a UTC instant.
pub fn python_iso(unix_ms: u64, aware: bool) -> String {
    let s = rfc3339(unix_ms);
    let base = s.trim_end_matches('Z');
    let (head, frac) = match base.split_once('.') {
        Some((h, f)) => (h, f),
        None => (base, "000"),
    };
    let mut out = head.to_string();
    if frac != "000" {
        out.push('.');
        out.push_str(frac);
        out.push_str("000");
    }
    if aware {
        out.push_str("+00:00");
    }
    out
}

/// The cursor a client sees: UTC with a `Z`, so it survives a query string unencoded.
pub fn cursor_of(unix_ms: u64) -> String {
    python_iso(unix_ms, true).replace("+00:00", "Z")
}

/// Parses `before`: `datetime.fromisoformat` after `Z` became `+00:00`; naive means UTC. `None`
/// when it is not an ISO 8601 date-time.
pub fn parse_cursor(s: &str) -> Option<u64> {
    let t = s.trim().replace(' ', "+");
    if let Some(ms) = parse_rfc3339(&t) {
        return Some(ms);
    }
    // A naive date-time (no zone) is UTC, as the Python reads it.
    parse_rfc3339(&format!("{t}Z"))
}

/// Replaces every stored timestamp in `v` with its Python ISO string. `aware` is for a document
/// built in this request, `false` for one read back from the database.
pub fn to_wire(v: &Value, aware: bool) -> Value {
    match v {
        Value::Object(m) => {
            if let Some(ms) = as_date(v) {
                return Value::String(python_iso(ms, aware));
            }
            let mut out = Map::new();
            for (k, x) in m {
                out.insert(k.clone(), to_wire(x, aware));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| to_wire(x, aware)).collect()),
        other => other.clone(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn python_iso_matches_datetime_isoformat() {
        let ms = parse_rfc3339("2026-11-29T12:00:00.123Z").unwrap();
        assert_eq!(python_iso(ms, false), "2026-11-29T12:00:00.123000");
        assert_eq!(python_iso(ms, true), "2026-11-29T12:00:00.123000+00:00");
        let whole = parse_rfc3339("2026-11-29T12:00:00Z").unwrap();
        assert_eq!(python_iso(whole, false), "2026-11-29T12:00:00");
        assert_eq!(cursor_of(whole), "2026-11-29T12:00:00Z");
        assert_eq!(cursor_of(ms), "2026-11-29T12:00:00.123000Z");
    }

    #[test]
    fn a_cursor_parses_with_a_z_an_offset_a_space_for_a_plus_or_no_zone() {
        let want = parse_rfc3339("2026-11-29T12:00:00Z").unwrap();
        assert_eq!(parse_cursor("2026-11-29T12:00:00Z"), Some(want));
        assert_eq!(parse_cursor("2026-11-29T12:00:00+00:00"), Some(want));
        // An unencoded `+` in a query string arrives as a space.
        assert_eq!(parse_cursor("2026-11-29T12:00:00 00:00"), Some(want));
        assert_eq!(parse_cursor("2026-11-29T12:00:00"), Some(want));
        assert_eq!(parse_cursor("yesterday"), None);
    }

    #[test]
    fn to_wire_rewrites_every_nested_date() {
        let doc = json!({"a": date(0), "b": [{"c": date(1500)}], "d": "x"});
        let w = to_wire(&doc, false);
        assert_eq!(w["a"], "1970-01-01T00:00:00");
        assert_eq!(w["b"][0]["c"], "1970-01-01T00:00:01.500000");
        assert_eq!(w["d"], "x");
    }
}
