//! Public responses name people by handle, never by person id. A response for a caller with no person behind it shows a
//! person's Mukoko handle and never their id; a person with no handle (or a private profile, a
//! known minor, a deactivated account) is shown with no identifier at all: `handle: null` and the
//! label "Community member". An id that cannot be shown to be a public organisation is never
//! returned. If the identity or entity store cannot be read, everyone is anonymous and every
//! entity field is null: the response degrades, it never leaks.
//!
//! This module is the walk and the rewrite; the caller reads the cards and the public entities.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{json, Map, Value};

pub const PERSON_SUFFIX: &str = "PersonId";
pub const PERSON_LIST_SUFFIX: &str = "PersonIds";
pub const PLAIN_PERSON_KEYS: [&str; 4] = ["personId", "userId", "user_id", "person_id"];

/// Who on staff (or which member) acted. Removed outright from public responses.
pub const STAFF_FIELDS: [&str; 11] = [
    "reviewedByPersonId",
    "verifiedByPersonId",
    "revokedByPersonId",
    "invitedByPersonId",
    "createdByPersonId",
    "updatedByPersonId",
    "approvedByPersonId",
    "rejectedByPersonId",
    "moderatedByPersonId",
    "reviewedByEntityId",
    "verifiedByEntityId",
];

/// A circle's `ownerEntityId` is the creator's person id unless an organisation owns it.
pub const CIRCLE_ENTITY_FIELDS: [&str; 2] = ["ownerEntityId", "guardEntityIds"];

/// How a response shows a person it may not name.
pub const ANONYMOUS_LABEL: &str = "Community member";

/// A person's public card, as `person_cards.card_of` makes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub id: String,
    pub handle: Option<String>,
    pub avatar_url: Option<String>,
    pub restricted: bool,
}

/// `{handle, name, image}` for a public response: the handle or nothing.
pub fn public_person(card: Option<&Card>) -> Value {
    let anon = || json!({"handle": null, "name": ANONYMOUS_LABEL, "image": null});
    let Some(c) = card else { return anon() };
    let Some(handle) = c.handle.as_deref().filter(|h| !h.is_empty()) else {
        return anon();
    };
    if c.restricted {
        return anon();
    }
    // An avatar URL that embeds the person id would leak it.
    let image = c
        .avatar_url
        .as_deref()
        .filter(|u| !u.is_empty() && !u.contains(c.id.as_str()));
    json!({"handle": handle, "name": handle, "image": image})
}

/// What the store found for the ids a document names.
#[derive(Debug, Default)]
pub struct Resolved {
    /// A card for each person id found; `None` for one that is gone.
    pub cards: BTreeMap<String, Option<Card>>,
    /// Entity ids that are public organisations, communities or place owners.
    pub public_entities: HashSet<String>,
}

impl Resolved {
    fn person(&self, id: &str) -> Value {
        public_person(self.cards.get(id).and_then(Option::as_ref))
    }

    fn is_person(&self, id: &str) -> bool {
        self.cards.get(id).is_some_and(Option::is_some)
    }
}

fn is_person_key(key: &str) -> bool {
    key.ends_with(PERSON_SUFFIX) || PLAIN_PERSON_KEYS.contains(&key)
}

fn person_label(key: &str) -> String {
    if PLAIN_PERSON_KEYS.contains(&key) {
        return "person".into();
    }
    let base = &key[..key.len() - PERSON_SUFFIX.len()];
    if base.is_empty() {
        "person".into()
    } else {
        base.into()
    }
}

fn person_list_label(key: &str) -> String {
    let base = &key[..key.len() - PERSON_LIST_SUFFIX.len()];
    let base = if base.is_empty() { "people" } else { base };
    if base.ends_with("ed") {
        base.into()
    } else {
        format!("{base}s")
    }
}

/// `organizerEntityId` becomes `organizer`; `hostEntityIds` becomes `host`.
fn entity_base(key: &str) -> String {
    let base = key
        .strip_suffix("EntityIds")
        .or_else(|| key.strip_suffix("EntityId"))
        .or_else(|| key.strip_suffix("Ids"))
        .or_else(|| key.strip_suffix("Id"))
        .unwrap_or(key);
    if base.is_empty() {
        "entity".into()
    } else {
        base.into()
    }
}

/// Every person id and entity-field id in the documents.
pub fn collect(docs: &[Value], entity_fields: &[&str]) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut persons = BTreeSet::new();
    let mut entities = BTreeSet::new();
    for d in docs {
        walk(d, entity_fields, &mut persons, &mut entities);
    }
    (persons, entities)
}

fn walk(
    v: &Value,
    entity_fields: &[&str],
    persons: &mut BTreeSet<String>,
    entities: &mut BTreeSet<String>,
) {
    match v {
        Value::Object(m) => {
            for (key, item) in m {
                if STAFF_FIELDS.contains(&key.as_str()) {
                    continue;
                }
                if key.ends_with(PERSON_LIST_SUFFIX) && item.is_array() {
                    persons.extend(strings(item));
                } else if is_person_key(key) && item.is_string() {
                    if let Some(s) = item.as_str() {
                        persons.insert(s.to_string());
                    }
                } else if entity_fields.contains(&key.as_str()) {
                    match item {
                        Value::String(s) => {
                            entities.insert(s.clone());
                        }
                        Value::Array(_) => entities.extend(strings(item)),
                        _ => {}
                    }
                } else {
                    walk(item, entity_fields, persons, entities);
                }
            }
        }
        Value::Array(a) => a
            .iter()
            .for_each(|x| walk(x, entity_fields, persons, entities)),
        _ => {}
    }
}

fn strings(v: &Value) -> impl Iterator<Item = String> + '_ {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_string))
}

/// The documents with every person id replaced.
pub fn rewrite(docs: &[Value], entity_fields: &[&str], drop: &[&str], r: &Resolved) -> Vec<Value> {
    docs.iter()
        .map(|d| rewrite_value(d, entity_fields, drop, r))
        .collect()
}

fn rewrite_value(v: &Value, entity_fields: &[&str], drop: &[&str], r: &Resolved) -> Value {
    match v {
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|x| rewrite_value(x, entity_fields, drop, r))
                .collect(),
        ),
        Value::Object(m) => {
            let mut out = Map::new();
            let mut added: Vec<(String, Value)> = Vec::new();
            for (key, item) in m {
                if drop.contains(&key.as_str()) || STAFF_FIELDS.contains(&key.as_str()) {
                    continue;
                }
                if key.ends_with(PERSON_LIST_SUFFIX) && item.is_array() {
                    let people: Vec<Value> = strings(item)
                        .map(|i| r.person(&i))
                        .filter(|p| !p["handle"].is_null())
                        .collect();
                    added.push((person_list_label(key), Value::Array(people)));
                } else if is_person_key(key) && (item.is_string() || item.is_null()) {
                    let person = match item.as_str() {
                        Some(i) if !i.is_empty() => r.person(i),
                        _ => Value::Null,
                    };
                    added.push((person_label(key), person));
                } else if entity_fields.contains(&key.as_str()) {
                    let base = entity_base(key);
                    match item {
                        Value::Array(_) => {
                            let ids: Vec<String> = strings(item).collect();
                            out.insert(
                                key.clone(),
                                Value::Array(
                                    ids.iter()
                                        .filter(|i| r.public_entities.contains(*i))
                                        .map(|i| json!(i))
                                        .collect(),
                                ),
                            );
                            let people: Vec<Value> = ids
                                .iter()
                                .filter(|i| !r.public_entities.contains(*i) && r.is_person(i))
                                .map(|i| r.person(i))
                                .collect();
                            if !people.is_empty() {
                                added.push((format!("{base}Persons"), Value::Array(people)));
                            }
                        }
                        Value::String(s) => {
                            if r.public_entities.contains(s) {
                                out.insert(key.clone(), item.clone());
                            } else {
                                out.insert(key.clone(), Value::Null);
                                if r.is_person(s) {
                                    added.push((format!("{base}Person"), r.person(s)));
                                }
                            }
                        }
                        other => {
                            out.insert(key.clone(), other.clone());
                        }
                    }
                } else {
                    out.insert(key.clone(), rewrite_value(item, entity_fields, drop, r));
                }
            }
            let names: HashSet<String> = added.iter().map(|(k, _)| k.clone()).collect();
            for (key, item) in added {
                // `ownerEntityId` beside `ownerPersonId` names the same person twice.
                if key.ends_with("Person") || key.ends_with("Persons") {
                    let cut = key.rfind("Person").unwrap_or(key.len());
                    if names.contains(&key[..cut]) {
                        continue;
                    }
                }
                out.entry(key).or_insert(item);
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn card(id: &str, handle: Option<&str>, restricted: bool) -> Option<Card> {
        Some(Card {
            id: id.into(),
            handle: handle.map(Into::into),
            avatar_url: Some(format!("https://img.example/{id}.png")),
            restricted,
        })
    }

    fn resolved() -> Resolved {
        let mut r = Resolved::default();
        r.cards
            .insert("p1".into(), card("p1", Some("tendai"), false));
        r.cards
            .insert("p2".into(), card("p2", Some("hidden"), true));
        r.cards.insert("p3".into(), card("p3", None, false));
        r.cards.insert("p4".into(), None);
        r.public_entities.insert("org1".into());
        r
    }

    #[test]
    fn a_person_is_a_handle_or_nobody_and_never_an_id() {
        let r = resolved();
        let p1 = r.person("p1");
        assert_eq!(p1["handle"], "tendai");
        // The avatar URL embeds the id, so it is withheld.
        assert_eq!(p1["image"], Value::Null);
        for id in ["p2", "p3", "p4", "unknown"] {
            let p = r.person(id);
            assert_eq!(p["handle"], Value::Null);
            assert_eq!(p["name"], ANONYMOUS_LABEL);
        }
    }

    #[test]
    fn a_person_field_becomes_the_person_and_the_id_goes() {
        let r = resolved();
        let doc = json!({
            "_id": "m1", "memberPersonId": "p1", "memberEntityId": "p1",
            "invitedByPersonId": "staff", "role": "member",
            "nested": [{"authorPersonId": "p4"}],
        });
        let out = rewrite(&[doc], &[], &["memberEntityId"], &r).remove(0);
        assert!(out.get("memberPersonId").is_none());
        assert!(out.get("memberEntityId").is_none());
        assert!(out.get("invitedByPersonId").is_none());
        assert_eq!(out["member"]["handle"], "tendai");
        assert_eq!(out["nested"][0]["author"]["handle"], Value::Null);
        assert!(!out.to_string().contains("\"p1\""));
        assert!(!out.to_string().contains("staff"));
    }

    #[test]
    fn an_owner_entity_is_kept_only_for_a_public_organisation() {
        let r = resolved();
        let org = json!({"ownerPersonId": "p1", "ownerEntityId": "org1"});
        let out = rewrite(&[org], &CIRCLE_ENTITY_FIELDS, &[], &r).remove(0);
        assert_eq!(out["ownerEntityId"], "org1");
        assert_eq!(out["owner"]["handle"], "tendai");
        // Person-owned: the entity id is the person, so it is withheld and named once.
        let own = json!({"ownerPersonId": "p1", "ownerEntityId": "p1"});
        let out = rewrite(&[own], &CIRCLE_ENTITY_FIELDS, &[], &r).remove(0);
        assert_eq!(out["ownerEntityId"], Value::Null);
        assert!(out.get("ownerPerson").is_none());
        assert_eq!(out["owner"]["handle"], "tendai");
        // An unknown entity id fails closed.
        let unknown =
            json!({"ownerEntityId": "mystery", "guardEntityIds": ["org1", "p1", "mystery"]});
        let out = rewrite(&[unknown], &CIRCLE_ENTITY_FIELDS, &[], &r).remove(0);
        assert_eq!(out["ownerEntityId"], Value::Null);
        assert_eq!(out["guardEntityIds"], json!(["org1"]));
        assert_eq!(out["guardPersons"][0]["handle"], "tendai");
    }

    #[test]
    fn nothing_resolved_means_everyone_is_anonymous() {
        let doc = json!({"ownerPersonId": "p1", "ownerEntityId": "org1"});
        let out = rewrite(&[doc], &CIRCLE_ENTITY_FIELDS, &[], &Resolved::default()).remove(0);
        assert_eq!(out["owner"]["handle"], Value::Null);
        assert_eq!(out["ownerEntityId"], Value::Null);
    }

    #[test]
    fn collect_finds_people_and_entity_ids_but_not_staff_fields() {
        let docs = vec![json!({
            "ownerPersonId": "p1", "ownerEntityId": "e1", "invitedByPersonId": "s",
            "mentionedPersonIds": ["p2", "p3"], "deep": {"personId": "p4"},
        })];
        let (p, e) = collect(&docs, &CIRCLE_ENTITY_FIELDS);
        assert_eq!(p.into_iter().collect::<Vec<_>>(), ["p1", "p2", "p3", "p4"]);
        assert_eq!(e.into_iter().collect::<Vec<_>>(), ["e1"]);
        assert_eq!(person_list_label("mentionedPersonIds"), "mentioned");
        assert_eq!(person_list_label("authorPersonIds"), "authors");
        assert_eq!(entity_base("hostEntityIds"), "host");
    }
}
