//! Reader evidence for a container an owner records into (#16010).
//!
//! `self._seen.append(n + 1)` in an ordinary method, or `LOG.append(n + 1)`
//! on a module-level name in a top-level function, changes what the
//! container holds, not what the owner returns. A test that calls the owner
//! and pins its return value reaches it without observing the recorded
//! value, so a strong oracle on that result must not read as discrimination
//! of the edit. The state is observed only by a test that reads the
//! container or calls something that reads it.
//!
//! The gap is reported only when static evidence can list every reader.
//! Each condition that cannot be established keeps the existing verdict:
//!
//! - the changed line and the line it replaced both record into the same
//!   container, and neither recorded argument calls, assigns, awaits,
//!   yields, divides or subscripts, so the edit cannot change other state
//!   the result may carry or an exception a result pin would see;
//! - for `self.name`, the owner is an undecorated, non-dunder method of a
//!   class with no bases, keywords or decorators, so no inherited method
//!   reads the container, and the container is seeded in `__init__` by a
//!   fresh empty collection and nowhere outside a function body, so no
//!   caller holds an alias of it;
//! - for a module `NAME`, the owner is an undecorated top-level function and
//!   the only module-level mention is one unindented fresh seed
//!   (`LOG = []`);
//! - the owner names the container on the changed line only, never hands
//!   `self` on, and is not itself reached from a reader, so its result does
//!   not carry the state;
//! - no dunder method reads the container, since Python invokes those through
//!   syntax, and the file uses no dynamic attribute or global access;
//! - no oracle-eligible related test uses a fixture, a setup receiver or a
//!   value helper, inspects attributes by name (`vars(c)`), imports a reader
//!   under another name, lets a name it binds escape other than through an
//!   attribute access (`dump(c)`, `[c]`, `other = c`; a function in another
//!   module may read the container), calls a method of its own
//!   test class other than an assertion, or names the container or a reader.
//!
//! A single-underscore `self._name` is taken to be read only in its file. A
//! public `self.name` or any module-level name can be read by an importer,
//! so it also needs: no method of the class hands `self` on, the file is
//! not a package `__init__`, no module-level code or `def` header default
//! names the owner, its class or a reader, the owner reaches no call into
//! another module (whose functions may import the container lazily) and
//! calls, indexes or reads no attribute of a parameter, no
//! other production file imports the module (a plain import of
//! a parent package counts), no conftest that declares a fixture or hook
//! sits above any test, no related test uses a name it imports from any
//! module but the owner's, `pytest` or `unittest` (a helper module, or code
//! reaching the module through `sys.modules`), and no test, related or not,
//! names the container or a reader or imports the module, the container, a
//! reader, `*` or anything from a test directory (a `tests` or `test`
//! segment, or a directory that holds a test).
//!
//! A test that calls a reader keeps the existing verdict when that read
//! can distinguish the edit. For a private container, a direct
//! `len(self._name)` read, or a caller of such a reader, cannot confirm a
//! value edit that calls the same `append`, `appendleft` or `insert` on
//! both sides (#16569). A set's `add` can change the size through a value
//! collision. A derived argument such as `len(str(self._name))` can
//! observe the values, so neither is treated as this size-only gap.
//! Size-only inference also requires an unshadowed builtin `len`; opaque
//! module bindings, including wildcard imports, keep the existing verdict.
//!
//! Readers are found by whole-word name over the file's functions and methods
//! and closed over same-file callers. That over-approximates, which only
//! keeps the existing verdict more often.

mod receiver;
mod row_projection;

use super::PythonOwner;
use super::effect_alignment::self_attribute_mutation;
use super::module_constants::mentions_identifier;
use super::related_tests::PythonRelatedCandidate;
use super::static_limits::PythonStaticLimit;
use super::static_limits::is_simple_python_identifier;
use super::{PythonImport, PythonTest};
use crate::domain::{OwnerKind, StaticLimitKind};
use std::collections::BTreeSet;

/// Why a recorded-container edit is not discriminated.
pub(super) struct SelfContainerGap {
    pub(super) discriminator: String,
    pub(super) reason: String,
    /// The assertion to add, as one sentence.
    pub(super) advice: String,
}

pub(super) enum ContainerObservation {
    Gap(SelfContainerGap),
    Limited(PythonStaticLimit),
}

/// Fresh empty collections: a seed no caller can alias.
const FRESH_SEEDS: [&str; 7] = [
    "[]",
    "{}",
    "set()",
    "list()",
    "dict()",
    "deque()",
    "collections.deque()",
];

/// Spellings that read or write attributes by name, which a word search for
/// the container cannot follow.
const DYNAMIC_ACCESS: [&str; 6] = [
    "__dict__",
    "getattr",
    "setattr",
    "vars",
    "__getattr__",
    "globals",
];

/// The changed line: its new text, the text it replaced and its 1-based
/// line number.
pub(super) struct ChangedRecord<'a> {
    pub(super) text: &'a str,
    pub(super) old_text: Option<&'a str>,
    pub(super) line: usize,
}

pub(super) fn python_self_container_reader_gap(
    changed_record: &ChangedRecord<'_>,
    owner: &PythonOwner,
    owners: &[PythonOwner],
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    all_tests: &[PythonTest],
) -> Option<ContainerObservation> {
    let new_line = changed_record.text.trim();
    let old_line = changed_record.old_text?.trim();
    let line = changed_record.line;
    let recorded = recorded_container(new_line)?;
    let name = recorded.name();
    let owner_kind_fits = match recorded {
        Recorded::SelfAttr(_) => matches!(owner.owner_kind, Some(OwnerKind::Method)),
        Recorded::Module(_) => {
            matches!(owner.owner_kind, Some(OwnerKind::Function)) && owner.class_path.is_empty()
        }
    };
    if recorded_container(old_line) != Some(recorded)
        || new_line == old_line
        || !has_inert_argument(new_line)
        || !has_inert_argument(old_line)
        || name.starts_with("__")
        || !owner_kind_fits
        || !owner.decorators.is_empty()
        || is_dunder(&owner.name)
    {
        return None;
    }
    let owner_source = owner_source?;
    let lines: Vec<&str> = owner_source.lines().collect();
    let changed = line.checked_sub(1)?;
    if lines.get(changed).map(|text| text.trim()) != Some(new_line) {
        return None;
    }
    let functions: Vec<&PythonOwner> = owners
        .iter()
        .filter(|candidate| {
            candidate.file == owner.file
                && candidate.owner_kind.is_some()
                && !candidate.is_module_owner()
        })
        .collect();
    // The innermost class around the owner, and nothing between them.
    let class = match recorded {
        Recorded::SelfAttr(_) => {
            let class = owners
                .iter()
                .filter(|candidate| {
                    candidate.file == owner.file
                        && candidate.owner_kind.is_none()
                        && !candidate.is_module_owner()
                        && candidate.start_line < owner.start_line
                        && candidate.end_line >= owner.end_line
                })
                .max_by_key(|candidate| candidate.start_line)?;
            if !class.decorators.is_empty()
                || !is_baseless_class(lines.get(class.start_line.checked_sub(1)?)?.trim())
            {
                return None;
            }
            Some(class)
        }
        Recorded::Module(_) => {
            // A nested function's enclosing scope may hold the name.
            if functions.iter().any(|function| {
                function.start_line < owner.start_line && function.end_line >= owner.end_line
            }) {
                return None;
            }
            None
        }
    };
    if lines.iter().any(|text| {
        DYNAMIC_ACCESS
            .iter()
            .any(|word| mentions_identifier(text, word))
    }) {
        return None;
    }
    // The innermost function a line sits in.
    let function_at = |index: usize| {
        functions
            .iter()
            .filter(|function| index + 1 >= function.start_line && index < function.end_line)
            .max_by_key(|function| function.start_line)
            .copied()
    };
    let in_class = |function: &PythonOwner| {
        class.is_some_and(|class| {
            function.start_line > class.start_line && function.end_line <= class.end_line
        })
    };
    let spelled = recorded.spelled();
    let appends_to_private = !recorded.wide()
        && mutator_of(new_line, &spelled) == Some("append")
        && mutator_of(old_line, &spelled) == Some("append");
    let mut seeded = false;
    let mut has_seeded_prefix = false;
    let mut literal_instance_list = true;
    let mut readers = std::collections::BTreeSet::new();
    for (index, text) in lines.iter().enumerate() {
        if index == changed || !mentions_identifier(text, name) {
            continue;
        }
        let Some(function) = function_at(index) else {
            // Module code: only the single fresh seed of a module container.
            if matches!(recorded, Recorded::Module(_))
                && !seeded
                && !text.starts_with(char::is_whitespace)
                && is_fresh_seed(text, name)
            {
                seeded = true;
                continue;
            }
            return None;
        };
        if function.start_line == owner.start_line {
            // Another read in the owner can reach its result.
            return None;
        }
        if matches!(recorded, Recorded::SelfAttr(_))
            && function.name == "__init__"
            && in_class(function)
        {
            let seeded_prefix = appends_to_private && has_single_integer_seed(text, &spelled);
            if seeded_prefix || is_fresh_seed(text, &spelled) {
                if seeded && (has_seeded_prefix || seeded_prefix) {
                    return None;
                }
                // A same-spelled constructor such as list() can return shared
                // storage. Distinct receivers imply distinct literal lists only.
                literal_instance_list &= seeded_prefix || seed_value(text, &spelled) == Some("[]");
                has_seeded_prefix |= seeded_prefix;
                seeded = true;
                continue;
            }
        }
        if is_dunder(&function.name) {
            return None;
        }
        let _ = readers.insert(function.name.as_str());
    }
    if !seeded {
        return None;
    }
    let body = |function: &PythonOwner| {
        lines
            .iter()
            .skip(function.start_line)
            .take(function.end_line.saturating_sub(function.start_line))
    };
    // `self` handed on (`return self`, `notify(self)`) lets a caller read
    // the container without a method of this class. A public container can
    // be read by any holder of the instance, so no method may hand it on.
    let hands_self_on = |function: &PythonOwner| body(function).any(|text| names_bare_self(text));
    let handed = match recorded {
        Recorded::Module(_) => false,
        Recorded::SelfAttr(_) if recorded.wide() => functions
            .iter()
            .any(|function| in_class(function) && hands_self_on(function)),
        Recorded::SelfAttr(_) => hands_self_on(owner),
    };
    if handed {
        return None;
    }
    // `extend`, `extendleft` and `update` iterate their argument, which
    // consumes an iterator the method may still return or read.
    if consumes_argument(new_line, &recorded.spelled())
        || consumes_argument(old_line, &recorded.spelled())
    {
        let names: Vec<&str> = [new_line, old_line]
            .iter()
            .flat_map(|text| argument_names(text))
            .collect();
        let shared = (owner.start_line..owner.end_line.min(lines.len()))
            .filter(|index| *index != changed)
            .filter_map(|index| lines.get(index))
            .any(|text| names.iter().any(|name| mentions_identifier(text, name)));
        if shared {
            return None;
        }
    }
    loop {
        let more: Vec<&str> = functions
            .iter()
            .filter(|function| !readers.contains(function.name.as_str()))
            .filter(|function| {
                readers
                    .iter()
                    .any(|reader| body(function).any(|text| mentions_identifier(text, reader)))
            })
            .map(|function| function.name.as_str())
            .collect();
        if more.is_empty() {
            break;
        }
        readers.extend(more);
    }
    if readers.contains(owner.name.as_str()) || readers.iter().any(|reader| is_dunder(reader)) {
        return None;
    }
    if recorded.wide() {
        // `@register`, `atexit.register(dump)` or `__all__ = ["dump"]` at
        // module level runs or exports them outside every test, and so do
        // default values in a `def` header (`def f(v=dump()):`). A module
        // instance (`CLOCK = Clock()`) lets an importer reach a public
        // attribute without naming the owner.
        let class_name = class.map(|class| class.name.as_str());
        let names_them = |text: &str| {
            mentions_identifier(text, &owner.name)
                || class_name.is_some_and(|class| mentions_identifier(text, class))
                || readers
                    .iter()
                    .any(|reader| mentions_identifier(text, reader))
        };
        let module_code_names_them = lines.iter().enumerate().any(|(index, text)| {
            function_at(index).is_none()
                && class.is_none_or(|class| index + 1 != class.start_line)
                && names_them(text)
        }) || functions
            .iter()
            .any(|function| names_them(&header_defaults(&lines, function)));
        // A call into another module from the owner, or from a same-file
        // function it reaches, may read the container through an import
        // inside that module's functions, which no module-level import
        // fact lists. So may a callable or object the caller passes in
        // (`return sink()`, `sink.flush()`).
        let mut reached = std::collections::BTreeSet::from([owner.name.as_str()]);
        loop {
            let more: Vec<&str> = functions
                .iter()
                .filter(|function| !reached.contains(function.name.as_str()))
                .filter(|function| {
                    functions.iter().any(|caller| {
                        reached.contains(caller.name.as_str())
                            && body(caller).any(|text| mentions_identifier(text, &function.name))
                    })
                })
                .map(|function| function.name.as_str())
                .collect();
            if more.is_empty() {
                break;
            }
            reached.extend(more);
        }
        let calls_out = functions
            .iter()
            .filter(|function| reached.contains(function.name.as_str()))
            .any(|function| {
                body(function).any(|text| {
                    let code = text.trim_start();
                    code.starts_with("import ")
                        || code.starts_with("from ")
                        || function
                            .imports
                            .iter()
                            .any(|import| mentions_identifier(text, &import.alias))
                        || function
                            .parameters
                            .iter()
                            .filter(|parameter| !matches!(parameter.name.as_str(), "self" | "cls"))
                            .any(|parameter| uses_as_object(text, &parameter.name))
                })
            });
        if module_code_names_them
            || calls_out
            || !wide_container_is_unobserved(
                name,
                owner,
                owners,
                &readers,
                related_candidates,
                all_tests,
            )
        {
            return None;
        }
    }
    // A reader observes the recorded values when its body names the
    // container outside a direct `len(container)` projection, or when it
    // calls a reader that does. Every other reader observes only the size.
    let mut value_readers: std::collections::BTreeSet<&str> = readers
        .iter()
        .copied()
        .filter(|reader| {
            functions
                .iter()
                .filter(|function| function.name == *reader)
                .any(|function| body(function).any(|text| mentions_value(text, name, &spelled)))
        })
        .collect();
    loop {
        let more: Vec<&str> = readers
            .iter()
            .copied()
            .filter(|reader| !value_readers.contains(reader))
            .filter(|reader| {
                functions
                    .iter()
                    .filter(|function| function.name == *reader)
                    .any(|function| {
                        value_readers.iter().any(|value_reader| {
                            body(function).any(|text| mentions_identifier(text, value_reader))
                        })
                    })
            })
            .collect();
        if more.is_empty() {
            break;
        }
        value_readers.extend(more);
    }
    let size_only: std::collections::BTreeSet<&str> =
        readers.difference(&value_readers).copied().collect();
    // These sequence mutators add one value either way. A set's `add`
    // may instead collide with a value already present, changing its size.
    let cardinality_preserving = matches!(
        mutator_of(new_line, &spelled),
        Some("append" | "appendleft" | "insert")
    ) && mutator_of(new_line, &spelled)
        == mutator_of(old_line, &spelled);
    let size_only_is_sound = cardinality_preserving
        && !size_only.is_empty()
        && builtin_is_unshadowed(owner_source, "len");
    // When the only name a test uses is a plain reader returning a list
    // projection, inspect whether it consumes the return or discards it.
    // A discarded call could still raise or have effects through dispatch.
    let mut projections = BTreeSet::new();
    let mut unestablished_row_readers = std::collections::BTreeMap::new();
    if !recorded.wide() && cardinality_preserving {
        let row = (literal_instance_list && matches!(recorded, Recorded::SelfAttr(_)))
            .then(|| row_projection::AppendedRow::between(old_line, new_line))
            .flatten();
        let last = format!("return {spelled}[-1:]");
        let copy = format!("return {spelled}[:]");
        let single_statement = |function: &PythonOwner| {
            if !in_class(function) || !function.decorators.is_empty() {
                return None;
            }
            let mut statements = body(function)
                .map(|line| line.trim())
                .filter(|line| !line.is_empty() && !line.starts_with('#'));
            let statement = statements.next()?;
            statements.next().is_none().then_some(statement)
        };
        for reader in &value_readers {
            let mut definitions = functions.iter().copied().filter(|f| f.name == *reader);
            if definitions.clone().all(|function| {
                single_statement(function).is_some_and(|text| text == last || text == copy)
            }) {
                projections.insert(*reader);
            } else if let Some(function) = definitions.next()
                && definitions.next().is_none()
                && in_class(function)
                && function.decorators.is_empty()
                && let Some(slot) = row.as_ref().and_then(|row| {
                    row.unestablished_slot(
                        body(function)
                            .map(|line| line.trim())
                            .filter(|line| !line.is_empty() && !line.starts_with('#')),
                        name,
                    )
                })
            {
                unestablished_row_readers.insert(*reader, slot);
            }
        }
    }
    let mut discarded = false;
    let mut prefix_pin = false;
    let mut unestablished_slot = None;
    let mut slice_limit = None;
    let mut size_only_mentioned: Vec<&str> = Vec::new();
    let mut eligible = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .peekable();
    eligible.peek()?;
    for candidate in eligible {
        let test = candidate.test;
        let evidence = reader_evidence(test, &projections, has_seeded_prefix.then_some(name));
        let observed = evidence.body;
        discarded |= evidence.discarded_call;
        prefix_pin |= evidence.first_element;
        if !test.fixtures.is_empty()
            || !test.setup_receivers.is_empty()
            || !test.value_helpers.is_empty()
            || DYNAMIC_ACCESS
                .iter()
                .any(|word| mentions_identifier(&observed, word))
            || test.imports.iter().any(|import| {
                import.alias != import.imported && readers.contains(last_segment(&import.imported))
            })
            || test_local_escapes(&observed)
            || calls_own_helper_method(&observed)
            || mentions_identifier(&observed, name)
        {
            return None;
        }
        for reader in readers
            .iter()
            .copied()
            .filter(|reader| mentions_identifier(&observed, reader))
        {
            if let Some(slot) = unestablished_row_readers.get(reader) {
                unestablished_slot = Some((reader, *slot));
            } else if literal_instance_list
                && matches!(recorded, Recorded::SelfAttr(_))
                && projections.contains(reader)
                && let Some(limit) = receiver::slice_limit(test, owner, reader, owner_source)
            {
                slice_limit = Some((reader, limit));
            } else if size_only_is_sound && size_only.contains(reader) {
                size_only_mentioned.push(reader);
            } else {
                return None;
            }
        }
    }
    if let Some((reader, limit)) = slice_limit {
        let (evidence, missing) = match limit {
            receiver::SliceLimit::SeparateInstance => (
                "static_limit unsupported_syntax: recorded container read on a different instance",
                format!(
                    "The related test calls `{reader}` on a separately constructed instance. Static evidence cannot establish that this read observes what `{}` records on its receiver.",
                    owner.name
                ),
            ),
            receiver::SliceLimit::ReadBeforeChange => (
                "static_limit unsupported_syntax: recorded container read before the recording call",
                format!(
                    "The related test calls `{reader}` only before it calls `{}` on that instance. Static evidence cannot establish that a read observes what the call records.",
                    owner.name
                ),
            ),
            receiver::SliceLimit::NoElementComparison => (
                "static_limit unsupported_syntax: list slice assertion lacks an independent value comparison",
                format!(
                    "The related test checks the list returned by `{reader}` without comparing its recorded elements to an independent expectation. Static analysis cannot establish that the assertion distinguishes the edited value."
                ),
            ),
        };
        return Some(ContainerObservation::Limited(PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: evidence.into(),
            missing,
        }));
    }
    if let Some((reader, slot)) = unestablished_slot {
        let missing = match slot {
            row_projection::UnestablishedSlot::Unchanged(index) => format!(
                "The possible reader `{reader}` selects element {index} of the latest row in `{spelled}`. That element has the same expression in both versions. Static analysis cannot establish that the test observes the edited element."
            ),
            row_projection::UnestablishedSlot::Unresolved => format!(
                "The possible reader `{reader}` selects an element of `{spelled}`. Static analysis cannot resolve its index to an element changed by the append edit."
            ),
        };
        return Some(ContainerObservation::Limited(PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence:
                "static_limit unsupported_syntax: changed appended row element not established"
                    .into(),
            missing,
        }));
    }
    if has_seeded_prefix {
        // A nonempty seed only participates in the bounded first-element
        // check. Other tests of seeded containers retain their prior result.
        return prefix_pin.then(|| ContainerObservation::Limited(PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: "static_limit unsupported_syntax: first element of pre-seeded recorded list"
                .into(),
            missing: format!(
                "A related test compares the first element of `{spelled}` to an integer. The list starts with an element, and static analysis cannot establish that the appended value reaches index zero."
            ),
        }));
    }
    if discarded {
        return Some(ContainerObservation::Limited(PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: "static_limit unsupported_syntax: discarded recorded-value reader result"
                .into(),
            missing: format!(
                "A related test calls a reader of `{spelled}` and discards its return. Static analysis cannot establish that an exception or other effect of that call distinguishes the changed recorded value."
            ),
        }));
    }
    let read_by = if readers.is_empty() {
        "nothing in this file reads it".to_string()
    } else {
        format!(
            "it is read through {}",
            readers
                .iter()
                .map(|reader| format!("`{reader}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let reason = if size_only_mentioned.is_empty() {
        format!(
            "no related test reads `{spelled}` or calls a function that reads it ({read_by}), so the tests pin the result of `{}` without observing what it records",
            owner.name
        )
    } else {
        format!(
            "the related tests only observe the size of `{spelled}` through {}, and `{}` records one value either way, so that size does not distinguish what it records",
            size_only_mentioned
                .iter()
                .map(|reader| format!("`{reader}`"))
                .collect::<Vec<_>>()
                .join(", "),
            owner.name
        )
    };
    Some(ContainerObservation::Gap(SelfContainerGap {
        discriminator: format!("the values `{}` records in `{spelled}`", owner.name),
        reason,
        advice: format!(
            "After calling `{}`, assert the values `{spelled}` holds, not only its size.",
            owner.name
        ),
    }))
}

#[derive(Default)]
struct ReaderEvidence<'a> {
    body: std::borrow::Cow<'a, str>,
    discarded_call: bool,
    first_element: bool,
}

/// Exclude direct statements or operands that cannot observe a recorded value.
/// Nested assertions can be caught, so their messages remain potential oracles.
fn reader_evidence<'a>(
    test: &'a PythonTest,
    projections: &BTreeSet<&str>,
    seeded_prefix: Option<&str>,
) -> ReaderEvidence<'a> {
    use rustpython_parser::ast::{Constant, Expr, Ranged, Stmt};
    use std::borrow::Cow;

    let mut evidence = ReaderEvidence {
        body: Cow::Borrowed(test.body_text.as_str()),
        ..Default::default()
    };
    if !test.decorators.is_empty()
        || (!evidence.body.contains([',', '\'', '"'])
            && projections.is_empty()
            && seeded_prefix.is_none())
    {
        return evidence;
    }
    if let Some(statements) = super::source_utils::test_body(test) {
        // Work backwards so each range still addresses the parser's source.
        for (index, statement) in statements.iter().enumerate().rev() {
            let span = match statement {
                Stmt::Assert(assertion) => {
                    if let Some(msg) = &assertion.msg {
                        let span = msg.range();
                        evidence
                            .body
                            .to_mut()
                            .replace_range(usize::from(span.start())..usize::from(span.end()), " ");
                    }
                    if seeded_prefix
                        .is_some_and(|name| compares_first_element(&assertion.test, name))
                    {
                        evidence.first_element = true;
                        Some(assertion.test.range())
                    } else {
                        None
                    }
                }
                // A standalone string after the docstring position discards its
                // value. Keep f-strings, whose interpolations execute Python.
                Stmt::Expr(expr)
                    if index > 0
                        && matches!(&*expr.value, Expr::Constant(c) if matches!(c.value, Constant::Str(_))) =>
                {
                    Some(expr.range())
                }
                Stmt::Expr(expr) if discarded_projection(&expr.value, projections) => {
                    evidence.discarded_call = true;
                    Some(expr.range())
                }
                _ => None,
            };
            if let Some(span) = span {
                evidence
                    .body
                    .to_mut()
                    .replace_range(usize::from(span.start())..usize::from(span.end()), " ");
            }
        }
    }
    evidence
}

/// Only `name.container[0] == <literal int>` is a prefix-only assertion.
/// Comparisons that also consume the list or execute calls keep their evidence.
fn compares_first_element(expr: &rustpython_parser::ast::Expr, container: &str) -> bool {
    use rustpython_parser::ast::{CmpOp, Constant, Expr};
    let Expr::Compare(compare) = expr else {
        return false;
    };
    let Expr::Subscript(subscript) = compare.left.as_ref() else {
        return false;
    };
    let Expr::Attribute(attr) = subscript.value.as_ref() else {
        return false;
    };
    compare.ops.as_slice() == [CmpOp::Eq]
        && matches!(compare.comparators.as_slice(), [Expr::Constant(c)] if matches!(c.value, Constant::Int(_)))
        && matches!(subscript.slice.as_ref(), Expr::Constant(c) if matches!(&c.value, Constant::Int(i) if *i == 0.into()))
        && matches!(attr.value.as_ref(), Expr::Name(_))
        && attr.attr.as_str() == container
}

fn discarded_projection(expr: &rustpython_parser::ast::Expr, readers: &BTreeSet<&str>) -> bool {
    use rustpython_parser::ast::Expr;
    let Expr::Call(call) = expr else { return false };
    let Expr::Attribute(method) = call.func.as_ref() else {
        return false;
    };
    call.args.is_empty()
        && call.keywords.is_empty()
        && matches!(method.value.as_ref(), Expr::Name(_))
        && readers.contains(method.attr.as_str())
}

/// The mutator a recorded line calls on the exact container.
fn mutator_of<'a>(line: &'a str, container: &str) -> Option<&'a str> {
    line.split_once(&format!("{container}."))?
        .1
        .split_once('(')
        .map(|(mutator, _)| mutator)
}

/// Whether every `name` in `source` is the builtin. Shared binding facts refuse
/// local or module rebinding, parameter shadows and opaque wildcard imports.
pub(super) fn builtin_is_unshadowed(source: &str, name: &str) -> bool {
    use rustpython_parser::ast::{Mod, Ranged, Stmt};

    if super::related_tests::text_binds_name(source, name) {
        return false;
    }
    let Ok(Mod::Module(module)) =
        super::source_facts::parse_module_result(std::path::Path::new("<owner>"), source)
    else {
        return false;
    };
    if !super::module_constants::ModuleBindingFacts::of(source, &module.body).unbound(name) {
        return false;
    }
    let mut unshadowed = true;
    super::module_constants::visit_statements(&module.body, &mut |statement| {
        let (args, body, range) = match statement {
            Stmt::FunctionDef(function) => (&function.args, &function.body, function.range()),
            Stmt::AsyncFunctionDef(function) => (&function.args, &function.body, function.range()),
            _ => return,
        };
        let Some(text) = source.get(usize::from(range.start())..usize::from(range.end())) else {
            unshadowed = false;
            return;
        };
        if super::module_constants::function_bound_names(args, body, text)
            .is_none_or(|names| names.iter().any(|bound| bound == name))
        {
            unshadowed = false;
        }
    });
    unshadowed
}

/// Whether `text` names the container outside a direct `len(container)`.
/// Derived arguments such as `len(str(container))` may observe its values.
fn mentions_value(text: &str, name: &str, container: &str) -> bool {
    let mut rest = text;
    let mut stripped = String::with_capacity(text.len());
    while let Some(start) = rest.find("len(") {
        let before_ok = rest[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '.'));
        let args = &rest[start + 4..];
        if before_ok
            && let Some((argument, after)) = args.split_once(')')
            && argument.trim() == container
        {
            stripped.push_str(&rest[..start]);
            rest = after;
        } else {
            stripped.push_str(&rest[..start + 4]);
            rest = args;
        }
    }
    stripped.push_str(rest);
    mentions_identifier(&stripped, name)
}

/// What the changed line records into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recorded<'a> {
    /// `self.<attr>`: private when it starts with one underscore.
    SelfAttr(&'a str),
    /// A module-level name, as in `LOG.append(..)` or `_REGISTRY.add(..)`.
    Module(&'a str),
}

impl<'a> Recorded<'a> {
    fn name(self) -> &'a str {
        match self {
            Self::SelfAttr(name) | Self::Module(name) => name,
        }
    }

    fn spelled(self) -> String {
        match self {
            Self::SelfAttr(attr) => format!("self.{attr}"),
            Self::Module(name) => name.to_string(),
        }
    }

    /// Whether code outside this file may read the container: a public
    /// attribute through any holder of the instance, a module name through
    /// any importer of the module, even a single-underscore one.
    fn wide(self) -> bool {
        match self {
            Self::SelfAttr(attr) => !attr.starts_with('_'),
            Self::Module(_) => true,
        }
    }
}

fn recorded_container(line: &str) -> Option<Recorded<'_>> {
    if let Some(attr) = self_attribute_mutation(line) {
        return Some(Recorded::SelfAttr(attr));
    }
    module_name_mutation(line).map(Recorded::Module)
}

/// `NAME.append(..)` and the other in-place mutators, as a whole statement,
/// for a plain identifier `NAME`.
fn module_name_mutation(line: &str) -> Option<&str> {
    let (callee, _) = line.split_once('(')?;
    let (name, mutator) = callee.trim_end().split_once('.')?;
    (is_simple_python_identifier(name)
        && name != "self"
        && name != "cls"
        && matches!(
            mutator,
            "append" | "appendleft" | "extend" | "extendleft" | "insert" | "add" | "update"
        )
        && line.trim_end().ends_with(')'))
    .then_some(name)
}

/// Facts outside the owner's file that a public or module container needs
/// before its readers count as listed (see the module doc): the file is not
/// a package `__init__`, no other production file imports the module, no
/// related test uses a name from another module, no conftest declares a
/// fixture or hook above a test, and no test names the container or a
/// reader or imports the module, a reader, `*` or a test-directory module.
fn wide_container_is_unobserved(
    name: &str,
    owner: &PythonOwner,
    owners: &[PythonOwner],
    readers: &std::collections::BTreeSet<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    all_tests: &[PythonTest],
) -> bool {
    let Some(stem) = owner.file.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    // A package's `__init__` is imported by every import of the package.
    if stem == "__init__" {
        return false;
    }
    let owner_forms = module_forms(&owner.file);
    // A plain `import src` binds the package, and `src.lib.LOG` reaches the
    // module through it.
    let names_module = |import: &PythonImport| {
        import.imported == "*"
            || last_segment(&import.imported) == stem
            || last_segment(&import.source_module) == stem
            || (import.source_module.is_empty()
                && owner_forms
                    .iter()
                    .any(|form| form.starts_with(&format!("{}.", import.imported))))
    };
    if owners
        .iter()
        .filter(|other| other.file != owner.file)
        .any(|other| other.imports.iter().any(names_module))
    {
        return false;
    }
    // The dotted forms of every directory holding a test
    // (`src/pkg/tests`: `src.pkg.tests`, `pkg.tests`, `tests`).
    let test_dirs: std::collections::BTreeSet<String> = all_tests
        .iter()
        .filter_map(|test| test.file.parent())
        .filter(|dir| !dir.as_os_str().is_empty())
        .flat_map(|dir| module_forms(&dir.join("__init__.py")))
        .collect();
    let from_test_dir = |module: &str| {
        module
            .split('.')
            .any(|segment| matches!(segment, "tests" | "test"))
            || test_dirs
                .iter()
                .any(|dir| module.starts_with(&format!("{dir}.")))
    };
    let module_of = |import: &PythonImport| {
        if import.source_module.is_empty() {
            import.imported.clone()
        } else {
            import.source_module.clone()
        }
    };
    // A name a related test uses from a module other than the owner's, and
    // not from a test framework, may read the container: a helper module
    // beside the tests, or production code reaching the module by a spelling
    // no import names (`sys.modules["src.lib"]`).
    let foreign_use = |test: &PythonTest| {
        test.imports.iter().any(|import| {
            let module = module_of(import);
            let first = module.split('.').next().unwrap_or(&module);
            !owner_forms.contains(&module)
                && !matches!(first, "pytest" | "unittest")
                && mentions_identifier(&test.body_text, &import.alias)
        })
    };
    if related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .any(|candidate| foreign_use(candidate.test))
    {
        return false;
    }
    // A conftest fixture or hook may read the container around any test; a
    // module under a test directory (`tests.helpers`) may read it for any
    // test that imports from it.
    let names_record = |text: &str| {
        mentions_identifier(text, name)
            || readers
                .iter()
                .any(|reader| mentions_identifier(text, reader))
    };
    !all_tests.iter().any(|test| {
        let possible_read = names_record(&test.body_text)
            && (!related_candidates.iter().any(|candidate| {
                candidate.relation.uses_oracle()
                    && candidate.test.file == test.file
                    && candidate.test.line == test.line
            }) || names_record(&reader_evidence(test, &BTreeSet::new(), None).body));
        test.constant_rebinding.implicit_reach
            || possible_read
            || test.imports.iter().any(|import| {
                let module = module_of(import);
                import.imported == "*"
                    || last_segment(&import.imported) == stem
                    || last_segment(&import.imported) == name
                    || readers.contains(last_segment(&import.imported))
                    || from_test_dir(&module)
            })
    })
}

/// Dotted names under which a file can be imported: every suffix of its
/// path, without `.py` and without a trailing `__init__` (`src/pkg/lib.py`:
/// `src.pkg.lib`, `pkg.lib`, `lib`).
fn module_forms(file: &std::path::Path) -> Vec<String> {
    let mut parts: Vec<String> = file
        .with_extension("")
        .components()
        .filter_map(|part| part.as_os_str().to_str().map(str::to_string))
        .collect();
    if parts.last().is_some_and(|last| last == "__init__") {
        let _ = parts.pop();
    }
    (0..parts.len())
        .map(|start| parts[start..].join("."))
        .collect()
}

fn last_segment(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// The recorded argument only computes a value: no call, assignment
/// expression, `await` or `yield` that could change other state, and no
/// division, modulo or subscript whose exception (`10 // n` at `n == 0`,
/// `table[key]`) a result pin would observe.
fn has_inert_argument(line: &str) -> bool {
    let argument = line
        .split_once('(')
        .and_then(|(_, rest)| rest.rsplit_once(')'))
        .map_or("", |(argument, _)| argument);
    let subscripts = argument.match_indices('[').any(|(start, _)| {
        argument[..start]
            .chars()
            .next_back()
            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | ')' | ']'))
    });
    !argument.contains('(')
        && !argument.contains(":=")
        && !argument.contains('/')
        && !argument.contains('%')
        && !subscripts
        && !mentions_identifier(argument, "await")
        && !mentions_identifier(argument, "yield")
}

/// The text of a `def` header after its name, through the line that ends
/// with `:`: the parameters, whose default values run when the function is
/// defined.
fn header_defaults(lines: &[&str], function: &PythonOwner) -> String {
    let mut header = String::new();
    for text in lines.iter().skip(function.start_line.saturating_sub(1)) {
        let code = text.split('#').next().unwrap_or(text);
        header.push_str(code);
        header.push('\n');
        if code.trim_end().ends_with(':') {
            break;
        }
    }
    header
        .split_once('(')
        .map_or_else(String::new, |(_, rest)| rest.to_string())
}

/// Whether a name the test binds (`c = Clock(1)`, `with .. as c`,
/// `for c in ..`) escapes: any use other than its binding or an attribute
/// access (`c.tick(2)`) may hand it to a function this file cannot list,
/// as in `dump(c)`, `[c]`, `other = c` or `holder.c = c`.
fn test_local_escapes(body: &str) -> bool {
    let code_lines: Vec<&str> = body
        .lines()
        .map(|line| line.split('#').next().unwrap_or(line))
        .collect();
    let locals: Vec<&str> = code_lines
        .iter()
        .filter_map(|line| {
            let code = line.trim();
            if let Some((_, target)) = code.rsplit_once(" as ") {
                return Some(target.trim_end_matches(':').trim());
            }
            if let Some(rest) = code.strip_prefix("for ") {
                return rest.split_once(" in ").map(|(target, _)| target.trim());
            }
            let (target, value) = code.split_once('=')?;
            let target = target.split(':').next().unwrap_or(target).trim();
            (!value.starts_with('=')).then_some(target)
        })
        .filter(|name| is_simple_python_identifier(name))
        .collect();
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    locals.iter().any(|name| {
        code_lines.iter().any(|line| {
            line.match_indices(name).any(|(start, _)| {
                let before = &line[..start];
                let after = &line[start + name.len()..];
                if before
                    .chars()
                    .next_back()
                    .is_some_and(|ch| is_word(ch) || ch == '.')
                    || after.chars().next().is_some_and(is_word)
                {
                    return false;
                }
                let next = after.trim_start();
                let binding = (before.trim().is_empty()
                    && (next.starts_with(':')
                        || (next.starts_with('=') && !next.starts_with("=="))))
                    || before.trim_end().ends_with(" as")
                    || (before.trim() == "for" && next.starts_with("in "));
                !binding && !next.starts_with('.')
            })
        })
    })
}

/// Whether the test calls `self.name(..)` for a name that is not a
/// `unittest` assertion; such a helper may call a reader.
fn calls_own_helper_method(body: &str) -> bool {
    body.match_indices("self.").any(|(start, _)| {
        let rest = &body[start + "self.".len()..];
        let name_len = rest
            .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            .unwrap_or(rest.len());
        let name = &rest[..name_len];
        !name.is_empty()
            && !name.starts_with("assert")
            && !name.starts_with("fail")
            && rest[name_len..].starts_with('(')
    })
}

/// Whether `line` calls, indexes or reads an attribute of `name`
/// (`name(..)`, `name.x`, `name[..]`), any of which runs code the caller
/// chose.
fn uses_as_object(line: &str, name: &str) -> bool {
    let code = line.split('#').next().unwrap_or(line);
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    code.match_indices(name).any(|(start, _)| {
        let before = code[..start].chars().next_back();
        let after = code[start + name.len()..].trim_start();
        !before.is_some_and(|ch| is_word(ch) || ch == '.')
            && !after.starts_with(is_word)
            && (after.starts_with('(') || after.starts_with('.') || after.starts_with('['))
    })
}

/// Whether the recorded call iterates its argument.
fn consumes_argument(line: &str, container: &str) -> bool {
    let call = format!("{container}.");
    line.split_once(call.as_str())
        .and_then(|(_, rest)| rest.split_once('('))
        .is_some_and(|(mutator, _)| matches!(mutator, "extend" | "extendleft" | "update"))
}

/// The identifiers in the recorded call's argument.
fn argument_names(line: &str) -> impl Iterator<Item = &str> {
    line.split_once('(')
        .and_then(|(_, rest)| rest.rsplit_once(')'))
        .map_or("", |(argument, _)| argument)
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .filter(|word| is_simple_python_identifier(word))
}

fn is_dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

/// `self._name = []`, `NAME = []` or the same with an annotation
/// (`NAME: T = []`), with nothing after it but a comment.
fn is_fresh_seed(line: &str, target: &str) -> bool {
    seed_value(line, target).is_some_and(|value| FRESH_SEEDS.contains(&value))
}

fn seed_value<'a>(line: &'a str, target: &str) -> Option<&'a str> {
    let code = line.split('#').next()?.trim();
    let rest = code.strip_prefix(target)?.trim_start();
    let value = match rest.strip_prefix(':') {
        Some(annotated) => annotated.split_once('=')?.1,
        None => rest.strip_prefix('=')?,
    };
    Some(value.trim())
}

/// A single fresh list containing one decimal integer is definitely
/// nonempty immediately after initialization.
fn has_single_integer_seed(line: &str, target: &str) -> bool {
    let Some((lhs, rhs)) = line.split_once('=') else {
        return false;
    };
    lhs.trim() == target
        && rhs
            .trim()
            .strip_prefix('[')
            .and_then(|v| v.strip_suffix(']'))
            .is_some_and(|v| !v.trim().is_empty() && v.trim().bytes().all(|c| c.is_ascii_digit()))
}

/// Whether `line` names `self` other than as the receiver of an attribute.
fn names_bare_self(line: &str) -> bool {
    let code = line.split('#').next().unwrap_or(line);
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    code.match_indices("self").any(|(start, _)| {
        let before = code[..start].chars().next_back();
        let after = code[start + 4..].chars().next();
        !before.is_some_and(|ch| is_word(ch) || ch == '.')
            && !after.is_some_and(is_word)
            && after != Some('.')
    })
}

/// `class Name:`, `class Name():` or `class Name(object):`.
fn is_baseless_class(header: &str) -> bool {
    let Some(rest) = header.strip_prefix("class ") else {
        return false;
    };
    let rest = rest.split('#').next().unwrap_or(rest).trim();
    let Some(rest) = rest.strip_suffix(':') else {
        return false;
    };
    match rest.split_once('(') {
        None => is_simple_python_identifier(rest.trim()),
        Some((class, bases)) => {
            is_simple_python_identifier(class.trim())
                && matches!(
                    bases.trim().strip_suffix(')').map(str::trim),
                    Some("" | "object")
                )
        }
    }
}
