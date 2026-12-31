//! RIPR-SPEC-0247 rule 2, typed amendment: loose `==` equality against `0`
//! or `1` pins an owner declared to return `number`.
//!
//! Rule 2 leaves `assert.equal(x, 1)` weak because `true == 1` and
//! `"1" == 1`. Those coercions need a non-number on the left. When the owner
//! declares its return type as exactly `number` and the assertion observes
//! the whole result of one owner call, `==` compares two numbers, which
//! answers as `===` does, so the assertion pins the value.
//!
//! Only function and arrow owners qualify. A method's result is reached
//! through a receiver, and the whole-result check reads only `f(...)`,
//! `ns.f(...)` or a local bound to one, so a same-named free function the
//! test imports could otherwise borrow the method's annotation.

use super::*;

/// `true` when the owner source declares its return type as exactly
/// `number`: `function f(x: T): number {` or `(x: T): number => ...`.
/// A generic parameter list, an `async` or
/// generator owner, and any other annotation (`number | string`,
/// `Promise<number>`, none at all) read `false`.
pub(crate) fn ts_owner_declares_number_return(owner_source: &str) -> bool {
    ts_owner_declared_return_type(owner_source).is_some_and(|annotation| annotation == "number")
}

/// The trimmed return annotation of a function or arrow owner source, when
/// it declares one. `None` for a generic parameter list, an `async` or
/// generator owner, or no annotation, so a caller comparing the text never
/// matches those.
pub(crate) fn ts_owner_declared_return_type(owner_source: &str) -> Option<String> {
    let masked = ts_mask_literals_and_comments(owner_source);
    let open = masked.find('(')?;
    let head = &masked[..open];
    // A generic list can hold parentheses of its own; `async` and `*`
    // change what a call returns.
    if head.contains(['<', '*'])
        || head
            .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
            .any(|word| word == "async")
    {
        return None;
    }
    let mut depth = 0_usize;
    let mut close = None;
    for (offset, c) in masked[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let annotation = masked[close + 1..].trim_start().strip_prefix(':')?;
    let end = [annotation.find('{'), annotation.find("=>")]
        .into_iter()
        .flatten()
        .min();
    end.map(|end| annotation[..end].trim().to_string())
}

/// Loose-equality assertions against a number literal on the whole result
/// of an owner declared to return `number`.
pub(crate) fn ts_typed_loose_number_facts(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> PinFacts {
    let mut facts = PinFacts::default();
    let pins = |assertion: &TypeScriptAssertion| {
        assertion.loose_number_expected
            && matches!(assertion.oracle_kind, OracleKind::RelationalCheck)
            && assertion.error_payload.is_none()
            && assertion.expected_value_or_variant.is_some()
    };
    if !candidates
        .iter()
        .any(|candidate| candidate.test.assertions.iter().any(pins))
    {
        return facts;
    }
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) || !owner
        .source_text
        .as_deref()
        .is_some_and(ts_owner_declares_number_return)
    {
        return facts;
    }
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let Some(view) = ImportedOwnerView::read(candidate, owner, alias_map, workspace_root)
        else {
            continue;
        };
        for assertion in candidate.test.assertions.iter().filter(|a| pins(a)) {
            if view.observes_whole_result(assertion, owner) {
                facts.credit(&candidate.test.file, assertion);
            }
        }
    }
    facts
}

/// The bindings through which one related test names the owner: the test
/// file's namespace receivers, its renamed imports and whether a bare
/// `f(...)` is the owner.
pub(crate) struct ImportedOwnerView<'t> {
    test: &'t TypeScriptTest,
    receivers: Vec<String>,
    bare_is_owner: bool,
    aliases: Vec<&'t str>,
}

impl<'t> ImportedOwnerView<'t> {
    /// `None` when the test body declares a local with the owner's name.
    pub(crate) fn read(
        candidate: &TypeScriptRelatedCandidate<'t>,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<Self> {
        let test = candidate.test;
        if local_identifier_declared_in_test_body(&test.body_text, &owner.name) {
            return None;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        // A bare `f(...)` is the owner only when this file imports `f` by
        // name from the owner's module: a namespace import relates the test
        // without vouching for a bare `f` imported from elsewhere.
        let bare_is_owner = test.imports_in_file.iter().any(|import| {
            !import.namespace
                && import.local == owner.name
                && import.imported.as_deref() == Some(owner.name.as_str())
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        });
        let aliases = import_alias_owner_locals(test, owner, alias_map, workspace_root);
        Some(Self {
            test,
            receivers,
            bare_is_owner,
            aliases,
        })
    }

    /// [`observes_imported_owner_result`] through this test's bindings.
    pub(crate) fn observes_whole_result(
        &self,
        assertion: &TypeScriptAssertion,
        owner: &TypeScriptOwner,
    ) -> bool {
        observes_imported_owner_result(
            self.test,
            assertion,
            owner,
            &self.receivers,
            self.bare_is_owner,
            &self.aliases,
        )
    }
}

/// `true` when `assertion` reads the whole result of one owner call through
/// a binding this file imports from the owner's module: a namespace member
/// `ns.f(...)`, a renamed import `g(...)`, or, when `bare_is_owner`, a bare
/// `f(...)` or a local bound once to it.
pub(crate) fn observes_imported_owner_result(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    owner: &TypeScriptOwner,
    receivers: &[String],
    bare_is_owner: bool,
    aliases: &[&str],
) -> bool {
    let Some(observed) = assertion.observed_expression.as_deref() else {
        return false;
    };
    let observed = observed.trim();
    let observed = observed
        .strip_prefix("await ")
        .map_or(observed, str::trim_start);
    let call_on = |callee: &str| {
        observed
            .strip_prefix(callee)
            .is_some_and(ts_is_one_argument_list)
    };
    (bare_is_owner && ts_observes_whole_owner_result(test, assertion, owner, receivers))
        || receivers
            .iter()
            .any(|receiver| call_on(&format!("{receiver}.{}", owner.name)))
        || aliases.iter().any(|alias| call_on(alias))
}
