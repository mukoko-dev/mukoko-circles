//! A membership moves between states only by a compare-and-set on the state it was in, so a
//! retried request never counts twice. This is the decision
//! half: which transitions are allowed, what the row becomes, how `memberCount` moves and what the
//! history row says. The store runs the compare-and-set.

use serde_json::{json, Map, Value};

use super::wire::date;
use crate::{role_rank, Access};

/// `None` in a `from` list means "no membership row yet".
pub type From<'a> = &'a [Option<&'a str>];

pub const FROM_ANY: [Option<&str>; 6] = [
    None,
    Some("active"),
    Some("pending_approval"),
    Some("invited"),
    Some("left"),
    Some("removed"),
];
pub const FROM_FRESH: [Option<&str>; 3] = [None, Some("left"), Some("removed")];

/// Why a transition cannot be made. Each is the status and words the Python answered with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// 404: there is no row and the transition needs one.
    NoMembership,
    /// 409: the row is in a state this transition does not start from.
    Wrong { was: String, to: String },
    /// 409: the compare-and-set lost to a concurrent change.
    Changed,
}

impl Refusal {
    pub fn status(&self) -> u16 {
        match self {
            Refusal::NoMembership => 404,
            _ => 409,
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Refusal::NoMembership => "That person has no membership in this circle".into(),
            Refusal::Wrong { was, to } => {
                format!("This membership is {was}; it cannot become {to} from there")
            }
            Refusal::Changed => "This membership changed meanwhile; try again".into(),
        }
    }
}

/// One requested transition.
#[derive(Debug, Clone)]
pub struct Spec<'a> {
    pub to_state: &'a str,
    pub from_states: From<'a>,
    pub event: &'a str,
    pub actor: Option<&'a str>,
    pub role: Option<&'a str>,
    pub invited_by: Option<&'a str>,
    pub reason: Option<&'a str>,
}

/// What to do with the row that is there.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// Insert this new document.
    Insert(Value),
    /// `$set` these on the row, only if it is still in `before`.
    Update { before: String, set: Value },
}

/// Decides one transition over the current row (`status`, `role`, `_id`). `new_id` is the id of
/// a new row.
pub fn plan(
    circle_id: &str,
    person_id: &str,
    existing_status: Option<&str>,
    spec: &Spec<'_>,
    new_id: &str,
    now: u64,
) -> Result<Plan, Refusal> {
    let active = spec.to_state == "active";
    match existing_status {
        None => {
            if !spec.from_states.contains(&None) {
                return Err(Refusal::NoMembership);
            }
            Ok(Plan::Insert(json!({
                "_id": new_id,
                "_schemaVersion": crate::SCHEMA_VERSION,
                "circleId": circle_id,
                "memberPersonId": person_id,
                "memberEntityId": person_id,
                "role": spec.role.unwrap_or("member"),
                "membershipStatus": spec.to_state,
                "isActive": active,
                "invitedByPersonId": spec.invited_by,
                "joinedAt": date(now),
                "leftAt": Value::Null,
                "createdAt": date(now),
                "updatedAt": date(now),
            })))
        }
        Some(before) => {
            if !spec.from_states.contains(&Some(before)) {
                return Err(Refusal::Wrong {
                    was: before.to_string(),
                    to: spec.to_state.to_string(),
                });
            }
            let mut set = Map::new();
            set.insert("membershipStatus".into(), json!(spec.to_state));
            set.insert("isActive".into(), json!(active));
            set.insert("updatedAt".into(), date(now));
            if let Some(role) = spec.role {
                set.insert("role".into(), json!(role));
            }
            if let Some(by) = spec.invited_by {
                set.insert("invitedByPersonId".into(), json!(by));
            }
            if active && before != "active" {
                set.insert("joinedAt".into(), date(now));
                set.insert("leftAt".into(), Value::Null);
            }
            if before == "active" && !active {
                set.insert("leftAt".into(), date(now));
            }
            Ok(Plan::Update {
                before: before.to_string(),
                set: Value::Object(set),
            })
        }
    }
}

/// `memberCount` moves by one into or out of `active`, and by nothing otherwise.
pub fn member_delta(before: Option<&str>, to: &str) -> i64 {
    i64::from(to == "active") - i64::from(before == Some("active"))
}

/// The `membershipHistory` row of a change.
#[allow(clippy::too_many_arguments)]
pub fn history_row(
    id: &str,
    circle_id: &str,
    person_id: &str,
    event: &str,
    actor: Option<&str>,
    previous_role: Option<&str>,
    new_role: Option<&str>,
    reason: Option<&str>,
    now: u64,
) -> Value {
    json!({
        "_id": id,
        "_schemaVersion": crate::SCHEMA_VERSION,
        "circleId": circle_id,
        "memberPersonId": person_id,
        "actorPersonId": actor,
        "event": event,
        "previousRole": previous_role,
        "newRole": new_role,
        "reason": reason,
        "occurredAt": date(now),
        "createdAt": date(now),
    })
}

/// A target of a staff action must rank below the actor. `Err` is the 409 or 403 detail.
pub fn target_below(
    access: &Access,
    actor_person: &str,
    target_person: &str,
    target_status: Option<&str>,
    target_role: Option<&str>,
) -> Result<(), (u16, &'static str)> {
    if target_person == actor_person {
        return Err((409, "You cannot do this to yourself"));
    }
    let target_rank = if target_status == Some("active") {
        target_role.and_then(role_rank).unwrap_or(0)
    } else {
        0
    };
    if target_rank >= access.rank() {
        return Err((403, "You can only act on members ranked below you"));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn spec<'a>(to: &'a str, from: From<'a>) -> Spec<'a> {
        Spec {
            to_state: to,
            from_states: from,
            event: "joined",
            actor: Some("p1"),
            role: Some("member"),
            invited_by: None,
            reason: None,
        }
    }

    #[test]
    fn a_new_row_is_inserted_only_where_no_row_is_allowed() {
        let ok = plan("c", "p", None, &spec("active", &FROM_FRESH), "id1", 5).unwrap();
        let Plan::Insert(d) = ok else { panic!() };
        assert_eq!(d["membershipStatus"], "active");
        assert_eq!(d["isActive"], true);
        assert_eq!(d["role"], "member");
        assert_eq!(d["memberEntityId"], "p");
        let no = plan(
            "c",
            "p",
            None,
            &spec("removed", &[Some("active")]),
            "id1",
            5,
        );
        assert_eq!(no, Err(Refusal::NoMembership));
        assert_eq!(Refusal::NoMembership.status(), 404);
    }

    #[test]
    fn an_existing_row_moves_only_from_a_listed_state_and_says_so_otherwise() {
        let r = plan(
            "c",
            "p",
            Some("banned"),
            &spec("active", &FROM_FRESH),
            "x",
            9,
        );
        let e = r.unwrap_err();
        assert_eq!(
            e.detail(),
            "This membership is banned; it cannot become active from there"
        );
        assert_eq!(e.status(), 409);
        let Plan::Update { before, set } =
            plan("c", "p", Some("left"), &spec("active", &FROM_FRESH), "x", 9).unwrap()
        else {
            panic!()
        };
        assert_eq!(before, "left");
        assert_eq!(set["joinedAt"], date(9));
        assert_eq!(set["leftAt"], Value::Null);
        let Plan::Update { set, .. } = plan(
            "c",
            "p",
            Some("active"),
            &spec("removed", &[Some("active")]),
            "x",
            9,
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(set["leftAt"], date(9));
        assert!(set.get("joinedAt").is_none());
    }

    #[test]
    fn the_count_moves_only_across_active() {
        assert_eq!(member_delta(None, "active"), 1);
        assert_eq!(member_delta(Some("active"), "removed"), -1);
        assert_eq!(member_delta(Some("invited"), "active"), 1);
        assert_eq!(member_delta(Some("left"), "banned"), 0);
        assert_eq!(member_delta(Some("active"), "active"), 0);
    }

    #[test]
    fn a_target_must_rank_below_the_actor_and_not_be_the_actor() {
        let admin = Access {
            circle_id: "c".into(),
            circle_type: "public".into(),
            membership_status: Some("active".into()),
            membership_role: Some("admin".into()),
            org_role: None,
        };
        assert_eq!(
            target_below(&admin, "a", "a", None, None),
            Err((409, "You cannot do this to yourself"))
        );
        assert_eq!(
            target_below(&admin, "a", "b", Some("active"), Some("admin")),
            Err((403, "You can only act on members ranked below you"))
        );
        assert!(target_below(&admin, "a", "b", Some("active"), Some("moderator")).is_ok());
        // A banned or departed person has no rank to protect.
        assert!(target_below(&admin, "a", "b", Some("left"), Some("owner")).is_ok());
        assert!(target_below(&admin, "a", "b", None, None).is_ok());
    }
}
