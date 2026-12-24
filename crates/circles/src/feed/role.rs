//! Roles and ownership: what a change of role is called in the history, and what hands a circle
//! over.

use serde_json::{json, Value};

use crate::circle::wire::date;
use crate::role_rank;

/// `promoted` when the new role outranks the old (a missing old role ranks as a guest), else
/// `demoted`.
pub fn role_event(old: Option<&str>, new: &str) -> &'static str {
    let was = old.and_then(role_rank).unwrap_or(0);
    if role_rank(new).unwrap_or(0) > was {
        "promoted"
    } else {
        "demoted"
    }
}

/// The update that gives a membership its new role.
pub fn role_update(new_role: &str, at: u64) -> Value {
    json!({"$set": {"role": new_role, "updatedAt": date(at)}})
}

/// The update that hands a circle to `new_owner`. An organisation-owned circle stays the
/// organisation's (`org`): only the person holding the owner seat changes.
pub fn owner_update(new_owner: &str, org: Option<&str>, at: u64) -> Value {
    json!({"$set": {
        "ownerPersonId": new_owner,
        "ownerEntityId": org.unwrap_or(new_owner),
        "updatedAt": date(at),
    }})
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_higher_role_is_a_promotion_and_anything_else_a_demotion() {
        assert_eq!(role_event(Some("member"), "moderator"), "promoted");
        assert_eq!(role_event(Some("admin"), "member"), "demoted");
        assert_eq!(role_event(None, "member"), "promoted");
        assert_eq!(role_event(Some("owner"), "admin"), "demoted");
    }

    #[test]
    fn the_owner_update_keeps_an_organisation_as_the_owning_entity() {
        let u = owner_update("p2", Some("org1"), 7);
        assert_eq!(u["$set"]["ownerEntityId"], "org1");
        assert_eq!(u["$set"]["ownerPersonId"], "p2");
        assert_eq!(owner_update("p2", None, 7)["$set"]["ownerEntityId"], "p2");
    }
}
