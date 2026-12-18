//! `edit.apply` (protocol 1.163, ADR-0052 decision 7, ADR-0268): several undoable
//! scene edits, applied in order, all or none, recorded as one undo step named by the
//! call.
//!
//! Each operation runs as the single call would: the API thread's admission checks
//! for the caller ([`rbs_api::ui::authorize_engine`]: scope, permission, network and
//! location fields), then [`ControlTarget::handle_as`] (on-air, text file, local-only).
//! Gestures are cleared, so no edit joins or arms a later step. While the list runs,
//! [`Host::apply`] waits and the operations record into a history of their own; then
//! the collection runs once, their records join one step of the user's history, or on a
//! refusal (a panic included) the collection and the history are put back as they were.

use super::*;
use rbs_api::request::{
    EDIT_APPLY_MAX_LABEL, EDIT_APPLY_MAX_OPERATIONS, EDIT_APPLY_METHODS, EditApplied, EditApply,
    EditOperation, resolve_references,
};
use serde_json::Value;

fn invalid(text: impl Into<String>) -> ApiError {
    ApiError::new(ErrorKind::InvalidParams, text)
}

/// Checks what can be checked before anything is applied: the label, the number of
/// operations and that each names a method of the list.
fn check_list(p: &EditApply) -> Result<(), ApiError> {
    let label = p.label.trim();
    if label.is_empty() || p.label.chars().count() > EDIT_APPLY_MAX_LABEL {
        return Err(invalid(format!(
            "`label` must be 1 to {EDIT_APPLY_MAX_LABEL} characters"
        )));
    }
    if p.operations.is_empty() || p.operations.len() > EDIT_APPLY_MAX_OPERATIONS {
        return Err(invalid(format!(
            "`operations` must hold 1 to {EDIT_APPLY_MAX_OPERATIONS} requests"
        )));
    }
    for (i, op) in p.operations.iter().enumerate() {
        if !EDIT_APPLY_METHODS.contains(&op.method.as_str()) {
            return Err(at_operation(
                invalid(format!(
                    "{:?} is not an undoable scene edit `edit.apply` takes",
                    op.method
                )),
                i,
                &op.method,
            ));
        }
    }
    Ok(())
}

/// `e`, said to come from operation `index`: `data.operation` beside its own data.
fn at_operation(mut e: ApiError, index: usize, method: &str) -> ApiError {
    e.message = format!("operation {index} ({method}): {}", e.message);
    e.data
        .get_or_insert_with(serde_json::Map::new)
        .insert("operation".into(), Value::from(index));
    e
}

/// The command of one operation, its references resolved against `results` and its
/// gesture cleared.
fn command_of(op: EditOperation, results: &[Value]) -> Result<rbs_api::Command, ApiError> {
    let mut params = op.params.unwrap_or_default();
    resolve_references(&mut params, results).map_err(|r| invalid(r.0))?;
    let wire = serde_json::json!({ "method": op.method, "params": Value::Object(params) });
    let mut command = match serde_json::from_value::<rbs_api::Request>(wire) {
        Ok(rbs_api::Request::Command(c)) => c,
        Ok(_) => return Err(invalid("not a scene edit")),
        Err(e) => return Err(invalid(e.to_string())),
    };
    if let Some(gesture) = gesture_of(&mut command) {
        *gesture = 0;
    }
    Ok(command)
}

impl ApiTarget<'_> {
    /// Answers `edit.apply` for `caller`.
    pub(super) fn edit_apply(
        &mut self,
        caller: &rbs_api::Caller,
        p: EditApply,
        events: &mut EventPublisher,
    ) -> Result<Response, ApiError> {
        check_list(&p)?;
        let label = p.label.trim().to_owned();
        let collection = self.host.collection.clone();
        let history = std::mem::replace(&mut self.host.edits.history, History::unbounded());
        self.host.edits.deferring_apply = true;
        let ran = rbs_crash::contain(|| self.operations(caller, p.operations, events));
        self.host.edits.deferring_apply = false;
        let batch = std::mem::replace(&mut self.host.edits.history, history);
        let answer = ran.unwrap_or_else(|_| {
            self.host.caught = true;
            Err(ApiError::new(ErrorKind::Internal, rbs_crash::CAUGHT_TEXT))
        });
        match answer {
            Ok(results) => {
                self.host
                    .edits
                    .history
                    .record(EditKind::Apply, &label, 0, batch.into_records());
                self.settle(events);
                Ok(Response::EditApplied(EditApplied { results }))
            }
            Err(e) => {
                // A replaced collection is a new epoch: caches and the autosave stamp
                // taken while the list ran never match it.
                self.host.note_collection();
                self.host.collection = collection;
                self.settle(events);
                Err(e)
            }
        }
    }

    /// Runs `operations` in order; the first refusal stops them.
    fn operations(
        &mut self,
        caller: &rbs_api::Caller,
        operations: Vec<EditOperation>,
        events: &mut EventPublisher,
    ) -> Result<Vec<Value>, ApiError> {
        let mut results = Vec::with_capacity(operations.len());
        for (i, op) in operations.into_iter().enumerate() {
            let method = op.method.clone();
            let answer = command_of(op, &results)
                .and_then(|command| {
                    rbs_api::ui::authorize_engine(caller, &command)?;
                    self.handle_as(caller, command, events)
                })
                .and_then(|r| serde_json::to_value(r).map_err(|e| invalid(e.to_string())))
                .map_err(|e| at_operation(e, i, &method))?;
            results.push(answer);
        }
        Ok(results)
    }

    /// Runs the collection as it is now and publishes it, the history included, with
    /// the request's event publisher.
    fn settle(&mut self, events: &mut EventPublisher) {
        let notify = self.notify;
        std::mem::swap(&mut self.host.events, events);
        let host = &mut *self.host;
        if rbs_crash::contain(|| host.apply(notify)).is_err() {
            self.host.caught = true;
        }
        std::mem::swap(&mut self.host.events, events);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn op(method: &str, params: Value) -> EditOperation {
        EditOperation {
            method: method.into(),
            params: params.as_object().cloned(),
        }
    }

    #[test]
    fn listed_methods_are_control_edits() {
        for m in EDIT_APPLY_METHODS {
            assert_eq!(
                rbs_api::request::method_effect(m),
                Some(rbs_api::request::Effect::Edit),
                "{m}"
            );
            assert_eq!(
                rbs_api::request::method_scope(m),
                Some(Some(rbs_api::Scope::Control)),
                "{m}"
            );
        }
        assert!(!EDIT_APPLY_METHODS.contains(&"edit.apply"));
    }

    #[test]
    fn the_list_is_checked_before_anything_is_applied() {
        let list = |label: &str, ops: Vec<EditOperation>| EditApply {
            label: label.into(),
            operations: ops,
        };
        let add = || op("scene.add", json!({}));
        assert!(check_list(&list("Interview", vec![add()])).is_ok());
        assert!(check_list(&list("  ", vec![add()])).is_err());
        assert!(check_list(&list(&"x".repeat(101), vec![add()])).is_err());
        assert!(check_list(&list("Interview", vec![])).is_err());
        assert!(check_list(&list("Interview", vec![add(); 65])).is_err());
        let e = check_list(&list(
            "Interview",
            vec![add(), op("record.start", json!({}))],
        ))
        .unwrap_err();
        assert_eq!(e.kind, ErrorKind::InvalidParams);
        assert_eq!(
            e.data.and_then(|d| d.get("operation").cloned()),
            Some(json!(1))
        );
        let nested = list("x", vec![op("edit.apply", json!({}))]);
        assert!(check_list(&nested).is_err());
    }

    #[test]
    fn an_operation_becomes_its_command_with_references_resolved() {
        let c = command_of(
            op(
                "scene.rename",
                json!({"scene": {"$from": 0, "field": "scene"}, "name": "B"}),
            ),
            &[json!({"scene": 9})],
        )
        .unwrap();
        assert_eq!(c.method(), "scene.rename");
        assert_eq!(c.params_json()["scene"], json!(9));
        assert!(command_of(op("scene.rename", json!({"bogus": 1})), &[]).is_err());
        // A gesture never joins or arms a step outside the list.
        let c = command_of(
            op(
                "item.set_box",
                json!({"source": 1, "position": [0, 0], "size": [1, 1], "gesture": 7}),
            ),
            &[],
        )
        .unwrap();
        assert_eq!(c.params_json().get("gesture"), None);
    }
}
