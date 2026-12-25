//! Shared validation for durable citation-name records (#146).
use super::rekey::DELETE_NAME_ROW;
#[cfg(feature = "fixtures")]
use crate::types::GraphSnapshot;
use crate::types::{ConceptName, RetiredAlias, StoreError};

/// Check a stored name against the current name rules. Both refusals name
/// the row (name, session, target node and keys), so an operator whose
/// session no longer loads can find it (#301), and the way out (#374):
/// `lambo provision` re-keys a name, except in a session it blocks, where
/// the operator removes one row.
pub(crate) fn validate_name(name: &ConceptName) -> Result<(), StoreError> {
    let expected = crate::graph::names::name_key(&name.name).map_err(|error| {
        StoreError::Invariant(format!(
            "concept name {:?} of session {} (bound to {}) has key {:?}, but the current \
             rule refuses the name: {error}. `lambo provision` cannot re-key it: with \
             every process on the store stopped, delete the row ({DELETE_NAME_ROW}), run \
             `lambo provision` again, and bind another name to the concept if you want one",
            name.name, name.session_id, name.node_id, name.name_key
        ))
    })?;
    if name.name_key != expected {
        return Err(StoreError::Invariant(format!(
            "concept name {:?} of session {} (bound to {}) has key {:?}, but the current \
             rule derives {:?}. Stop every process on the store and run `lambo provision`, \
             or `lambo provision --rekey` if it says that the keys already follow the rule. \
             If it reports the session as BLOCKED, delete the row of the name that gives way \
             ({DELETE_NAME_ROW}) and run it again",
            name.name, name.session_id, name.node_id, name.name_key, expected
        )));
    }
    Ok(())
}

pub(crate) fn validate_retired_alias(retired: &RetiredAlias) -> Result<(), StoreError> {
    if retired.session_id != retired.concept.session_id
        || retired.target == retired.concept.id
        || retired.edges.iter().any(|e| {
            e.session_id != retired.session_id
                || (e.source != retired.concept.id && e.target != retired.concept.id)
        })
    {
        return Err(StoreError::Invariant(
            "retired alias has an invalid session or target".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(any(
    feature = "store-sqlite",
    feature = "store-postgres",
    feature = "store-cockroach"
))]
pub(crate) fn decode_retired_alias(payload: &str) -> Result<RetiredAlias, StoreError> {
    let retired: RetiredAlias = serde_json::from_str(payload)
        .map_err(|e| StoreError::Invariant(format!("invalid retired alias payload: {e}")))?;
    validate_retired_alias(&retired)?;
    Ok(retired)
}

/// Validate durable identity metadata before importing an arbitrary snapshot.
#[cfg(feature = "fixtures")]
pub(crate) fn validate_snapshot(snapshot: &GraphSnapshot) -> Result<(), StoreError> {
    let mut keys = std::collections::HashSet::new();
    let mut retired_ids = std::collections::HashSet::new();
    for retired in &snapshot.retired_aliases {
        validate_retired_alias(retired)?;
        if retired.session_id != snapshot.session_id
            || !retired_ids.insert(retired.concept.id)
            || snapshot.concepts.iter().any(|c| c.id == retired.concept.id)
            || snapshot
                .interactions
                .iter()
                .any(|i| i.id == retired.concept.id)
        {
            return Err(StoreError::Invariant(
                "invalid or active retired alias in snapshot".into(),
            ));
        }
    }
    for name in &snapshot.names {
        validate_name(name)?;
        if name.session_id != snapshot.session_id
            || !keys.insert(&name.name_key)
            || retired_ids.contains(&name.node_id)
            || snapshot.interactions.iter().any(|i| i.id == name.node_id)
            || snapshot
                .concepts
                .iter()
                .any(|c| c.lookup_key() == name.name_key && c.id != name.node_id)
        {
            return Err(StoreError::Invariant(
                "invalid or conflicting concept name in snapshot".into(),
            ));
        }
    }
    Ok(())
}
