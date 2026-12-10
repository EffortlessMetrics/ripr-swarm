//! Next steps for decorator families whose `decorator_indirection` limit the
//! generic advice ("test the undecorated function directly") does not fit
//! (#18099).
//!
//! The family only chooses the advice and, for model validators, which tests
//! reach the owner by construction. It never lifts the limit: a validator's
//! effect on the built model and a guard's effect on the response stay
//! unmodeled, so the finding remains `static_unknown`.

use super::PythonOwner;

/// Pydantic v2 (`field_validator`, `model_validator`) and v1 (`validator`,
/// `root_validator`) validator decorators.
const MODEL_VALIDATORS: [&str; 4] = [
    "field_validator",
    "model_validator",
    "validator",
    "root_validator",
];

/// Class methods that run a pydantic model's validators. `model_construct`
/// and `construct` skip validation, so they are absent.
pub(super) const VALIDATING_CLASS_METHODS: [&str; 5] = [
    "model_validate",
    "model_validate_json",
    "model_validate_strings",
    "parse_obj",
    "parse_raw",
];

/// Request decorators named by Django, Flask extensions and common
/// application helpers (CTFd `admins_only`, healthchecks `authorize`).
const REQUEST_GUARDS: [&str; 13] = [
    "login_required",
    "permission_required",
    "user_passes_test",
    "staff_member_required",
    "csrf_exempt",
    "csrf_protect",
    "require_http_methods",
    "require_GET",
    "require_POST",
    "require_safe",
    "authorize",
    "admins_only",
    "authed_only",
];

fn last_segment(decorator: &str) -> &str {
    decorator.rsplit('.').next().unwrap_or(decorator)
}

fn is_model_validator(decorator: &str) -> bool {
    MODEL_VALIDATORS.contains(&last_segment(decorator))
}

/// A view or permission decorator: a known name, `*_required` or `require_*`.
fn is_request_guard(decorator: &str) -> bool {
    let name = last_segment(decorator);
    REQUEST_GUARDS.contains(&name)
        || (name.len() > "_required".len() && name.ends_with("_required"))
        || (name.len() > "require_".len() && name.starts_with("require_"))
}

/// The class of a method owner decorated as a model validator.
pub(super) fn model_validator_class(owner: &PythonOwner) -> Option<&str> {
    (!owner.class_path.is_empty()
        && owner
            .decorators
            .iter()
            .any(|decorator| is_model_validator(decorator)))
    .then_some(owner.class_path.as_str())
}

/// The domain `(cause, next step)` pair for `decorator` on `owner`, when its
/// family has advice of its own.
pub(super) fn decorator_guidance(
    decorator: &str,
    owner: &PythonOwner,
) -> Option<(&'static str, &'static str)> {
    if is_model_validator(decorator) && model_validator_class(owner).is_some() {
        Some(crate::domain::PYTHON_MODEL_VALIDATOR_LIMIT)
    } else if is_request_guard(decorator) {
        Some(crate::domain::PYTHON_REQUEST_GUARD_LIMIT)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
