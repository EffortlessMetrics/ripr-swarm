//! Next steps for decorator families whose `decorator_indirection` limit the
//! generic advice ("test the undecorated function directly") does not fit
//! (#18099).
//!
//! The family only chooses the advice and, for model validators, which tests
//! reach the owner by construction. It never lifts the limit: a validator's
//! effect on the built model and a guard's effect on the response stay
//! unmodeled, so the finding remains `static_unknown`.

use super::PythonOwner;
use super::module_constants::ModuleBindingFacts;
use crate::domain::OwnerKind;
use rustpython_parser::ast::{Expr, Stmt};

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
const REQUEST_GUARDS: [&str; 12] = [
    "login_required",
    "permission_required",
    "user_passes_test",
    "staff_member_required",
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

/// A decorator that relaxes a request check rather than adding one:
/// `csrf_exempt`, `login_not_required`, `*_exempt`, `*_not_required`. Its
/// view accepts what the check would otherwise reject, so it gets its own
/// advice (review of #18590).
fn is_request_exemption(decorator: &str) -> bool {
    let name = last_segment(decorator);
    (name.len() > "_exempt".len() && name.ends_with("_exempt"))
        || (name.len() > "_not_required".len() && name.ends_with("_not_required"))
}

/// A view or permission decorator: a known name, `*_required` or `require_*`.
fn is_request_guard(decorator: &str) -> bool {
    let name = last_segment(decorator);
    REQUEST_GUARDS.contains(&name)
        || (name.len() > "_required".len() && name.ends_with("_required"))
        || (name.len() > "require_".len() && name.starts_with("require_"))
}

/// The class of a method owner whose pydantic validator identity
/// [`mark_pydantic_validators`] established.
pub(super) fn model_validator_class(owner: &PythonOwner) -> Option<&str> {
    (owner.pydantic_validator && !owner.class_path.is_empty()).then_some(owner.class_path.as_str())
}

/// Most same-module base classes followed from a validator's class to
/// `BaseModel`.
const MAX_BASE_DEPTH: usize = 4;

/// Modules whose validator decorators and `BaseModel` are pydantic's.
const PYDANTIC_MODULES: [&str; 2] = ["pydantic", "pydantic.v1"];

/// Marks each class-method owner whose validator decorator is pydantic's and
/// whose class is a pydantic model, read from the owner's module alone. Fails
/// closed: a decorator or base the module does not bind to a plain, unaliased
/// `pydantic` import, a name bound more than once, an attribute replacement,
/// a nested class or ancestry through another module leaves the flag `false`.
pub(super) fn mark_pydantic_validators(source: &str, body: &[Stmt], owners: &mut [PythonOwner]) {
    if !owners
        .iter()
        .any(|owner| owner.decorators.iter().any(|d| is_model_validator(d)))
    {
        return;
    }
    let facts = ModuleBindingFacts::of(source, body);
    for owner in owners.iter_mut() {
        owner.pydantic_validator = !owner.class_path.is_empty()
            && !owner.class_path.contains('.')
            && owner.decorators.iter().any(|decorator| {
                is_model_validator(decorator) && pydantic_name(decorator, body, &facts)
            })
            && derives_from_base_model(&owner.class_path, body, &facts, MAX_BASE_DEPTH);
    }
}

/// Whether dotted or bare `name` resolves to pydantic: `field_validator`
/// bound once by `from pydantic import field_validator`, or
/// `pydantic.field_validator` with `pydantic` bound once by `import pydantic`.
fn pydantic_name(name: &str, body: &[Stmt], facts: &ModuleBindingFacts) -> bool {
    match name.split_once('.') {
        Some((receiver, leaf)) => {
            !leaf.contains('.')
                && receiver == "pydantic"
                && facts.bound_once("pydantic")
                && !facts.may_assign_attribute(leaf)
                && body.iter().any(|stmt| match stmt {
                    Stmt::Import(import) => import
                        .names
                        .iter()
                        .any(|alias| alias.name.as_str() == "pydantic" && alias.asname.is_none()),
                    _ => false,
                })
        }
        None => {
            facts.bound_once(name)
                && body.iter().any(|stmt| match stmt {
                    Stmt::ImportFrom(import) => {
                        import.level.is_none_or(|level| level.to_u32() == 0)
                            && import
                                .module
                                .as_deref()
                                .is_some_and(|module| PYDANTIC_MODULES.contains(&module))
                            && import
                                .names
                                .iter()
                                .any(|alias| alias.name.as_str() == name && alias.asname.is_none())
                    }
                    _ => false,
                })
        }
    }
}

/// Whether top-level class `class`, bound once, has a base that is
/// pydantic's `BaseModel` or a same-module class that is (bounded depth).
fn derives_from_base_model(
    class: &str,
    body: &[Stmt],
    facts: &ModuleBindingFacts,
    depth: usize,
) -> bool {
    if depth == 0 || !facts.bound_once(class) {
        return false;
    }
    let Some(definition) = body.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(definition) if definition.name.as_str() == class => Some(definition),
        _ => None,
    }) else {
        return false;
    };
    definition.bases.iter().any(|base| match base {
        Expr::Name(name) if name.id.as_str() == "BaseModel" => {
            pydantic_name("BaseModel", body, facts)
        }
        Expr::Name(name) => derives_from_base_model(name.id.as_str(), body, facts, depth - 1),
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == "BaseModel"
                && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "pydantic")
                && pydantic_name("pydantic.BaseModel", body, facts)
        }
        _ => false,
    })
}

/// The domain `(cause, next step)` pair for `decorator` on `owner`, when its
/// family has advice of its own.
pub(super) fn decorator_guidance(
    decorator: &str,
    owner: &PythonOwner,
) -> Option<(&'static str, &'static str)> {
    if is_model_validator(decorator) && model_validator_class(owner).is_some() {
        Some(crate::domain::PYTHON_MODEL_VALIDATOR_LIMIT)
    } else if is_request_exemption(decorator) {
        Some(crate::domain::PYTHON_REQUEST_EXEMPTION_LIMIT)
    } else if is_request_guard(decorator) {
        Some(crate::domain::PYTHON_REQUEST_GUARD_LIMIT)
    } else if last_segment(decorator) == "property" && owner.owner_kind == Some(OwnerKind::Method) {
        Some(crate::domain::PYTHON_PROPERTY_LIMIT)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
