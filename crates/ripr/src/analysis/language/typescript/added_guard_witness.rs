//! An exact assertion that only the code with an added guard can pass
//! (#12459).
//!
//! `if (input.startsWith("data:")) { return input; }` compares nothing at a
//! boundary, so the boundary readers cannot tie a test to it, and the finding
//! stayed weak after a correct test was added. This reader credits
//! `expect(withProtocol("data:x", "https://")).toBe("data:x")` when all of
//! these hold for that call:
//!
//! 1. The guard is a statement of the body, nothing before it is a `return`
//!    or `throw` the call can reach, and its condition holds for the literal arguments.
//! 2. The guard's block returns exactly the asserted literal.
//! 3. No exit of the function before the change can return that literal, so
//!    the assertion fails there. `exits` decides this per `return`.
//! 4. The assertion runs whenever its test runs (`test_run`).
//! 5. No other exit of the changed function can either. Without this an edit
//!    that also changes the rest of the function could supply the value, and
//!    the assertion would hold with the guard deleted.
//!
//! Anything unread grants nothing: an asynchronous or generator owner, a
//! method, a written or shadowed parameter, a condition the literals do not
//! decide, a loose or negated matcher, a wrapped result, or one old exit whose
//! value cannot be ruled out.

use super::*;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use exits::{Known, Reader, binds_undefined, is_reassigned, literal};
use test_run::Place;

mod exits;
mod test_run;

/// The changed file before and after the diff.
#[derive(Debug)]
pub(crate) struct ChangedModule {
    old_source: String,
    new_source: String,
}

impl ChangedModule {
    /// Both versions, when the diff adds a line that opens an `if`. `None`
    /// when it adds none, or when the diff and the file do not line up.
    pub(super) fn with_added_guard(new_source: &str, changed: &ChangedFile) -> Option<Self> {
        let opens_guard = |added: &ChangedLine| opens_if(&added.text);
        if !changed.added_lines.iter().any(opens_guard) {
            return None;
        }
        Some(Self {
            old_source: comment_whitespace_only::reconstruct_old_source(
                new_source,
                &changed.added_lines,
                &changed.removed_lines,
            )?,
            new_source: new_source.to_string(),
        })
    }
}

pub(super) fn opens_if(line: &str) -> bool {
    line.trim_start()
        .strip_prefix("if")
        .is_some_and(|rest| rest.trim_start().starts_with('('))
}

/// One strict assertion on the whole result of an owner call.
struct Pin {
    /// The position of its test among the related candidates.
    candidate: usize,
    arguments: Vec<String>,
    expected: String,
    place: Place,
    test_file: PathBuf,
}

/// The position in `candidates` of the first test whose exact assertion holds
/// only because of the guard that `line` adds.
pub(super) fn ts_added_guard_observer_index(
    module: &ChangedModule,
    line: usize,
    line_text: &str,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<usize> {
    if !opens_if(line_text)
        || !matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction
        )
        || replaces_string_methods(&module.new_source)
        || replaces_string_methods(&module.old_source)
        // A new function has no old version to compare with.
        || !module.old_source.contains(&owner.name)
    {
        return None;
    }
    let mut pins = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        if candidate.relation.uses_oracle() {
            collect_pins(
                index,
                candidate,
                owner,
                alias_map,
                workspace_root,
                &mut pins,
            );
        }
    }
    if pins.is_empty() {
        return None;
    }
    let old_source = module.old_source.clone();
    let name = owner.name.clone();
    parse_on_worker(
        &owner.file,
        &module.new_source,
        move |file, new_source, allocator| {
            let old_source: &str = allocator.alloc_str(&old_source);
            let parse = |source| {
                let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
                (parsed.errors.is_empty() && !parsed.panicked).then_some(parsed.program)
            };
            let new = parse(allocator.alloc_str(new_source))?;
            let old = parse(old_source)?;
            if [&new, &old]
                .iter()
                .any(|program| is_reassigned(program, &name) || binds_undefined(program))
            {
                return None;
            }
            pins.into_iter()
                .find(|pin| {
                    holds_only_with_guard(pin, &name, line, &old, &new, allocator)
                        && pin.place.always_runs(&pin.test_file, allocator)
                })
                .map(|pin| pin.candidate)
        },
    )
    .ok()
    .flatten()
}

/// Whether the source replaces a built-in method (`String.prototype.trim =`),
/// so that the reader's own reading of it would be wrong.
fn replaces_string_methods(source: &str) -> bool {
    source.contains("String.prototype")
}

fn holds_only_with_guard(
    pin: &Pin,
    name: &str,
    line: usize,
    old: &oxc_ast::ast::Program<'_>,
    new: &oxc_ast::ast::Program<'_>,
    allocator: &Allocator,
) -> bool {
    let known = |text: &str| {
        let text = allocator.alloc_str(text);
        let expression = Parser::new(allocator, text, SourceType::ts())
            .parse_expression()
            .ok()?;
        literal(&expression, text).or_else(|| match &expression {
            Expression::Identifier(id) => {
                pin.place
                    .constant(id.name.as_str(), &pin.test_file, allocator)
            }
            _ => None,
        })
    };
    let Some(expected) = known(&pin.expected) else {
        return false;
    };
    let arguments: Vec<Option<Known>> = pin.arguments.iter().map(|text| known(text)).collect();
    let read = |program, until| Reader::new(program, name, &arguments, until);
    let Some(after) = read(new, None) else {
        return false;
    };
    let Some(guard) = after.guard_on(line) else {
        return false;
    };
    // `s = s.trim()` after the guard does not change what the guard reads.
    read(new, Some(guard.span.end)).is_some_and(|entry| {
        entry.enters(guard)
            && entry
                .sole_value(&guard.consequent)
                .is_some_and(|value| value.is_same(&expected))
    }) && after.never_returns(&expected, Some(guard.span.start))
        && read(old, None).is_some_and(|before| before.never_returns(&expected, None))
}

/// The strict assertions of one related test on the whole result of a direct
/// call of the owner.
fn collect_pins(
    index: usize,
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    pins: &mut Vec<Pin>,
) {
    let test = candidate.test;
    if local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        || replaces_string_methods(&test.body_text)
    {
        return;
    }
    // The extracted assertion keeps no promise modifier, and the result of a
    // synchronous function satisfies neither. Trivia may follow the dot.
    let code: String = ts_mask_literals_and_comments(&test.body_text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if code.contains(".resolves") || code.contains(".rejects") {
        return;
    }
    // A followed re-export chain already ties the name to this owner.
    let followed = candidate.relation == TypeScriptRelationKind::ReExportChainFollowed;
    let bare_is_owner = test.imports_in_file.iter().any(|import| {
        !import.namespace
            && import.local == owner.name
            && import.imported.as_deref() == Some(owner.name.as_str())
            && (followed
                || import_source_matches_owner(
                    import,
                    &test.file,
                    owner,
                    alias_map,
                    workspace_root,
                ))
    });
    let receivers = unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
    let aliases = import_alias_owner_locals(test, owner, alias_map, workspace_root);
    let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
    for assertion in &test.assertions {
        let strict = matches!(
            assertion.matcher.as_str(),
            "toBe" | "toEqual" | "toStrictEqual"
        ) || assertion.compares_reference_identity;
        if !strict
            || !matches!(
                assertion.oracle_kind,
                OracleKind::ExactValue | OracleKind::WholeObjectEquality
            )
            || assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
            || assertion.mock_payload.is_some()
            || assertion.error_payload.is_some()
            || !observes_imported_owner_result(
                test,
                assertion,
                owner,
                &receivers,
                bare_is_owner,
                &aliases,
            )
        {
            continue;
        }
        // The extractor keeps `undefined` as text it does not read.
        let expected = assertion
            .expected_value_or_variant
            .as_ref()
            .or(assertion.dynamic_expected_text.as_ref());
        if let Some(expected) = expected
            && let Some(arguments) =
                ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
            && let Some(place) = Place::of(test, assertion)
        {
            pins.push(Pin {
                candidate: index,
                arguments,
                expected: expected.clone(),
                place,
                test_file: test.file.clone(),
            });
        }
    }
}
