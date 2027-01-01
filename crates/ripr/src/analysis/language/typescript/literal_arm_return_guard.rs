//! A changed literal return in one arm of a literal-return lookup (#15306).
//!
//! `switch (n) { case 1: return 'one'; case 2: return 'two'; default: return
//! 'other'; }` returns a distinct literal from each arm. Changing
//! `return 'one'` changes the owner's result only for the inputs that reach
//! that arm, and the owner can return `'one'` from no other statement. An
//! exact assertion whose expected value is another arm's result (`'two'`)
//! passes on both versions, so reach plus a strong oracle does not
//! discriminate the change: only an assertion that expects `'one'`, or the
//! arm's new literal, can. When another arm also returns the new literal, an
//! assertion expecting it is that arm's result only when its call's literal
//! inputs provably leave the changed arm closed (a readable `if` condition or
//! lone `case` label); a stacked label, `default` or unreadable selector
//! keeps the verdict.
//!
//! The #8569 guard-entry rule withdraws credit only when every call
//! provably leaves the arm untaken, which a computed discriminant
//! (`Math.round(bearing / 22.5)`) or an object argument never proves. This
//! rule reads the expected side instead. It only withdraws credit, and only
//! on proof: every strong assertion that observes an owner call must expect a
//! readable literal, an object literal or an array literal, and none may be
//! the changed arm's old or new result.
//!
//! The same proof holds for an early exit of an owner that computes its other
//! results (`if (n === 0) { return 0; } .. return total / n;`), for an old
//! literal another arm shares, and for an arm that now returns `undefined`. An
//! exact assertion that passes with another value did not return through the
//! changed line, unless the changed result came back into the call some other
//! way. The rule therefore needs three proofs: the owner cannot run itself
//! again ([`owner_cannot_reenter`]), every mention of the owner in the test
//! files is an import or a call this reader has read
//! ([`tests_only_make_read_calls`]), and nothing else can bring a test to the
//! owner ([`super::owner_load_paths`]).

use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Wrappers that let an owner's recorded source parse as a program: a
/// function or arrow declaration as-is, a class member inside a class body.
const WRAPPERS: [(&str, &str); 2] = [("", ""), ("class __ripr_owner__ {\n", "\n}")];

/// The changed arm: the literal it returned before the edit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LiteralArmReturn {
    pub(crate) old_value: ArmConstant,
    /// The old literal as written on the base side (`'NNE'`).
    pub(crate) old_text: String,
    /// The literal the changed arm returns after the edit. An exact
    /// assertion that expects it distinguishes the two versions when the
    /// call takes the changed arm.
    pub(crate) new_value: ArmConstant,
    /// Another arm also returns the new literal, so an assertion expecting
    /// it may observe that unchanged arm instead: it counts as another arm's
    /// result only when its call provably leaves the changed arm closed.
    pub(crate) new_value_shared: bool,
    /// The old literal is the changed arm's alone: every other return of the
    /// owner is a different scalar literal. Otherwise another return may
    /// compute its value or repeat the old literal, or the arm now returns
    /// `undefined`. Only the message differs.
    pub(crate) sole_literal: bool,
    /// The changed line and its text, to read the conditions that select it.
    pub(crate) line: usize,
    pub(crate) line_text: String,
}

/// `Some` when the changed line `line` is a one-line `return <literal>`
/// (semicolon optional) that returned another literal before the edit, and it
/// is one of at least two return statements at the owner's own function level.
pub(crate) fn literal_arm_return(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<LiteralArmReturn> {
    let old_text = returned_literal_text(old_line_text?)?;
    let new_text = returned_literal_text(line_text)?;
    let old_value = scalar_constant(old_text)?;
    let new_value = scalar_constant(new_text)?;
    // `undefined` is also what a body that falls off its end returns.
    if old_value == new_value || old_value == ArmConstant::Undefined {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let changed = line.checked_sub(owner.source_start_line())?;
    // The recorded text must hold the changed line at that offset; an owner
    // span that disagrees with its text names another line.
    if source.lines().nth(changed).map(str::trim) != Some(line_text.trim()) {
        return None;
    }
    let OwnerReturns {
        returns,
        binds_undefined,
        ..
    } = owner_returns(&owner.file, source)?;
    // `undefined` is an ordinary identifier: a parameter or a top-level
    // declaration may bind it, and the recorded source cannot prove which
    // one a `return undefined` reads. Decline only when such a binding is
    // established; otherwise an `undefined` return (or a bare `return;`) is an
    // unreadable other arm, not a scalar that disables the changed arm.
    if binds_undefined {
        return None;
    }
    let mut changed_seen = false;
    let mut new_value_shared = false;
    let mut sole_literal = new_value != ArmConstant::Undefined;
    for (return_line, value) in &returns {
        if *return_line == changed {
            if changed_seen || value.as_ref() != Some(&new_value) {
                return None;
            }
            changed_seen = true;
            continue;
        }
        match value {
            // A bare `return;` or a global `return undefined;` yields no
            // literal, so it cannot be the source of an assertion expecting
            // one and does not make the changed arm's old literal ambiguous.
            Some(ArmConstant::Undefined) => {}
            Some(value) if *value == new_value => new_value_shared = true,
            Some(value) => sole_literal &= *value != old_value,
            None => sole_literal = false,
        }
    }
    (changed_seen && returns.len() >= 2).then(|| LiteralArmReturn {
        old_value,
        old_text: old_text.to_string(),
        new_value,
        new_value_shared,
        sole_literal,
        line,
        line_text: line_text.to_string(),
    })
}

/// Whether a call with `arguments` provably leaves the changed arm closed:
/// some `if` / lone `case` condition the arm needs is provably unmet by the
/// call's literal inputs (the #8569 reader). Anything unreadable is `false`.
fn call_leaves_changed_arm(
    change: &LiteralArmReturn,
    owner: &TypeScriptOwner,
    arguments: &[String],
    test_file: &Path,
) -> bool {
    use super::guard_entry_guard::{
        CallInputs, call_excludes_arm, enclosing_conditions, parameter_defaults, parameter_shapes,
    };
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    let Some(conditions) = enclosing_conditions(
        source,
        owner.source_start_line(),
        change.line,
        &change.line_text,
    ) else {
        return false;
    };
    let (params, defaults, options) = if owner.params.is_empty() {
        let Some(shapes) = parameter_shapes(source) else {
            return false;
        };
        (shapes.names, shapes.defaults, shapes.options)
    } else {
        let Some(defaults) = parameter_defaults(source, &owner.params) else {
            return false;
        };
        (owner.params.clone(), defaults, Vec::new())
    };
    let inputs = CallInputs {
        owner_source: source,
        params: &params,
        defaults: &defaults,
        options: &options,
        arguments,
        test_file,
    };
    call_excludes_arm(&inputs, &conditions)
}

/// What the related assertions say about the changed arm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LiteralArmWitness {
    /// Some strong assertion expects the arm's old or new literal, or one this
    /// reader cannot rule out: keep the existing verdict.
    Kept,
    /// Every strong assertion on an owner call expects a readable literal and
    /// none is the arm's old or new result; the readable expected values, sorted.
    Unpinned(Vec<String>),
}

/// Whether some strong related assertion could pin the changed arm. Only
/// direct owner-call relations are read: a wrapper or entry could carry the
/// arm's result to an assertion under another expected value.
pub(crate) fn ts_literal_arm_witness(
    change: &LiteralArmReturn,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> LiteralArmWitness {
    let mut expected_values: Vec<String> = Vec::new();
    let mut read_calls = ReadCalls::new();
    // A recursive or re-exported owner can be re-entered with another input,
    // so a call that leaves the changed arm closed can still reach it through
    // the owner's own recursion. The shared-new-result exemption needs the
    // owner named once in its module, as `ts_unentered_guard` requires.
    let owner_reentrant = workspace_root
        .is_none_or(|root| !super::classifier::owner_module_names_owner_once(owner, root));
    if !workspace_root.is_some_and(|root| owner_cannot_reenter(owner, root)) {
        return LiteralArmWitness::Kept;
    }
    for candidate in candidates.iter().filter(|c| c.relation.uses_oracle()) {
        if !matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
                | TypeScriptRelationKind::ReExportChainFollowed
        ) || local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name)
        {
            return LiteralArmWitness::Kept;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(candidate.test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        for assertion in &candidate.test.assertions {
            // `expect(() => dir(3)).toThrow()` drops the call's result, so it
            // can neither see the changed value nor carry it anywhere.
            if discards_owner_result(assertion, &names) {
                read_calls.record(candidate.test, assertion, &names);
                continue;
            }
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                continue;
            }
            let expected = assertion
                .expected_value_or_variant
                .as_deref()
                .filter(|_| !assertion.has_dynamic_matcher_arg);
            let expected_value = expected.and_then(scalar_constant);
            let observed_arguments = ts_observed_owner_call_arguments(
                candidate.test,
                assertion,
                &names,
                owner,
                &receivers,
            );
            if observed_arguments.is_some() {
                read_calls.record(candidate.test, assertion, &names);
            }
            // A whole owner call compared with an object or array literal did
            // not return either scalar, whatever the literal holds. A literal
            // that names the owner is refused below with the other mentions.
            if assertion.oracle_kind == OracleKind::ExactValue
                && observed_arguments.is_some()
                && let Some(text) = assertion
                    .expected_value_or_variant
                    .as_deref()
                    .or(assertion.dynamic_expected_text.as_deref())
                    .and_then(composite_literal_label)
            {
                expected_values.push(text);
                continue;
            }
            // An exact scalar expectation of the new result on an owner call
            // is another arm's result only when another arm shares it and
            // the call provably leaves the changed arm closed.
            let new_result_of_another_arm = !owner_reentrant
                && expected_value.as_ref() == Some(&change.new_value)
                && change.new_value_shared
                && observed_arguments.as_deref().is_some_and(|arguments| {
                    call_leaves_changed_arm(change, owner, arguments, &candidate.test.file)
                });
            // An assertion anywhere that expects the old or the new result,
            // alone or inside a wrapping object, array or expression, may
            // observe the changed arm directly or through a local or a
            // wrapper, and then tells the versions apart: keep the verdict.
            let pinned = |value: &ArmConstant| {
                expected_value.as_ref() == Some(value)
                    || [
                        assertion.expected_value_or_variant.as_deref(),
                        assertion.dynamic_expected_text.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|text| mentions_constant(text, value))
            };
            // `assert.equal(f(''), 5)` also passes for `'5'`.
            let loosely_pinned = (assertion.loose_number_expected || assertion.loose_literal_pin)
                && expected_value.as_ref().is_none_or(|expected| {
                    [&change.old_value, &change.new_value].iter().any(|value| {
                        std::mem::discriminant(*value) != std::mem::discriminant(expected)
                    })
                });
            if loosely_pinned
                || pinned(&change.old_value)
                || (!new_result_of_another_arm && pinned(&change.new_value))
            {
                return LiteralArmWitness::Kept;
            }
            if observed_arguments.is_none() {
                // A member, transform or wrapper of the owner's result, or a
                // local (destructured, module-level or hook-assigned) that
                // may hold it, can observe the arm without spelling its old
                // result; this reader cannot rule that out, so any strong
                // assertion that is not a whole owner call keeps the verdict.
                return LiteralArmWitness::Kept;
            }
            // A snapshot, a structural matcher or a dynamic expected side on
            // the owner's result may hold the arm's result unread.
            let (Some(expected), Some(_)) = (expected, expected_value) else {
                return LiteralArmWitness::Kept;
            };
            if assertion.oracle_kind != OracleKind::ExactValue {
                return LiteralArmWitness::Kept;
            }
            expected_values.push(expected.trim().to_string());
        }
    }
    if expected_values.is_empty()
        || !workspace_root.is_some_and(|root| {
            tests_only_make_read_calls(owner, candidates, all_tests, &read_calls, root)
        })
    {
        return LiteralArmWitness::Kept;
    }
    expected_values.sort();
    expected_values.dedup();
    LiteralArmWitness::Unpinned(expected_values)
}

/// The finding line naming the unpinned arm: what the arm returned and the
/// results the exact assertions expect instead.
pub(crate) fn ts_literal_arm_unpinned_line(
    owner_name: &str,
    change: &LiteralArmReturn,
    expected: &[String],
) -> String {
    let only = if change.sole_literal { "only " } else { "" };
    format!(
        "No exact assertion on `{owner_name}` expects `{}`, the result {only}the changed arm returned; the exact assertions on `{owner_name}` expect other arms' results ({}).",
        change.old_text,
        expected
            .iter()
            .map(|value| format!("`{value}`"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Longest object or array literal the finding line repeats in full.
const COMPOSITE_LABEL_CHARS: usize = 40;

/// The label of an expected side that is one whole object or array literal:
/// its text when short and on one line, else its outer brackets. `None` for
/// anything else, including a literal with a member, call, cast or operator
/// after it (`["a"].length`), which may be a scalar.
fn composite_literal_label(text: &str) -> Option<String> {
    let text = text.trim();
    let close = match text.chars().next()? {
        '{' => '}',
        '[' => ']',
        _ => return None,
    };
    let masked = ts_mask_literals_and_comments(text);
    let mut depth = 0usize;
    for (at, c) in masked.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 && (c != close || at + c.len_utf8() != masked.len()) {
                    return None;
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    let short = text.chars().count() <= COMPOSITE_LABEL_CHARS && !text.contains('\n');
    Some(if short {
        text.to_string()
    } else if close == '}' {
        "{ .. }".to_string()
    } else {
        "[ .. ]".to_string()
    })
}

/// Whether `assertion` only checks that one owner call throws:
/// `expect(() => dir(3)).toThrow(..)`, the arrow holding that call alone.
fn discards_owner_result(assertion: &TypeScriptAssertion, names: &[&str]) -> bool {
    if !matches!(
        assertion.matcher.as_str(),
        "toThrow" | "toThrowError" | "throw" | "throws"
    ) {
        return false;
    }
    assertion
        .observed_expression
        .as_deref()
        .and_then(|observed| observed.trim().strip_prefix("()"))
        .and_then(|rest| rest.trim_start().strip_prefix("=>"))
        .map(str::trim)
        .is_some_and(|call| {
            names.iter().any(|name| {
                call.strip_prefix(name)
                    .is_some_and(|rest| ts_is_one_argument_list(rest.trim_start()))
            })
        })
}

/// The owner calls whose whole result a strong assertion observes, or that
/// are only checked to throw: for each test file, the distinct calls and the
/// names the file calls the owner by.
#[derive(Default)]
struct ReadCalls {
    calls: BTreeMap<PathBuf, BTreeSet<ReadCall>>,
    names: BTreeMap<PathBuf, BTreeSet<String>>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum ReadCall {
    /// A call written in the assertion, by its byte offset.
    At(usize),
    /// A call read out of table rows, by its line: every row reads the one
    /// call the callback holds.
    Line(usize),
    /// A local that holds the call's result, by the line of its test.
    Local(usize, String),
}

impl ReadCalls {
    fn new() -> Self {
        Self::default()
    }

    fn record(&mut self, test: &TypeScriptTest, assertion: &TypeScriptAssertion, names: &[&str]) {
        let observed = assertion
            .observed_expression
            .as_deref()
            .unwrap_or_default()
            .trim();
        // Several assertions on one local read one call, so a local counts
        // once for its test; a call in the assertion counts where it sits.
        let call = if !observed.contains('(') {
            ReadCall::Local(test.line, observed.to_string())
        } else if let Some(start) = assertion.observed_start {
            ReadCall::At(start as usize)
        } else {
            ReadCall::Line(assertion.line)
        };
        self.calls
            .entry(test.file.clone())
            .or_default()
            .insert(call);
        self.names
            .entry(test.file.clone())
            .or_default()
            .extend(names.iter().map(|name| (*name).to_string()));
    }

    /// How many of `file`'s owner calls were read. Tests that share one local
    /// read the call it was set from once, so a local counts at most as often
    /// as the file sets it.
    fn calls_in(&self, file: &Path, masked: &str) -> usize {
        let mut locals: BTreeMap<&str, usize> = BTreeMap::new();
        let mut calls = 0;
        for call in self.calls.get(file).into_iter().flatten() {
            match call {
                ReadCall::At(_) | ReadCall::Line(_) => calls += 1,
                ReadCall::Local(_, local) => *locals.entry(local.as_str()).or_default() += 1,
            }
        }
        calls
            + locals
                .into_iter()
                .map(|(local, tests)| tests.min(times_set(masked, local)))
                .sum::<usize>()
    }
}

/// How often masked source declares or assigns `local`.
fn times_set(masked: &str, local: &str) -> usize {
    masked
        .match_indices(local)
        .filter(|(at, _)| {
            let before = masked[..*at].trim_end();
            let after = masked[at + local.len()..].trim_start();
            ["const", "let", "var"]
                .iter()
                .any(|keyword| before.ends_with(keyword))
                || (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"))
        })
        .count()
}

/// Whether every mention of the owner in the test files is an import or a
/// call in `read`. Any other mention can carry the changed result to an
/// assertion under another value: a second call held in a local or a hook, a
/// helper or callback, an expected side built from the owner, or a check this
/// reader rates below strong. A file that names the owner without a related
/// test is refused too, and so is a load no call was read for
/// ([`super::owner_load_paths`]).
fn tests_only_make_read_calls(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    read: &ReadCalls,
    root: &Path,
) -> bool {
    let related: BTreeSet<&Path> = candidates
        .iter()
        .map(|candidate| candidate.test.file.as_path())
        .collect();
    let files: BTreeSet<&Path> = all_tests
        .iter()
        .map(|test| test.file.as_path())
        .chain(related.iter().copied())
        .collect();
    let counted = files.into_iter().all(|file| {
        let Some(source) = module_text(file, root).and_then(|text| as_extracted(file, text)) else {
            return false;
        };
        let mut names: BTreeSet<&str> = BTreeSet::from([owner.name.as_str()]);
        match read.names.get(file) {
            Some(locals) => names.extend(locals.iter().map(String::as_str)),
            // No call was read here, so the names it uses are not known.
            None if related.contains(file) => return false,
            None => {}
        }
        let names: Vec<&str> = names.into_iter().collect();
        let masked = ts_mask_literals_and_comments(&source);
        let mentions = super::symbol_key_clone_guard::ts_file_owner_mentions(
            &without_module_loads(&masked),
            &names,
        );
        mentions <= read.calls_in(file, &masked)
    });
    // The read calls may use the owner's own name as well as a local one.
    let read_names: BTreeMap<PathBuf, BTreeSet<String>> = read
        .names
        .iter()
        .map(|(file, names)| {
            let names = names.iter().cloned().chain([owner.name.clone()]).collect();
            (file.clone(), names)
        })
        .collect();
    counted && super::owner_load_paths::owner_is_loaded_only_by(owner, &read_names, root)
}

/// The test file as its assertions were read: calls of same-file assertion
/// helpers replaced by what the helpers run (#9636). `None` when a call of
/// such a helper stays as written, in a hook or with an argument that is not a
/// literal: it runs the owner with inputs nothing here has read.
fn as_extracted(file: &Path, text: String) -> Option<String> {
    use super::helper_inline::{inline_test_helpers, inlined_source_without_helpers};
    let inlined = parse_on_worker(file, &text, |file, text, allocator| {
        let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
        if !parsed.errors.is_empty() {
            return None;
        }
        Some(
            inline_test_helpers(&parsed.program.body, text)
                .map(|_| inlined_source_without_helpers(&parsed.program.body, text)),
        )
    })
    .ok()??;
    inlined.unwrap_or(Some(text))
}

fn module_text(file: &Path, root: &Path) -> Option<String> {
    let bytes = crate::analysis::committed_source::read_source_bytes(root, file).ok()??;
    super::decode_source_bytes(bytes).map(super::bounded_read::normalize_crlf)
}

/// `masked` without its static `import { .. } from ".."` statements that span
/// lines and its one-line `const .. = require("..")` statements, which name
/// the owner without calling it.
fn without_module_loads(masked: &str) -> String {
    let mut kept = String::with_capacity(masked.len());
    let mut lines = masked.lines();
    while let Some(line) = lines.next() {
        let statement = line.trim();
        if statement.starts_with("import ")
            && statement.contains('{')
            && !statement.contains('}')
            && !statement.contains(['(', ';'])
        {
            let mut clause = Vec::new();
            for next in lines.by_ref() {
                clause.push(next);
                if next.contains('}') {
                    break;
                }
            }
            let closes = clause
                .last()
                .and_then(|last| last.trim().strip_prefix('}'))
                .is_some_and(|rest| {
                    let rest = rest.trim().trim_end_matches(';');
                    rest.starts_with("from ") && !rest.contains([';', '('])
                });
            if !closes {
                for next in clause {
                    kept.push_str(next);
                    kept.push('\n');
                }
            }
            continue;
        }
        let required = ["const ", "let ", "var "]
            .iter()
            .any(|keyword| statement.starts_with(keyword))
            && statement.split_once('=').is_some_and(|(_, value)| {
                let value = value.trim().trim_end_matches(';');
                value.starts_with("require(")
                    && value.ends_with(')')
                    && value.matches('(').count() == 1
            });
        if !required {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    kept
}

/// Whether the owner provably cannot run itself again: its module names it
/// once beside its plain exports, a function expression's own name
/// (`const f = function fact() { .. }`) is not used. A cycle through another
/// module is `owner_load_paths`' to refuse.
/// Comments and strings do not count as code.
fn owner_cannot_reenter(owner: &TypeScriptOwner, root: &Path) -> bool {
    let (Some(module), Some(source)) = (
        super::classifier::owner_module_source(owner, root),
        owner.source_text.as_deref(),
    ) else {
        return false;
    };
    let masked = ts_mask_literals_and_comments(&module);
    let exported = super::owner_export_line::owner_export_line_mentions(&masked, &owner.name);
    if super::classifier::word_occurrences(&masked, &owner.name) != 1 + exported {
        return false;
    }
    let text = ts_mask_literals_and_comments(source);
    let head = text.split('{').next().unwrap_or_default();
    let inner_name = head
        .split_once("function")
        .and_then(|(_, rest)| {
            rest.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                .find(|word| !word.is_empty())
                .filter(|word| {
                    rest.split('(')
                        .next()
                        .is_some_and(|name| name.contains(word))
                })
        })
        .filter(|name| *name != owner.name);
    inner_name.is_none_or(|name| super::classifier::word_occurrences(&masked, name) == 1)
}

/// Whether expected-side source text spells `constant` anywhere: a quoted
/// string with its exact content, or a number, boolean or `null` token. The
/// sign is not part of a token, so a negative number is looked up without it.
fn mentions_constant(text: &str, constant: &ArmConstant) -> bool {
    match constant {
        ArmConstant::Text(inner) => ['\'', '"', '`']
            .iter()
            .any(|quote| text.contains(&format!("{quote}{inner}{quote}"))),
        ArmConstant::Number(value) if value.is_sign_negative() => {
            mentions_constant(text, &ArmConstant::Number(-value))
        }
        ArmConstant::Number(_) | ArmConstant::Boolean(_) | ArmConstant::Null => text
            .split(|c: char| !(crate::analysis::is_name_letter(c) || matches!(c, '.' | '_' | '$')))
            .filter_map(scalar_constant)
            .any(|token| token == *constant),
        ArmConstant::Undefined | ArmConstant::Member(_) => false,
    }
}

/// The returned literal text of a one-line `return <literal>` (an optional
/// trailing `;`), or `None`.
pub(super) fn returned_literal_text(line_text: &str) -> Option<&str> {
    let rest = line_text.trim().strip_prefix("return ")?.trim();
    let rest = rest.strip_suffix(';').unwrap_or(rest).trim_end();
    (!rest.is_empty()).then_some(rest)
}

/// A scalar literal (string, signed number, boolean, `null` or `undefined`),
/// never a member path whose value is unknown without the declaration.
pub(super) fn scalar_constant(text: &str) -> Option<ArmConstant> {
    // A BigInt (`5n`) reads as the number 5, but `5n !== 5`: its identity is
    // unproven here, so it is not a readable scalar.
    let trimmed = text.trim();
    if trimmed.ends_with('n') && trimmed.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
        return None;
    }
    // `-1` is as readable as `1`; `-x` and `--1` are not.
    if let Some(digits) = trimmed.strip_prefix('-') {
        return match parse_arm_constant(digits)? {
            ArmConstant::Number(value) if digits.starts_with(|c: char| c.is_ascii_digit()) => {
                Some(ArmConstant::Number(-value))
            }
            _ => None,
        };
    }
    match parse_arm_constant(text)? {
        ArmConstant::Member(_) => None,
        constant => Some(constant),
    }
}

/// The owner's own returns.
pub(super) struct OwnerReturns {
    /// Each as (0-based line within `source`, its value when a scalar
    /// literal).
    pub(super) returns: Vec<(usize, Option<ArmConstant>)>,
    /// A declaration or parameter in scope binds the name `undefined`.
    pub(super) binds_undefined: bool,
    /// The lines whose return stands in the block of a `try` with a `catch` or
    /// a `finally`: when its expression throws, the owner may still return.
    pub(super) guarded: Vec<usize>,
    /// Every name the owner binds, and once more for every write to it.
    pub(super) bound: Vec<String>,
}

/// Every return statement at the owner's own function level. `None` when the
/// owner does not parse, is a generator or a concise arrow, or declares no
/// function body this reader can locate.
pub(super) fn owner_returns(file: &Path, source: &str) -> Option<OwnerReturns> {
    for (prefix, suffix) in WRAPPERS {
        let wrapped = format!("{prefix}{source}{suffix}");
        let prefix_lines = prefix.matches('\n').count();
        let found = parse_on_worker(file, &wrapped, move |file, text, allocator| {
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut collector = ReturnCollector {
                text,
                newlines: text.match_indices('\n').map(|(offset, _)| offset).collect(),
                depth: 0,
                owners: 0,
                refused: false,
                returns: Vec::new(),
                binds_undefined: false,
                undefined_catches: Vec::new(),
                guarded_blocks: Vec::new(),
                guarded: Vec::new(),
            };
            oxc_ast_visit::Visit::visit_program(&mut collector, &parsed.program);
            if collector.refused || collector.owners != 1 {
                return None;
            }
            let mut bindings = super::pure_reads::Bindings::default();
            oxc_ast_visit::Visit::visit_program(&mut bindings, &parsed.program);
            let line_in_source = |line: usize| line.saturating_sub(prefix_lines);
            Some(OwnerReturns {
                returns: collector
                    .returns
                    .into_iter()
                    .map(|(line, value)| (line_in_source(line), value))
                    .collect(),
                binds_undefined: collector.binds_undefined,
                guarded: collector.guarded.into_iter().map(line_in_source).collect(),
                bound: bindings.names,
            })
        })
        .ok()
        .flatten();
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Collects the returns of the one outermost function (the owner), never
/// those of a nested function or class method, whose returns are its own.
struct ReturnCollector<'t> {
    text: &'t str,
    /// Byte offsets of every `\n`, built once so locating a return's line is
    /// a binary search instead of a rescan of the whole source per return.
    newlines: Vec<usize>,
    depth: usize,
    owners: usize,
    refused: bool,
    returns: Vec<(usize, Option<ArmConstant>)>,
    /// A declaration or parameter in scope binds the name `undefined`, so a
    /// `return undefined` may read it rather than the global.
    binds_undefined: bool,
    /// Spans of owner-level `catch` clauses whose parameter binds the name
    /// `undefined`. The binding is scoped to its clause, so only a `return
    /// undefined` inside one reads it; a return after the clause still reads
    /// the global (#15306 residual).
    undefined_catches: Vec<(u32, u32)>,
    /// Spans of the block of each `try`; the grammar gives every one a `catch`
    /// or a `finally`.
    guarded_blocks: Vec<(u32, u32)>,
    /// Lines of the returns inside one of them.
    guarded: Vec<usize>,
}

impl ReturnCollector<'_> {
    fn line_of(&self, offset: u32) -> usize {
        self.newlines
            .partition_point(|&newline| newline < offset as usize)
    }

    /// Whether a declaration or parameter in scope binds the name `undefined`.
    /// The AST sees through comments and formatting, so `const /* shadow */
    /// undefined` is caught where a source substring scan missed it.
    fn note_binding(&mut self, kind: oxc_ast::ast_kind::AstKind<'_>, owner_level: bool) {
        use oxc_ast::ast::ImportDeclarationSpecifier;
        use oxc_ast::ast_kind::AstKind;
        match kind {
            AstKind::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    if pattern_binds_undefined(&declarator.id) {
                        self.binds_undefined = true;
                    }
                }
            }
            AstKind::Function(function) => {
                if function
                    .id
                    .as_ref()
                    .is_some_and(|id| id.name.as_str() == "undefined")
                {
                    self.binds_undefined = true;
                }
                // Only the owner's own parameters shadow a return at its level.
                if owner_level
                    && function
                        .params
                        .items
                        .iter()
                        .any(|param| pattern_binds_undefined(&param.pattern))
                {
                    self.binds_undefined = true;
                }
            }
            AstKind::ArrowFunctionExpression(arrow)
                if owner_level
                    && arrow
                        .params
                        .items
                        .iter()
                        .any(|param| pattern_binds_undefined(&param.pattern)) =>
            {
                self.binds_undefined = true;
            }
            AstKind::Class(class)
                if class
                    .id
                    .as_ref()
                    .is_some_and(|id| id.name.as_str() == "undefined") =>
            {
                self.binds_undefined = true;
            }
            AstKind::CatchClause(catch) => {
                if let Some(param) = &catch.param
                    && pattern_binds_undefined(&param.pattern)
                {
                    self.undefined_catches
                        .push((catch.span.start, catch.span.end));
                }
            }
            AstKind::ImportDeclaration(import) => {
                for specifier in import.specifiers.iter().flatten() {
                    let local = match specifier {
                        ImportDeclarationSpecifier::ImportSpecifier(specifier) => &specifier.local,
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => {
                            &specifier.local
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
                            &specifier.local
                        }
                    };
                    if local.name.as_str() == "undefined" {
                        self.binds_undefined = true;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Whether a binding pattern binds the name `undefined`, through a plain
/// identifier, destructuring, a default or a rest element.
fn pattern_binds_undefined(pattern: &oxc_ast::ast::BindingPattern<'_>) -> bool {
    use oxc_ast::ast::BindingPattern;
    match pattern {
        BindingPattern::BindingIdentifier(id) => id.name.as_str() == "undefined",
        BindingPattern::ObjectPattern(object) => {
            object
                .properties
                .iter()
                .any(|property| pattern_binds_undefined(&property.value))
                || object
                    .rest
                    .as_ref()
                    .is_some_and(|rest| pattern_binds_undefined(&rest.argument))
        }
        BindingPattern::ArrayPattern(array) => {
            array.elements.iter().flatten().any(pattern_binds_undefined)
                || array
                    .rest
                    .as_ref()
                    .is_some_and(|rest| pattern_binds_undefined(&rest.argument))
        }
        BindingPattern::AssignmentPattern(assignment) => pattern_binds_undefined(&assignment.left),
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for ReturnCollector<'_> {
    fn enter_node(&mut self, kind: oxc_ast::ast_kind::AstKind<'a>) {
        use oxc_ast::ast_kind::AstKind;
        if self.depth <= 1 {
            self.note_binding(kind, self.depth == 0);
        }
        if let AstKind::TryStatement(statement) = kind {
            self.guarded_blocks
                .push((statement.block.span.start, statement.block.span.end));
        }
        let refused = match kind {
            AstKind::Function(function) => function.generator || function.body.is_none(),
            AstKind::ArrowFunctionExpression(arrow) => arrow.expression,
            _ => return,
        };
        if self.depth == 0 {
            self.owners += 1;
            self.refused |= refused;
        }
        self.depth += 1;
    }

    fn leave_node(&mut self, kind: oxc_ast::ast_kind::AstKind<'a>) {
        use oxc_ast::ast_kind::AstKind;
        if matches!(
            kind,
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
        ) {
            self.depth = self.depth.saturating_sub(1);
        }
    }

    fn visit_return_statement(&mut self, it: &oxc_ast::ast::ReturnStatement<'a>) {
        if self.depth != 1 {
            return;
        }
        let line = self.line_of(it.span.start);
        let inside = |&(start, end): &(u32, u32)| start <= it.span.start && it.span.end <= end;
        if self.guarded_blocks.iter().any(inside) {
            self.guarded.push(line);
        }
        // A return spanning several lines is not a one-line literal arm.
        let value = match &it.argument {
            // A bare `return;` reads no identifier, so a catch binding the
            // name `undefined` cannot change what it returns.
            None => Some(ArmConstant::Undefined),
            // Inside a catch clause that binds `undefined`, the identifier
            // reads the caught value: unreadable, so the rule declines.
            Some(oxc_ast::ast::Expression::Identifier(id))
                if id.name.as_str() == "undefined"
                    && self
                        .undefined_catches
                        .iter()
                        .any(|&(start, end)| start <= it.span.start && it.span.end <= end) =>
            {
                None
            }
            Some(argument) => {
                let span = argument.span();
                let one_line = self.line_of(span.start) == self.line_of(span.end);
                self.text
                    .get(span.start as usize..span.end as usize)
                    .filter(|_| one_line)
                    .and_then(scalar_constant)
            }
        };
        self.returns.push((line, value));
    }
}
