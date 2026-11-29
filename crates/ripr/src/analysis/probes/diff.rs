use super::super::classify::is_wildcard_discard_binding;
use super::super::diff::{ChangedFile, ChangedLine};
use super::super::rust_index::{
    RustIndex, SyntaxNodeFact, changed_nodes_for_lines, extract_identifier_tokens, find_file_facts,
    find_owner_function,
};
use super::SeededProbe;
use super::binding_predicate::{
    BindingPredicateResolution, masked_brace_delta, masked_paren_delta,
    resolve_changed_binding_uses,
};
use super::binding_return::{
    ChangedBindingReturnFlow, is_single_statement, resolve_changed_binding_return,
};
use super::classify::{
    added_header_bound_lines, added_type_bound_lines, is_structural_delimiter_line,
    parser_probe_shapes_for_changed_line_against, removed_type_bounds, should_ignore_changed_line,
};
use super::expectations::{expected_sinks, required_oracles};
use super::family::delta_for_family;
use super::ids::{
    collision_ordinals, collision_rank_key, diff_probe_id, normalize_rust_expression,
};
use super::lexical::{
    classify_changed_line, classify_changed_line_against, is_accumulator_rewrite_of,
};
use super::macro_definition::MacroMap;
use super::subprocess::bounded_subprocess_family;
use crate::analysis::diagnostic_origin::ParserByteSpan;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::cfg_predicates::{attributes_require_test, split_leading_attribute};
use crate::analysis::language::changed_let_binding;
use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use crate::domain::{Probe, ProbeFamily, SourceLocation};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Test surface: the probe vec without the #3294 relations. Production
/// callers use [`probes_for_file_with_relations`].
#[cfg(test)]
pub(crate) fn probes_for_file(root: &Path, changed: &ChangedFile, index: &RustIndex) -> Vec<Probe> {
    probes_for_file_with_relations(root, changed, index, &[])
        .into_iter()
        .map(|seeded| seeded.probe)
        .collect()
}

pub(crate) fn probes_for_file_with_relations(
    root: &Path,
    changed: &ChangedFile,
    index: &RustIndex,
    registrations: &[crate::config::TestHarnessRegistration],
) -> Vec<SeededProbe> {
    // #13736: a file only an out-of-line `#[cfg(kani)] mod` compiles is
    // verification source; its changed lines are disclosed through
    // `changed_verification_only_lines`, never probed as production.
    if super::verification_erased::in_cfg_kani_module(index, &changed.path) {
        return Vec::new();
    }
    let mut probes = Vec::<SeededProbe>::new();
    // Use `new_side_line` for all lines: for added lines this equals `line`; for
    // removed lines `new_side_line` is the new-file coordinate, which is what
    // the RustIndex (built from the new file) expects (RANK-1 fix, #1222).
    let changed_lines = changed
        .added_lines
        .iter()
        .chain(changed.removed_lines.iter())
        .map(|line| line.new_side_line)
        .collect::<Vec<_>>();
    let changed_nodes = changed_nodes_for_lines(index, &changed.path, &changed_lines);
    // Inline test-module scopes are file structure, not per-line evidence:
    // build once per file so ownerless-line checks stay linear (#3718).
    let test_module_ranges = test_module_ranges_for(index, &changed.path);
    // Added-run starts once per file: `added_run_start` used to scan every
    // added line at every step of the run, once per added line (#7524).
    let added_run_starts = changed.added_run_starts();
    let mut emitted_parser_shapes = std::collections::BTreeMap::<(usize, String), usize>::new();
    let mut unsafe_boundaries = Vec::new();
    let mut unsafe_context_lines = BTreeMap::new();
    let counterparts = changed.replacement_counterparts();
    let propagation_subjects = super::propagation_boundary::closing_propagation_subjects(
        index,
        &changed.path,
        &changed.added_lines,
    );
    // Old-side line numbers of this file's removed lines whose positional
    // replacement is a guard-only arm edit, one entry per such edit: that
    // edit's predicate already carries the old guard as `before`. #7945: also
    // the old lines of a multi-line `&&`/`||` chain that an added predicate
    // carries whole as `before` (`family_before`).
    let mut guard_edit_counterparts = Vec::<usize>::new();
    // #14938: old lines whose replacement only respelled a returned constant.
    let mut equal_constant_counterparts = Vec::<usize>::new();
    let mut skip_added = structural_lines_covered_by_run(&changed.added_lines);
    let mut skip_removed = structural_lines_covered_by_run(&changed.removed_lines);
    // Rebuilt once per file and shared by every reader of the old file (#7637).
    let old_source = super::classify::old_source(index, changed);
    let old_source = old_source.as_deref();
    let entirely_removed_function_old_lines =
        entirely_removed_function_old_lines(root, registrations, old_source, changed);
    let build_context = ProbeBuildContext {
        root,
        changed,
        index,
        changed_nodes: &changed_nodes,
        added_run_starts: &added_run_starts,
        entirely_removed_function_old_lines: &entirely_removed_function_old_lines,
    };
    // A positional replacement, or a rewrapped block, that is only an
    // elided-lifetime or primitive constant path respelling changes no
    // behavior: no probe on either side. String and comment text is output or
    // prose, so a line inside either (including a continuation line of a
    // multi-line literal) is never a respelling.
    let added_prose = find_file_facts(index, &changed.path)
        .map(|facts| prose_lines(&facts.source))
        .unwrap_or_default();
    let removed_prose = old_source.map(prose_lines).unwrap_or_default();
    let added_position = find_file_facts(index, &changed.path)
        .map(|facts| position_macro_lines(&facts.source))
        .unwrap_or_default();
    let removed_position = old_source.map(position_macro_lines).unwrap_or_default();
    let added_string_continuations = find_file_facts(index, &changed.path)
        .map(|facts| crate::analysis::syntax::string_literal_continuation_lines(&facts.source))
        .unwrap_or_default();
    let removed_string_continuations = old_source
        .map(crate::analysis::syntax::string_literal_continuation_lines)
        .unwrap_or_default();
    // #14181: lines of a build-time `const { assert!(..) }` block, also when
    // rustfmt splits it, select no runtime family.
    // #15933: lines of a `compile_error!` invocation are build-time too.
    let build_time_lines = |source: &str| {
        let mut lines = super::lexical::inline_const_assertion_lines(source);
        lines.extend(super::lexical::compile_error_lines(source));
        lines
    };
    let added_const_assertions = find_file_facts(index, &changed.path)
        .map(|facts| build_time_lines(&facts.source))
        .unwrap_or_default();
    let removed_const_assertions = old_source.map(build_time_lines).unwrap_or_default();
    // RIPR-SPEC-0368: contract attributes and ghost/logic items are read by a
    // verifier, never by a test; the run discloses them as a typed limitation
    // instead of probing them.
    let added_verification = find_file_facts(index, &changed.path)
        .map(|facts| super::verification_erased::verification_only_lines(&facts.source))
        .unwrap_or_default();
    let removed_verification = old_source
        .map(super::verification_erased::verification_only_lines)
        .unwrap_or_default();
    for (flag, line) in skip_added.iter_mut().zip(&changed.added_lines) {
        *flag |= added_verification.contains(&line.new_side_line);
    }
    for (flag, line) in skip_removed.iter_mut().zip(&changed.removed_lines) {
        *flag |= removed_verification.contains(&line.line);
    }
    // Where each side's actual trailing line comments start, read from the
    // whole file so a `//` inside a string or block comment is never one.
    let added_comments = find_file_facts(index, &changed.path)
        .map(|facts| super::unchanged_code_line::line_comment_columns(&facts.source))
        .unwrap_or_default();
    let removed_comments = old_source
        .map(super::unchanged_code_line::line_comment_columns)
        .unwrap_or_default();
    // Both files as the lexical scanner reads them, built only when a pair
    // needs it. Without the old file there is no reading of the removed
    // side, so such a pair stays probed.
    let lexical_lines = std::cell::OnceCell::new();
    let read_lexical_lines = || {
        let new = find_file_facts(index, &changed.path)?;
        Some((
            super::unchanged_code_line::LexicalLines::of(&new.source),
            super::unchanged_code_line::LexicalLines::of(old_source?),
        ))
    };
    let added_at = changed
        .added_lines
        .iter()
        .enumerate()
        .map(|(index, line)| (line.new_side_line, index))
        .collect::<std::collections::BTreeMap<_, _>>();
    let removed_at = changed
        .removed_lines
        .iter()
        .enumerate()
        .map(|(index, line)| (line.line, index))
        .collect::<std::collections::BTreeMap<_, _>>();
    for (new_side_line, removed) in changed.replacement_counterparts() {
        let (Some(&added_index), Some(&removed_index)) =
            (added_at.get(&new_side_line), removed_at.get(&removed.line))
        else {
            continue;
        };
        let added_text = &changed.added_lines[added_index].text;
        let removed_text = &removed.text;
        let respelling = !added_prose.contains(&new_side_line)
            && !removed_prose.contains(&removed.line)
            && is_behavior_neutral_respelling(added_text, removed_text);
        // #9166: trailing `//` and char literals sit in `prose_lines`, but
        // rustfmt spacing there is still behavior-neutral when normalization
        // agrees.
        let whitespace_only =
            is_whitespace_or_comment_spacing_only_change(added_text, removed_text)
                && !added_position.contains(&new_side_line)
                && !removed_position.contains(&removed.line)
                && !added_string_continuations.contains(&new_side_line)
                && !removed_string_continuations.contains(&removed.line);
        // #14175: the same code with a trailing line comment added, removed
        // or reworded is the same program.
        let added_comment = added_comments.get(&new_side_line).copied();
        let removed_comment = removed_comments.get(&removed.line).copied();
        let comment_only = super::unchanged_code_line::is_trailing_line_comment_only_change(
            added_text,
            added_comment,
            removed_text,
            removed_comment,
        );
        // #14175: a positional pair whose parsed text is the same changed
        // only in bytes the diff reader drops: its line ending (a CRLF/LF
        // rewrite, a final newline added or removed) or a line-1 byte-order
        // mark. Rust reads CRLF as LF everywhere, string literals included,
        // so the pair is the same program text.
        let line_ending_only =
            added_text.trim_end_matches('\r') == removed_text.trim_end_matches('\r');
        // Equal text can still change meaning when another edited line moved
        // a comment or string boundary (a block comment turned into line
        // comments around a statement), so both rules also need the two
        // lines to read as the same code in their own files.
        let unchanged_code = (comment_only || line_ending_only)
            && match (lexical_lines.get_or_init(read_lexical_lines), comment_only) {
                (Some((new, old)), true) => super::unchanged_code_line::same_code_context(
                    new,
                    new_side_line,
                    added_comment,
                    old,
                    removed.line,
                    removed_comment,
                ),
                (Some((new, old)), false) => super::unchanged_code_line::same_code_context(
                    new,
                    new_side_line,
                    None,
                    old,
                    removed.line,
                    None,
                ),
                (None, _) => false,
            };
        // The same code with a block comment inside the line added, removed
        // or reworded (`if x > 1 /* old */ {`). Both lines must read alone
        // as they do in their files, and position macros on either line
        // (`column!`) keep their probes.
        let inline_comment_only = super::unchanged_code_line::is_inline_block_comment_only_change(
            added_text,
            removed_text,
        ) && !added_position.contains(&new_side_line)
            && !removed_position.contains(&removed.line)
            && !added_string_continuations.contains(&new_side_line)
            && !removed_string_continuations.contains(&removed.line)
            && lexical_lines
                .get_or_init(read_lexical_lines)
                .as_ref()
                .is_some_and(|(new, old)| {
                    super::unchanged_code_line::reads_alone_as_in_file(
                        new,
                        new_side_line,
                        added_text,
                    ) && super::unchanged_code_line::reads_alone_as_in_file(
                        old,
                        removed.line,
                        removed_text,
                    )
                });
        if respelling || whitespace_only || unchanged_code || inline_comment_only {
            skip_added[added_index] = true;
            skip_removed[removed_index] = true;
        }
    }
    // #14760: a line that only applies an identifier rename this file's diff
    // proves at the declaration (`HEADER_NAME_MAP[b]` -> `TOKEN_MAP[b]`)
    // reads the same item, and the declaration line only renames it.
    if let (Some(facts), Some(old_source)) = (find_file_facts(index, &changed.path), old_source) {
        let rename_only =
            super::identifier_rename::rename_only_lines(changed, &facts.source, old_source);
        for &new_side_line in &rename_only.added {
            if let Some(&added_index) = added_at.get(&new_side_line) {
                skip_added[added_index] = true;
            }
        }
        for old_line in &rename_only.removed {
            if let Some(&removed_index) = removed_at.get(old_line) {
                skip_removed[removed_index] = true;
            }
        }
    }
    // RIPR-SPEC-0348 Rule 5: `Self` written for the implementing type's own
    // name, or the reverse, names the same item. A position macro on the
    // line still sees its column move.
    if let (Some(facts), Some(old_source)) = (find_file_facts(index, &changed.path), old_source) {
        let respelled = super::self_type_respelling::self_type_respelled_lines(
            changed,
            &facts.source,
            old_source,
        );
        for (&new_side_line, removed) in &changed.replacement_counterparts() {
            if !respelled.added.contains(&new_side_line)
                || !respelled.removed.contains(&removed.line)
                || added_position.contains(&new_side_line)
                || removed_position.contains(&removed.line)
            {
                continue;
            }
            if let (Some(&added_index), Some(&removed_index)) =
                (added_at.get(&new_side_line), removed_at.get(&removed.line))
            {
                skip_added[added_index] = true;
                skip_removed[removed_index] = true;
            }
        }
    }
    // #15110: a complete item moved within its owner, with no other change,
    // is the same program.
    if let (Some(facts), Some(old_source)) = (find_file_facts(index, &changed.path), old_source) {
        let moved = super::moved_item::moved_item_lines(changed, &facts.source, old_source);
        for (flag, line) in skip_added.iter_mut().zip(&changed.added_lines) {
            *flag |= moved.added.contains(&line.new_side_line);
        }
        for (flag, line) in skip_removed.iter_mut().zip(&changed.removed_lines) {
            *flag |= moved.removed.contains(&line.line);
        }
    }
    // A line that is byte-identical on both sides of one replacement run
    // (unchanged or moved inside a rewritten block) is not an edit (#8389).
    for (new_side_line, old_line) in changed.identical_replacement_lines() {
        if let (Some(&added_index), Some(&removed_index)) =
            (added_at.get(&new_side_line), removed_at.get(&old_line))
        {
            skip_added[added_index] = true;
            skip_removed[removed_index] = true;
        }
    }
    // #14428: a `match` rewritten as `let ... else` (clippy
    // `manual_let_else`) keeps its diverging statement. The removed
    // `None => return R,` arm and the added `return R;` are the same
    // statement when the scrutinee pairs, so neither seeds a probe.
    for (new_side_line, old_line) in changed.let_else_diverging_pairs() {
        if let (Some(&added_index), Some(&removed_index)) =
            (added_at.get(&new_side_line), removed_at.get(&old_line))
        {
            skip_added[added_index] = true;
            skip_removed[removed_index] = true;
        }
    }
    for (new_side_lines, removed) in changed.uneven_replacement_blocks() {
        let added_indexes = new_side_lines
            .iter()
            .filter_map(|line| added_at.get(line).copied())
            .collect::<Vec<_>>();
        let removed_indexes = removed
            .iter()
            .filter_map(|line| removed_at.get(&line.line).copied())
            .collect::<Vec<_>>();
        if added_indexes.len() != new_side_lines.len()
            || removed_indexes.len() != removed.len()
            || new_side_lines.iter().any(|line| added_prose.contains(line))
            || removed
                .iter()
                .any(|line| removed_prose.contains(&line.line))
        {
            continue;
        }
        let after = added_indexes
            .iter()
            .map(|&index| changed.added_lines[index].text.as_str())
            .collect::<Vec<_>>();
        let before = removed
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>();
        if is_behavior_neutral_rewrap(&after, &before) {
            for index in added_indexes {
                skip_added[index] = true;
            }
            for index in removed_indexes {
                skip_removed[index] = true;
            }
        }
    }
    // Block-comment content is prose, not behavior: `name: value` or `x < y`
    // inside `/* .. */` or `/*! .. */` must not seed probes. Line comments are
    // already skipped by prefix.
    let added_block_comments = find_file_facts(index, &changed.path)
        .map(|facts| crate::analysis::syntax::block_comment_only_lines(&facts.source))
        .unwrap_or_default();
    let removed_block_comments = old_source
        .map(crate::analysis::syntax::block_comment_only_lines)
        .unwrap_or_default();
    // #10089: the entries of a multi-line `#![allow(..)]`/`#[derive(..)]` sit
    // on lines that do not start with `#`, but they are attribute text, like
    // the single-line form `should_ignore_changed_line` already skips.
    let added_attribute_lines = find_file_facts(index, &changed.path)
        .map(|facts| attribute_continuation_lines(&facts.source))
        .unwrap_or_default();
    let removed_attribute_lines = old_source
        .map(attribute_continuation_lines)
        .unwrap_or_default();
    // #8389: the entries of a multi-line `use a::{\n    B,\n    C,\n};` sit on
    // lines that do not start with `use`, but they are import text, like the
    // single-line form `should_ignore_changed_line` already skips.
    let added_use_lines = find_file_facts(index, &changed.path)
        .map(|facts| use_continuation_lines(&facts.source))
        .unwrap_or_default();
    let removed_use_lines = old_source.map(use_continuation_lines).unwrap_or_default();
    let removed_bounds = removed_type_bounds(root, registrations, old_source, changed);
    let old_test_module_ranges = removed_bounds
        .old_index
        .as_ref()
        .map(|old| test_module_ranges_for(old, &changed.path))
        .unwrap_or_default();
    let added_bounds = if changed.removed_lines.is_empty() {
        vec![false; changed.added_lines.len()]
    } else {
        added_type_bound_lines(index, changed)
    };
    // Added lines whose only lexical family is `static_unknown`: a type-bound
    // line, or (#14094) a string-literal continuation line, whose text is
    // data even when it reads like code, or (#14181) a line of a build-time
    // `const { assert!(..) }` block. A removed line pairs with them on that
    // family alone.
    let added_static_only = added_bounds
        .iter()
        .zip(&changed.added_lines)
        .map(|(bound, line)| {
            *bound
                || added_string_continuations.contains(&line.new_side_line)
                || added_const_assertions.contains(&line.new_side_line)
        })
        .collect::<Vec<_>>();

    // #8999: a line inside a `macro_rules!` definition is matcher/transcriber
    // token text, not a Rust expression. One `static_unknown` probe per
    // definition names that limit; no expression-family probe is seeded.
    let added_macros =
        find_file_facts(index, &changed.path).map(|facts| MacroMap::new(&facts.source));
    let removed_macros = old_source.map(MacroMap::new);
    // One probe per definition per diff side, keyed by (name, start line) so
    // same-named definitions (for example cfg-exclusive pairs) stay distinct.
    let mut added_macro_seeded = std::collections::BTreeSet::<(String, usize)>::new();
    let mut removed_macro_seeded = std::collections::BTreeSet::<(String, usize)>::new();

    let skip_added_string_continuation = |line: usize, text: &str| {
        added_string_continuations.contains(&line)
            && !changed
                .removed_lines
                .iter()
                .any(|removed| removed.new_side_line == line && removed.text.trim() != text.trim())
    };
    let skip_removed_string_continuation = |removed: &crate::analysis::diff::ChangedLine,
                                            text: &str| {
        removed_string_continuations.contains(&removed.line)
            && !changed.added_lines.iter().any(|added| {
                added.new_side_line == removed.new_side_line && added.text.trim() != text.trim()
            })
    };

    // Type-bound lines of a wrapped signature are declarations of their own
    // (one visible `static_unknown` each) and are never grouped away; parsed
    // lazily, only when a line sits in a wrapped signature (#8999).
    let signature_cx = SignatureContext::default();
    for (added_index, added) in changed.added_lines.iter().enumerate() {
        // #11439: a cancelled run stops seeding. The result is discarded by
        // the caller's next (sticky) checkpoint, so the partial list is never
        // published.
        if crate::analysis::cancellation::checkpoint().is_err() {
            break;
        }
        let text = added.text.trim();
        // Blank and comment-only lines are never probed. The other
        // `should_ignore_changed_line` exclusions (`#`, `use`, `mod`) apply
        // after macro membership: inside a `macro_rules!` transcriber they
        // are emitted tokens, so an edit there is a macro-definition edit.
        // `//` inside a string literal is string data, not a comment (#14094).
        if text.is_empty()
            || (text.starts_with("//")
                && !added_string_continuations.contains(&added.new_side_line))
            || skip_added[added_index]
            || added_block_comments.contains(&added.new_side_line)
        {
            continue;
        }
        if changed_line_is_test_evidence(
            index,
            &changed.path,
            added.new_side_line,
            &test_module_ranges,
        ) {
            continue;
        }
        if let Some(definition) = added_macros
            .as_ref()
            .and_then(|map| map.owner_of_line(added.new_side_line))
        {
            if added_macro_seeded.insert((definition.name.clone(), definition.start_line)) {
                let before = removed_before(added.new_side_line, text, changed, &added_run_starts);
                probes.push(SeededProbe::from_probe(build_probe(
                    &build_context,
                    added,
                    ProbeFamily::StaticUnknown,
                    before,
                    Some(text.to_string()),
                )));
            }
            continue;
        }
        if (should_ignore_changed_line(text)
            && !added_string_continuations.contains(&added.new_side_line))
            || added_attribute_lines.contains(&added.new_side_line)
            || added_use_lines.contains(&added.new_side_line)
            || is_item_level_closing_brace(index, &changed.path, added.new_side_line, text)
            || is_slid_function_closer(index, changed, added_index)
        {
            continue;
        }
        if opens_new_function_with_added_body(index, changed, added_index, &signature_cx) {
            continue;
        }
        // RIPR-SPEC-0456 (public ripr #1455): a bounded literal allowlisted
        // subprocess adapter is recognized ahead of the parser-shape pipeline so
        // the adapter family is not reclassified by generic syntax shapes.
        if let Some(family) =
            bounded_subprocess_family(index, &changed.path, added.new_side_line, text)
        {
            let before = removed_before(added.new_side_line, text, changed, &added_run_starts);
            probes.push(SeededProbe::from_probe(build_probe(
                &build_context,
                added,
                family,
                before,
                Some(text.to_string()),
            )));
            continue;
        }
        if let Some(carrier) =
            signature_carrier_probe(index, changed, added_index, &probes, &signature_cx)
        {
            // Same logical declaration change: the retained probe carries this
            // line's new text and its old counterpart so no edited parameter
            // loses its evidence.
            let counterpart = replaced_line_counterpart(added.new_side_line, changed);
            let probe = &mut probes[carrier].probe;
            append_signature_text(&mut probe.after, text);
            if let Some(counterpart) = counterpart.as_deref() {
                append_signature_text(&mut probe.before, counterpart);
            }
            continue;
        }
        let propagation_subject = propagation_subjects.get(&added.new_side_line);
        if let Some(subject) = propagation_subject {
            let key = (
                subject.start_byte,
                ProbeFamily::ErrorPath.as_str().to_string(),
            );
            {
                // A changed opening line may already have seeded this subject.
                // Replace that seed so deduplication cannot discard the closing
                // boundary origin (and its changed-exit activation requirement).
                let previous = emitted_parser_shapes.get(&key).copied();
                emitted_parser_shapes.insert(key, previous.unwrap_or(probes.len()));
                let canonical = ChangedLine {
                    line: subject.line,
                    new_side_line: subject.line,
                    text: subject.expression.clone(),
                };
                // Keep paired opening-side evidence when deduplication replaces a seed.
                // An out-of-order closing line may precede that opening seed.
                let before = previous
                    .and_then(|position| probes[position].probe.before.clone())
                    .or_else(|| {
                        changed
                            .added_lines
                            .iter()
                            .any(|line| line.new_side_line == subject.line)
                            .then(|| replaced_line_counterpart(subject.line, changed))
                            .flatten()
                    });
                // No old complete expression is invented from a closing fragment.
                // Removed-side evidence retains its own original diff coordinate.
                let mut probe = build_probe(
                    &build_context,
                    &canonical,
                    ProbeFamily::ErrorPath,
                    before,
                    Some(subject.expression.clone()),
                );
                probe.location.column = subject.column;
                probe.owner = Some(subject.owner.clone());
                let mut seeded = SeededProbe::from_probe(probe);
                seeded.propagation_origin = Some(added.clone());
                if let Some(previous) = previous {
                    probes[previous] = seeded;
                } else {
                    probes.push(seeded);
                }
            }
        }
        let removed_counterpart = counterparts
            .get(&added.new_side_line)
            .map(|line| line.text.trim());
        let parser_shapes = parser_probe_shapes_for_changed_line_against(
            index,
            &changed.path,
            added.new_side_line,
            text,
            removed_counterpart,
        );
        let in_const_assertion = added_const_assertions.contains(&added.new_side_line);
        let parser_shapes = parser_shapes
            .into_iter()
            .filter(|_| !in_const_assertion)
            .filter(|shape| shape.family != ProbeFamily::CallDeletion || shape.standalone_call)
            .filter(|shape| propagation_subject.is_none() || shape.family != ProbeFamily::ErrorPath)
            .collect::<Vec<_>>();
        let canonical_shapes = parser_shapes
            .iter()
            .filter(|shape| {
                changed
                    .added_lines
                    .iter()
                    .any(|line| line.new_side_line == shape.start_line)
            })
            .cloned()
            .collect::<Vec<_>>();
        if !canonical_shapes.is_empty() {
            // #7074: a return value that the edit left untouched (`Ok(Level::Warn)`
            // after a changed arm head `"warning" | "warn" =>`) is not changed
            // behavior. It is dropped only when another shape on the line holds
            // the whole edit, so the line keeps a probe for what did change.
            let unchanged_return = |shape: &super::classify::ParserProbeShape| {
                shape.family == ProbeFamily::ReturnValue
                    && removed_counterpart.is_some_and(|removed| {
                        let removed = removed.trim();
                        shape_outside_edit(text, &canonical_probe_text(text, shape.text), removed)
                            && canonical_shapes.iter().any(|other| {
                                other.family != ProbeFamily::ReturnValue
                                    && removed_span_of_shape(
                                        text,
                                        &canonical_probe_text(text, other.text),
                                        removed,
                                    )
                                    .is_some()
                            })
                    })
            };
            // A return value whose integer literal only changed spelling
            // (`Some(21)` to `Some(0x15)`) holds the same value, so it is not
            // changed behavior. As above, it is dropped only when another
            // shape keeps a probe on the line: the arm head still stands for
            // the edited arm, and the arm's own selection decides whether a
            // test notices it.
            let respelled_return = |shape: &super::classify::ParserProbeShape| {
                shape.family == ProbeFamily::ReturnValue
                    && removed_counterpart.is_some_and(|removed| {
                        let shape_text = canonical_probe_text(text, shape.text);
                        removed_span_of_shape(text, &shape_text, removed.trim())
                            .is_some_and(|before| is_integer_respelling(&shape_text, &before))
                            && canonical_shapes
                                .iter()
                                .any(|other| other.family != ProbeFamily::ReturnValue)
                    })
            };
            // #14938: a returned constant respelled as the same value
            // (`65` as `0x41`, `"A"` as `"\x41"`, `1.0` as `1e0`) changed
            // no behavior, so no test could notice it and the line seeds no
            // probe. Only a line that is wholly that value (a tail, maybe
            // `return`ed, with its `;` or `,`) qualifies, so text outside
            // the shape is known unchanged and a string or comment elsewhere
            // on the line cannot hide an edit.
            let equal_constant_return = |shape: &super::classify::ParserProbeShape| {
                shape.family == ProbeFamily::ReturnValue
                    && removed_counterpart.is_some_and(|removed| {
                        let shape_text = canonical_probe_text(text, shape.text);
                        let bare = |line: &str| {
                            let line = line.trim();
                            let line = line.strip_prefix("return ").unwrap_or(line);
                            line.strip_suffix([';', ','])
                                .unwrap_or(line)
                                .trim()
                                .to_string()
                        };
                        // The statement envelope must match too: `65;`
                        // becoming `return 0x41;` adds an early return.
                        let envelope = |line: &str| {
                            let line = line.trim();
                            (
                                line.starts_with("return "),
                                line.ends_with(';'),
                                line.ends_with(','),
                            )
                        };
                        let value = bare(&shape_text);
                        bare(text) == value
                            && envelope(text) == envelope(removed)
                            && crate::analysis::classify::is_equal_constant_respelling(
                                &bare(removed),
                                &value,
                            )
                    })
            };
            // The removed line it replaced is the same value too, so it seeds
            // no deleted-behavior probe either.
            // The line is wholly that constant, so every other shape on it
            // (`true == false` inside `return !false == false;`) lies inside
            // the same unchanged value and is dropped too.
            let equal_constant_line = canonical_shapes.iter().any(&equal_constant_return);
            if let Some(removed) = changed.replaced_line_counterpart(added.new_side_line)
                && equal_constant_line
            {
                equal_constant_counterparts.push(removed.line);
            }
            // A guard-only edit (`n if 0 > n =>` from `n if n < 0 =>`) is
            // the guard's predicate finding: its boundary pairing is the
            // discriminator the edit needs, and arm selection never
            // evaluates guards. The arm head is dropped only when the
            // predicate inside its guard holds the whole edit.
            let guard_only_arm = |shape: &super::classify::ParserProbeShape| {
                shape.family == ProbeFamily::MatchArm
                    && removed_counterpart.is_some_and(|removed| {
                        let removed = removed.trim();
                        let arm = canonical_probe_text(text, shape.text);
                        let Some(guard) = arm.find(" if ").map(|at| &arm[at + 4..]) else {
                            return false;
                        };
                        canonical_shapes.iter().any(|other| {
                            let predicate = canonical_probe_text(text, other.text);
                            // A deleted or added conjunct (`a && 100 <= p` to
                            // `100 < p`) is more than one comparison's edit,
                            // so the arm head stays; an edit inside one
                            // operand of an unchanged `&&`/`||` chain is not.
                            other.family == ProbeFamily::Predicate
                                && guard.contains(predicate.as_str())
                                && removed_span_of_shape(text, &predicate, removed)
                                    .is_some_and(|span| same_connectives(&predicate, &span))
                        })
                    })
            };
            // The positional counterpart's old-side line, not its text: an
            // identical arm deleted elsewhere in the file keeps its probe.
            if let Some(removed) = changed.replaced_line_counterpart(added.new_side_line)
                && canonical_shapes.iter().any(&guard_only_arm)
            {
                guard_edit_counterparts.push(removed.line);
            }
            // A `match` header whose edit sits wholly inside its scrutinee
            // (`match name.rfind(..)` to `match name.find(..)`) changed no
            // arm, so arm confirmation (an assertion naming the changed arm)
            // is the wrong discriminator for it (#14722). Another shape inside
            // the scrutinee carries the edit when the line has one; otherwise
            // the header reads as an unclassified change, as the same
            // expression edit does on a plain line.
            let scrutinee_only_header = |shape: &super::classify::ParserProbeShape| {
                shape.family == ProbeFamily::MatchArm
                    && removed_counterpart.is_some_and(|removed| {
                        let header = canonical_probe_text(text, shape.text);
                        // A `=>` in a string literal (`match t.find("=>")`)
                        // is not an arm on the header line.
                        header.starts_with("match ")
                            && !mask_comments_and_strings(&header).contains("=>")
                            && removed_span_of_shape(text, &header, removed.trim())
                                .is_some_and(|old| old != header && old.starts_with("match "))
                    })
            };
            // The other shape must hold the whole edit itself (its own old
            // cut differs), not merely sit unchanged inside the scrutinee,
            // and must survive the filters below as a probe of its own.
            let scrutinee_carried = |shape: &super::classify::ParserProbeShape| {
                let header = canonical_probe_text(text, shape.text);
                removed_counterpart.is_some_and(|removed| {
                    canonical_shapes.iter().any(|other| {
                        let other_text = canonical_probe_text(text, other.text);
                        other.family != ProbeFamily::MatchArm
                            && other.family != ProbeFamily::StaticUnknown
                            && !unchanged_return(other)
                            && !respelled_return(other)
                            && header.contains(other_text.as_str())
                            && removed_span_of_shape(text, &other_text, removed.trim())
                                .is_some_and(|old| old != other_text)
                    })
                })
            };
            let carried_header = |shape: &super::classify::ParserProbeShape| {
                scrutinee_only_header(shape) && scrutinee_carried(shape)
            };
            // A shape inside a scrutinee-only header that does not hold the
            // edit (`a >= b` in `match foo(a >= b)` to `match bar(a >= b)`)
            // did not change; the header's unclassified probe stands for the
            // edit, so the unchanged shape is not a finding of its own.
            let unchanged_in_header = |shape: &super::classify::ParserProbeShape| {
                let shape_text = canonical_probe_text(text, shape.text);
                shape.family != ProbeFamily::MatchArm
                    && shape.family != ProbeFamily::StaticUnknown
                    && removed_counterpart.is_some_and(|removed| {
                        match removed_span_of_shape(text, &shape_text, removed.trim()) {
                            Some(old) => old == shape_text,
                            // No locatable cut: unchanged only when the old
                            // line holds the text, with no operand syntax
                            // extending it, at least as often as the new one.
                            // `total > limit` is not inside `subtotal > limit`,
                            // `total > limit.max` or `x.total > limit`, and a
                            // comparison repeated on the new line is not all
                            // unchanged when the old line held it once.
                            None => {
                                let old = super::classify::operand_bounded_token_run_count(
                                    removed,
                                    &shape_text,
                                );
                                old > 0
                                    && old
                                        >= super::classify::operand_bounded_token_run_count(
                                            text,
                                            &shape_text,
                                        )
                            }
                        }
                    })
                    && canonical_shapes.iter().any(|header| {
                        scrutinee_only_header(header)
                            && !scrutinee_carried(header)
                            && canonical_probe_text(text, header.text).contains(shape_text.as_str())
                    })
            };
            let canonical_shapes = canonical_shapes
                .iter()
                .filter(|shape| {
                    !unchanged_return(shape)
                        && !respelled_return(shape)
                        && !equal_constant_line
                        && !guard_only_arm(shape)
                        && !carried_header(shape)
                        && !unchanged_in_header(shape)
                })
                .map(|shape| {
                    let mut shape = shape.clone();
                    if scrutinee_only_header(&shape) {
                        shape.family = ProbeFamily::StaticUnknown;
                    }
                    shape
                })
                .collect::<Vec<_>>();
            for shape in canonical_shapes {
                if shape.unsafe_boundary.is_none() {
                    let key = (shape.start_byte, shape.family.as_str().to_string());
                    if emitted_parser_shapes.contains_key(&key) {
                        continue;
                    }
                    emitted_parser_shapes.insert(key, probes.len());
                }
                let canonical_text = canonical_probe_text(text, shape.text);
                if shape.family == ProbeFamily::StaticUnknown
                    && skip_added_string_continuation(shape.start_line, text)
                {
                    continue;
                }
                let parser_span = parser_span_for_canonical_shape(&canonical_text, &shape);
                let canonical_line = ChangedLine {
                    line: shape.start_line,
                    new_side_line: shape.start_line,
                    text: canonical_text.clone(),
                };
                let before = family_before(
                    &shape.family,
                    shape.start_line,
                    &canonical_text,
                    changed,
                    &added_run_starts,
                    &mut guard_edit_counterparts,
                );
                // #5312 (widening #6995): a canonical shape's `after` is the
                // parser shape, not the whole line, so cut the same span from
                // the old line for every family. #7020: the arm consumers that
                // parse `before` as a whole arm (`tuple_match`) need an arm
                // whose body changed; a body edit falls outside the head shape
                // and is never cut. An old line with a second `=>` (two arms,
                // or a nested match in the body) stays whole so arm selection
                // keeps reading it as unknown: which arm changed is not
                // established there.
                let before = before.map(|line| {
                    // #15274: the old arm value of an inline tail `if` arm
                    // edit, placed by the parser where a text cut cannot.
                    if let Some(removed_arm) = &shape.removed_arm {
                        return removed_arm.clone();
                    }
                    if shape.family == ProbeFamily::MatchArm && line.matches("=>").count() > 1 {
                        return line;
                    }
                    if shape.family == ProbeFamily::MatchArm
                        && keeps_whole_old_arm(
                            &line,
                            &canonical_text,
                            shape.start_line,
                            changed,
                            index,
                        )
                    {
                        return with_old_arm_body(&line, changed, old_source);
                    }
                    match removed_span_of_shape(text, &canonical_text, &line) {
                        // A cut that is the whole old head line (`1..=9 =>`
                        // for `1..=8 =>`, maybe with a trailing comment) cut
                        // nothing: its body is on the next old line, so it
                        // is an uncut head too.
                        Some(cut)
                            if shape.family == ProbeFamily::MatchArm
                                && head_ends_line(&cut, &line) =>
                        {
                            old_arm_with_body(&cut, &line, changed, old_source)
                        }
                        Some(cut) => cut,
                        // An uncut old arm head (`0 =>`, its body on the next
                        // old line) would read like a head cut, which arm
                        // selection trusts as this arm with its body
                        // unchanged (#5992). Joining the old body keeps it
                        // reading as the whole old arm it was.
                        None if shape.family == ProbeFamily::MatchArm => {
                            with_old_arm_body(&line, changed, old_source)
                        }
                        None => line,
                    }
                });
                // #14333: a line inside an unsafe boundary opened earlier
                // (`let repr = unsafe { .. };` in an `unsafe fn`) shows the
                // edited line as its changed text. The boundary label stays
                // the expression, so the probe id, gap id and unsafe
                // obligation are unchanged, and `before` (the old line) and
                // `after` now name the same edit.
                // A line of only closers, separators or a comment (`}`,
                // `})`, `);`) names no edit, so it keeps the label.
                let after = if shape.unsafe_interior && names_an_edit(text) {
                    text.to_string()
                } else {
                    canonical_text.clone()
                };
                // #15420: a predicate whose `before` stayed the whole old
                // line carries the old head's condition beside it, when
                // this line's one head holds `after` as its condition.
                let before_condition = (shape.family == ProbeFamily::Predicate)
                    .then(|| {
                        super::old_condition::old_condition_for_edit(
                            text,
                            &after,
                            before.as_deref()?,
                        )
                    })
                    .flatten();
                let mut probe = build_probe(
                    &build_context,
                    &canonical_line,
                    shape.family,
                    before,
                    Some(after),
                );
                if let Some(boundary) = shape.unsafe_boundary {
                    unsafe_boundaries.push((probes.len(), shape.start_byte, boundary));
                    if boundary == super::classify::UnsafeBoundary::Enclosing {
                        unsafe_context_lines
                            .insert(added.new_side_line, (text, removed_counterpart));
                    }
                }
                probe.before_condition = before_condition;
                probes.push(SeededProbe::maybe_with_span(probe, parser_span));
            }
            continue;
        }
        if !parser_shapes.is_empty() {
            for shape in parser_shapes {
                if shape.family == ProbeFamily::StaticUnknown
                    && skip_added_string_continuation(added.new_side_line, text)
                {
                    continue;
                }
                let before = family_before(
                    &shape.family,
                    added.new_side_line,
                    text,
                    changed,
                    &added_run_starts,
                    &mut guard_edit_counterparts,
                )
                .map(|line| arm_before(&shape.family, line, changed, old_source));
                probes.push(SeededProbe::from_probe(build_probe(
                    &build_context,
                    added,
                    shape.family,
                    before,
                    Some(text.to_string()),
                )));
            }
            continue;
        }
        // #14094: a line wholly inside a multi-line string literal holds no
        // code. Its text (`if x > 3 { return Err(e) }` in a help message)
        // selects no behavioral family; the literal's own rule below decides
        // whether the edited text keeps one `static_unknown`.
        let families = if added_string_continuations.contains(&added.new_side_line)
            || in_const_assertion
        {
            vec![ProbeFamily::StaticUnknown]
        } else {
            classify_changed_line_against(text, removed_counterpart)
                .into_iter()
                .filter(|family| propagation_subject.is_none() || *family != ProbeFamily::ErrorPath)
                .collect::<Vec<_>>()
        };
        // #3294: a changed simple `let` initializer that only lands in the
        // static-unknown catch-all retargets to its same-function predicate
        // uses when the binding reaches them directly. The changed
        // initializer stays causal evidence (before/after), so the finding
        // names the actual behavioral predicate instead of a generic
        // changed-syntax limitation.
        if families == [ProbeFamily::StaticUnknown]
            && skip_added_string_continuation(added.new_side_line, text)
        {
            continue;
        }
        if families == [ProbeFamily::StaticUnknown]
            && let Some(retargeted) =
                retarget_changed_binding_predicates(&build_context, added, text, &changed_lines)
        {
            // #14132: two changed bindings that are operands of one comparison
            // (`let hix = ..; let tix = ..; if hix < tix`) each retarget to
            // it. The comparison is one changed behavior, so it keeps the one
            // probe the first changed binding seeded. Bindings in different
            // terms of one line (`a < b && c < d`) keep their own probes.
            for seeded in retargeted {
                let already_retargeted = probes.iter().any(|kept| {
                    kept.probe.family == seeded.probe.family
                        && kept.probe.location.line == seeded.probe.location.line
                        && kept.probe.expression == seeded.probe.expression
                        && kept
                            .binding_relation
                            .as_ref()
                            .zip(seeded.binding_relation.as_ref())
                            .is_some_and(|(kept, seeded)| {
                                bindings_share_a_comparison(
                                    &seeded.predicate_expression,
                                    &kept.binding,
                                    &seeded.binding,
                                )
                            })
                });
                if !already_retargeted {
                    probes.push(seeded);
                }
            }
            continue;
        }
        // #11400: a changed `const` value is its readers' new return value.
        // When every same-file reader returns it on one line
        // (`const_reader_returns`, the rule `ripr repair` scopes by), the
        // finding moves to those returned expressions, the way #3294 moves a
        // changed `let` to its predicates; otherwise the line stays a
        // static-unknown const probe.
        if families == [ProbeFamily::StaticUnknown]
            && let Some(retargeted) =
                retarget_changed_const_readers(&build_context, added, text, &changed_lines)
        {
            probes.extend(retargeted);
            continue;
        }
        // RIPR-SPEC-0357: a changed `let` whose binding reaches the returned
        // expression unchanged keeps its generic static-unknown probe and
        // only gains the named flow as evidence.
        let return_flow = (families == [ProbeFamily::StaticUnknown])
            .then(|| changed_binding_return_flow(&build_context, added, text))
            .flatten();
        for family in families {
            if family == ProbeFamily::StaticUnknown
                && skip_added_string_continuation(added.new_side_line, text)
            {
                continue;
            }
            let before = family_before(
                &family,
                added.new_side_line,
                text,
                changed,
                &added_run_starts,
                &mut guard_edit_counterparts,
            )
            .map(|line| arm_before(&family, line, changed, old_source));
            let mut seeded = SeededProbe::from_probe(build_probe(
                &build_context,
                added,
                family,
                before,
                Some(text.to_string()),
            ));
            seeded.binding_return = return_flow.clone();
            probes.push(seeded);
        }
    }

    // Only candidate-side probes actually emitted for this file can carry the
    // edit. A parser shape that was filtered or downgraded cannot hide a note.
    // Select the first surviving projection per boundary, so a classified edit
    // cannot consume the fallback needed for a different line in the same body.
    if !unsafe_boundaries.is_empty() {
        let replacement_runs = changed
            .removed_lines
            .iter()
            .map(|old| added_run_start(old.new_side_line, &added_run_starts))
            .collect::<BTreeSet<_>>();
        let carriers = probes
            .iter()
            .enumerate()
            .map(|(index, seed)| (index, &seed.probe))
            .filter(|(_, probe)| probe.family != ProbeFamily::StaticUnknown)
            .filter_map(|(index, probe)| {
                let line = probe.location.line;
                let &(added, removed) = unsafe_context_lines.get(&line)?;
                // A predicate can be present on an edited line even when only
                // the statement beside it changed. Require the classified
                // expression to carry the edit; an unpaired replacement is
                // ambiguous, while every expression on a pure addition is new.
                let carries_edit = match removed {
                    Some(old) => {
                        (added == probe.expression && added != old)
                            || removed_span_of_shape(added, &probe.expression, old)
                                .is_some_and(|before| before != probe.expression)
                    }
                    None => !replacement_runs.contains(&added_run_start(line, &added_run_starts)),
                };
                carries_edit.then_some((index, (line, probe.owner.clone()?)))
            })
            .collect::<Vec<_>>();
        let classified = carriers
            .iter()
            .map(|(_, key)| key.clone())
            .collect::<BTreeSet<_>>();
        let mut retained = BTreeSet::new();
        let mut keep = vec![true; probes.len()];
        // #16302: a withdrawn boundary that carried an `unsafe_obligation`
        // hands it to the classified probes that carry the edit on its line
        // and owner; an unchanged predicate beside the edit gets nothing.
        let mut obligations = BTreeSet::new();
        for (index, boundary, context_only) in unsafe_boundaries {
            let probe = &probes[index].probe;
            let shadowed = context_only == super::classify::UnsafeBoundary::Enclosing
                && probe.owner.as_ref().is_some_and(|owner| {
                    classified.contains(&(probe.location.line, owner.clone()))
                });
            if shadowed
                && crate::analysis::classify::is_unsafe_obligation(probe)
                && let Some(owner) = probe.owner.clone()
            {
                obligations.insert((probe.location.line, owner));
            }
            keep[index] = !shadowed && retained.insert(boundary);
        }
        for (index, key) in &carriers {
            if obligations.contains(key) {
                probes[*index].enclosing_unsafe_obligation = true;
            }
        }
        probes = probes
            .into_iter()
            .zip(keep)
            .filter_map(|(probe, keep)| keep.then_some(probe))
            .collect();
    }

    let represented_lines = represented_replacements(changed, &probes);
    let represented_value_lines = represented_value_replacements(changed, &probes);
    for (removed_index, removed) in changed.removed_lines.iter().enumerate() {
        if crate::analysis::cancellation::checkpoint().is_err() {
            break;
        }
        let text = removed.text.trim();
        if text.is_empty()
            || text.starts_with("//")
            || skip_removed[removed_index]
            || removed_block_comments.contains(&removed.line)
        {
            continue;
        }
        // Local bound roles use reconstructed old syntax rather than candidate
        // line coincidences. External file context retains the index composer
        // authority used by the existing test-evidence exclusion.
        // Other families keep their existing candidate-coordinate handling.
        let is_test_evidence = if removed_bounds.lines[removed_index]
            || removed_bounds.field_declarations[removed_index]
        {
            file_is_composed_test_evidence(index, &changed.path)
                || removed_bounds.old_index.as_ref().is_some_and(|old| {
                    changed_line_is_test_evidence(
                        old,
                        &changed.path,
                        removed.line,
                        &old_test_module_ranges,
                    )
                })
        } else {
            changed_line_is_test_evidence(
                index,
                &changed.path,
                removed.new_side_line,
                &test_module_ranges,
            )
        };
        if is_test_evidence {
            continue;
        }
        // A guard-only arm edit replaced this line, and its predicate holds
        // the old guard; probing the old line again would read the same
        // guard as deleted behavior.
        if guard_edit_counterparts.contains(&removed.line) {
            continue;
        }
        if equal_constant_counterparts.contains(&removed.line) {
            continue;
        }
        if let Some(definition) = removed_macros
            .as_ref()
            .and_then(|map| map.owner_of_line(removed.line))
        {
            if removed_macro_seeded.insert((definition.name.clone(), definition.start_line)) {
                probes.push(SeededProbe::from_probe(build_probe(
                    &build_context,
                    removed,
                    ProbeFamily::StaticUnknown,
                    Some(text.to_string()),
                    None,
                )));
            }
            continue;
        }
        if should_ignore_changed_line(text)
            || removed_attribute_lines.contains(&removed.line)
            || removed_use_lines.contains(&removed.line)
        {
            continue;
        }
        // #14094: deleted string-literal text is not deleted code either.
        let families = if removed_bounds.lines[removed_index]
            || removed_string_continuations.contains(&removed.line)
            || removed_const_assertions.contains(&removed.line)
        {
            vec![ProbeFamily::StaticUnknown]
        } else {
            classify_changed_line(text)
        };
        for family in families {
            if family == ProbeFamily::StaticUnknown
                && skip_removed_string_continuation(removed, text)
            {
                continue;
            }
            // A bound replacement may collapse several old predicates into one.
            // Shared identifiers alone do not establish that the old subject
            // remained in the replacement's evidence.
            if (has_matching_added_line(
                removed,
                &family,
                changed,
                &added_static_only,
                &added_run_starts,
            ) || represented_lines.contains(&(removed.line, family.as_str())))
                && (!removed_bounds.lines[removed_index]
                    || probes
                        .iter()
                        .any(|seeded| seeded.probe.before.as_deref() == Some(text)))
            {
                continue;
            }
            // #14181: an edited line of a build-time `const { assert!(..) }`
            // block is judged by its replacement's probe, which carries this
            // text as `before`; the short operands (`N`) give the token
            // pairing above nothing to match.
            if family == ProbeFamily::StaticUnknown
                && removed_const_assertions.contains(&removed.line)
                && added_const_assertions.contains(&removed.new_side_line)
                && probes
                    .iter()
                    .any(|seeded| seeded.probe.before.as_deref() == Some(text))
            {
                continue;
            }
            if family == ProbeFamily::StaticUnknown
                && has_adjacent_reordered_added_line(removed, changed, &added_run_starts)
                && probes
                    .iter()
                    .any(|seeded| seeded.probe.before.as_deref() == Some(text))
            {
                continue;
            }
            // #14325: a removed bare literal (`1200`, `"v1",`, `true`) carries
            // no behavior beyond its value. When the added line that the
            // block pairing names as THIS removed line's replacement already
            // has a modeled-family probe whose `before` is this text, that
            // probe judges the replaced value, so a second, base-side
            // static-unknown catch-all would only keep verification refused
            // for code no test can reach any more. Pairing is by line
            // identity, not text: an equal literal deleted elsewhere in the
            // file keeps its own probe.
            if family == ProbeFamily::StaticUnknown
                && let Some(literal) = bare_literal_body(text)
                && replaced_literal_is_paired(removed, text, literal, changed, &probes)
            {
                continue;
            }
            // #7807: the same holds for any removed line that reads only the
            // catch-all because it is classified without its context (a tail
            // `x * 5` or `input`), when its block replacement's probe models
            // the value at that position (`return_value`, `error_path`) and
            // carries the WHOLE removed text as `before`. That probe already
            // judges the replaced code; the base-side twin only repeats it.
            // Any other replacement family (an operator swap read as
            // `call_deletion`) is a weaker model, so the twin stays.
            if family == ProbeFamily::StaticUnknown
                && represented_value_lines.contains(&removed.line)
            {
                continue;
            }
            // #9183: a deleted field declaration with no replacement is type
            // syntax in the old source, not a deleted construction. The
            // replacement checks above ran on the lexical family, so an
            // edited field keeps its before/after pairing.
            let family = if family == ProbeFamily::FieldConstruction
                && removed_bounds.field_declarations[removed_index]
            {
                ProbeFamily::StaticUnknown
            } else {
                family
            };
            probes.push(SeededProbe::from_probe(build_probe(
                &build_context,
                removed,
                family,
                Some(text.to_string()),
                None,
            )));
        }
    }

    // Post-hoc collision de-dup: if two probes got the same id, append .2, .3, …
    // to the 2nd+ occurrences (the first keeps its id as-is, i.e. ordinal 1).
    dedup_probe_ids(&mut probes);

    probes
}

/// Whether an added line that `replaced_line_counterpart` pairs with
/// `removed` carries a non-static-unknown probe whose `before` is the
/// removed text, or its literal body when the parser cut `before` to the
/// literal's span (a trailing `,`/`;`). The `nearby_removed_line` fallback
/// is not a pairing, so an unpaired deletion fails closed.
fn replaced_literal_is_paired(
    removed: &ChangedLine,
    text: &str,
    literal: &str,
    changed: &ChangedFile,
    probes: &[SeededProbe],
) -> bool {
    changed.added_lines.iter().any(|added| {
        changed
            .replaced_line_counterpart(added.new_side_line)
            .is_some_and(|counterpart| counterpart.line == removed.line)
            && probes.iter().any(|seeded| {
                seeded.probe.family != ProbeFamily::StaticUnknown
                    && seeded.probe.location.line == added.new_side_line
                    && seeded
                        .probe
                        .before
                        .as_deref()
                        .is_some_and(|before| before == text || before == literal)
            })
    })
}

/// #14333: whether a trimmed changed line inside an unsafe boundary names an
/// edit of its own. A `//` comment or a line of only closers and separators
/// (`}`, `})`, `);`) does not, so its probe keeps the boundary label.
pub(super) fn names_an_edit(text: &str) -> bool {
    !text.starts_with("//")
        && text
            .chars()
            .any(|character| !character.is_whitespace() && !"{}()[];,".contains(character))
}

/// Old-side lines of removed lines whose positional replacement (one map of
/// [`ChangedFile::replacement_counterparts`], built once per file) carries a
/// `return_value` or `error_path` probe whose `before` is the whole removed
/// text (#7807). A removed line holding more than one statement
/// (`*state = 1; x * 5`, a `;` before its end) is never included: the value
/// probe models only the returned expression, not the other statement.
fn represented_value_replacements(
    changed: &ChangedFile,
    probes: &[SeededProbe],
) -> std::collections::BTreeSet<usize> {
    let counterparts = changed.replacement_counterparts();
    probes
        .iter()
        .filter(|seeded| {
            matches!(
                seeded.probe.family,
                ProbeFamily::ReturnValue | ProbeFamily::ErrorPath
            )
        })
        .filter_map(|seeded| {
            let removed = counterparts.get(&seeded.probe.location.line)?;
            let text = removed.text.trim();
            let single_statement = !text.strip_suffix(';').unwrap_or(text).contains(';');
            (single_statement && seeded.probe.before.as_deref() == Some(text))
                .then_some(removed.line)
        })
        .collect()
}

/// True when a trimmed changed line is one literal and nothing else: a
/// number (sign, digits, `_`, one fractional `.`, type suffix), `true`/`false`,
/// or one quoted string/char (no raw or byte prefix), optionally followed by
/// a single `,` or `;`. Anything with an operator, call, path or second
/// token is not bare, so the removed-side probe stays (fail closed).
#[cfg(test)]
fn is_bare_literal_line(text: &str) -> bool {
    bare_literal_body(text).is_some()
}

/// The literal of a bare-literal line without its trailing `,`/`;`, or
/// `None` when the line is not one bare literal (see `is_bare_literal_line`).
fn bare_literal_body(text: &str) -> Option<&str> {
    let body = text
        .strip_suffix(',')
        .or_else(|| text.strip_suffix(';'))
        .unwrap_or(text)
        .trim_end();
    if body.is_empty() {
        return None;
    }
    if body == "true" || body == "false" {
        return Some(body);
    }
    if let Some(open) = body.chars().next()
        && (open == '"' || open == '\'')
    {
        let mut escaped = false;
        for (index, character) in body.char_indices().skip(1) {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == open {
                return (index + character.len_utf8() == body.len()).then_some(body);
            }
        }
        return None;
    }
    let digits = body.strip_prefix('-').unwrap_or(body);
    // At most one `.`, and only before a digit or at the end (`2.5`, `1.`),
    // so a method on a literal (`1.max`, `1.0.abs`) is not bare.
    let mut dots = digits.match_indices('.');
    let fractional = match (dots.next(), dots.next()) {
        (None, _) => true,
        (Some((index, _)), None) => digits[index + 1..]
            .chars()
            .next()
            .is_none_or(|next| next.is_ascii_digit()),
        (Some(_), Some(_)) => false,
    };
    let numeric = fractional
        && digits
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_digit())
        && digits.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '.'
        });
    numeric.then_some(body)
}

/// Which changed lines of one diff side are structural delimiters
/// (`}`, `} else {`) that the same contiguous changed run already speaks
/// for (#4216 row 5). Such a line is skipped only when the run holds a
/// behavioral line AND every block the line closes was opened inside that
/// run: the braces of a newly added function or branch then carry no
/// behavior of their own. A structural line that closes a block opened
/// outside the run is kept: a lone `} else {`, or `} else {` inserted with
/// `audit();` between existing `a();` and `b();`, moves existing code
/// into another branch, so the change stays an honest unknown instead of
/// being dropped. Runs are consecutive `line` values on that side, and the
/// run-local depth counts braces on comment/string-masked text.
fn structural_lines_covered_by_run(lines: &[ChangedLine]) -> Vec<bool> {
    let mut order = (0..lines.len()).collect::<Vec<_>>();
    order.sort_by_key(|&index| lines[index].line);
    let mut skip = vec![false; lines.len()];
    let mut run_start = 0;
    while run_start < order.len() {
        let mut run_end = run_start + 1;
        while run_end < order.len()
            && lines[order[run_end - 1]].line.checked_add(1) == Some(lines[order[run_end]].line)
        {
            run_end += 1;
        }
        let run = &order[run_start..run_end];
        let has_behavioral_line = run.iter().any(|&index| {
            let text = lines[index].text.trim();
            !should_ignore_changed_line(text) && !is_structural_delimiter_line(text)
        });
        if has_behavioral_line {
            let mut depth = 0usize;
            for &index in run {
                let masked = mask_comments_and_strings(lines[index].text.trim());
                let leading_closes = masked
                    .chars()
                    .take_while(|ch| *ch == '}' || ch.is_whitespace())
                    .filter(|ch| *ch == '}')
                    .count();
                skip[index] = is_structural_delimiter_line(lines[index].text.trim())
                    && depth >= leading_closes;
                let (opens, closes) = brace_delta(&masked);
                depth = depth.saturating_sub(closes) + opens;
            }
        }
        run_start = run_end;
    }
    skip
}

/// Retarget a changed simple `let` line to the same-function predicate
/// uses of its binding (#3294). Fails closed to `None` — keeping the
/// generic static-unknown path — unless at least one direct use
/// survives the scope rules at a line the diff itself does not change
/// (a directly changed predicate already carries its own probe).
fn retarget_changed_binding_predicates(
    context: &ProbeBuildContext<'_>,
    added: &ChangedLine,
    text: &str,
    changed_lines: &[usize],
) -> Option<Vec<SeededProbe>> {
    let (binding, initializer) = changed_let_binding(text)?;
    // Only a complete single-line declaration retargets: a multi-line
    // initializer's first added line would otherwise retarget with a
    // truncated initializer (and a false plain-value resolution), so it
    // fails closed to the generic per-line probes (#3294 review).
    if !text.ends_with(';') || masked_paren_delta(text) != 0 || masked_brace_delta(text) != 0 {
        return None;
    }
    let owner = find_owner_function(context.index, &context.changed.path, added.new_side_line)?;
    let resolution = resolve_changed_binding_uses(
        binding,
        initializer,
        &owner.body,
        owner.start_line,
        added.new_side_line,
    );
    let uses = match resolution {
        BindingPredicateResolution::DirectUses(uses) if !uses.is_empty() => uses,
        _ => return None,
    };
    // The removed counterpart of this replacement, when it is the same
    // binding's old initializer, becomes the probe's `before` evidence.
    let before_initializer = nearby_removed_line(
        added.new_side_line,
        text,
        context.changed,
        context.added_run_starts,
    )
    .and_then(|removed_text| {
        changed_let_binding(&removed_text).map(|(removed_binding, removed_initializer)| {
            (removed_binding.to_string(), removed_initializer.to_string())
        })
    })
    .and_then(|(removed_binding, removed_initializer)| {
        (removed_binding == binding).then_some(removed_initializer)
    });
    let mut retargeted = Vec::new();
    for use_site in uses {
        if changed_lines.contains(&use_site.predicate_line) {
            continue;
        }
        let predicate_line = ChangedLine {
            line: use_site.predicate_line,
            new_side_line: use_site.predicate_line,
            text: use_site.predicate_expression.clone(),
        };
        retargeted.push(SeededProbe::retargeted(
            build_probe(
                context,
                &predicate_line,
                ProbeFamily::Predicate,
                before_initializer.clone(),
                Some(use_site.initializer.clone()),
            ),
            use_site,
        ));
    }
    (!retargeted.is_empty()).then_some(retargeted)
}

/// #11400: retarget a changed single-line `const` declaration to the
/// returned expressions of its same-file readers (`const_reader_returns`).
/// `None` keeps the generic static-unknown probe: a multi-line declaration,
/// a reader without a one-line return of the name, or a reader return the
/// diff already changes (that line carries its own probe).
fn retarget_changed_const_readers(
    context: &ProbeBuildContext<'_>,
    added: &ChangedLine,
    text: &str,
    changed_lines: &[usize],
) -> Option<Vec<SeededProbe>> {
    // One plain declaration line: a brace could open or close an item on
    // the same line.
    if !text.trim_end().ends_with(';') || text.contains(['{', '}']) {
        return None;
    }
    // Only a value that really changed: the removed declaration of the same
    // name pairs with this one, and the two evaluate differently.
    let pairs = crate::analysis::classify::ChangedConsts::from_changed_files([context.changed]);
    let change = pairs.lookup(&context.changed.path, added.line)?;
    if !crate::analysis::classify::const_value_changes(change) {
        return None;
    }
    let readers = crate::analysis::classify::const_reader_returns(
        context.root,
        text,
        added.line,
        &context.changed.path,
        context.index,
    );
    if readers.is_empty()
        || readers
            .iter()
            .any(|shape| changed_lines.contains(&shape.start_line()))
    {
        return None;
    }
    Some(
        readers
            .iter()
            .map(|shape| {
                let line = ChangedLine {
                    line: shape.start_line(),
                    new_side_line: shape.start_line(),
                    text: shape.text.to_string(),
                };
                let mut seeded = SeededProbe::from_probe(build_probe(
                    context,
                    &line,
                    ProbeFamily::ReturnValue,
                    None,
                    Some(shape.text.to_string()),
                ));
                seeded.const_reader = true;
                seeded
            })
            .collect(),
    )
}

/// Name the return flow of a changed complete single-line `let` (RIPR-SPEC-0357).
fn changed_binding_return_flow(
    context: &ProbeBuildContext<'_>,
    added: &ChangedLine,
    text: &str,
) -> Option<ChangedBindingReturnFlow> {
    let (binding, initializer) = changed_let_binding(text)?;
    if !text.ends_with(';') || masked_paren_delta(text) != 0 || masked_brace_delta(text) != 0 {
        return None;
    }
    // One statement on the line: a second `let` after `;` could shadow it.
    if !is_single_statement(initializer) {
        return None;
    }
    let owner = find_owner_function(context.index, &context.changed.path, added.new_side_line)?;
    resolve_changed_binding_return(
        binding,
        initializer,
        &owner.body,
        owner.start_line,
        added.new_side_line,
    )
}

fn canonical_probe_text(changed_head: &str, parser_expression: &str) -> String {
    let changed_head = changed_head.trim();
    if is_wildcard_discard_binding(changed_head) {
        changed_head.to_string()
    } else {
        parser_expression.to_string()
    }
}

fn parser_span_for_canonical_shape(
    canonical_text: &str,
    shape: &super::classify::ParserProbeShape<'_>,
) -> Option<ParserByteSpan> {
    if canonical_text != shape.text {
        return None;
    }
    ParserByteSpan::same_line(shape.text, shape.start_byte)
}

/// For any id that appears more than once, rewrite the 2nd+ occurrences to
/// append `.2`, `.3`, … (ordinal-based collision suffix).
///
/// Occurrences of one expression keep encounter order, so repeated identical
/// lines get the ordinals they always did. Distinct expressions that share an
/// eight-hex fingerprint (#8838) rank by their full payload digest instead:
/// the same pair gets the same two ids whichever the diff lists first.
fn dedup_probe_ids(probes: &mut [SeededProbe]) {
    let keyed = probes
        .iter()
        .map(|seeded| {
            let probe = &seeded.probe;
            let owner = probe.owner.as_ref().map_or("", |owner| owner.0.as_str());
            let expression = normalize_rust_expression(&probe.expression);
            (
                probe.id.0.clone(),
                collision_rank_key(&probe.id.0, owner, &expression),
            )
        })
        .collect::<Vec<_>>();
    let entries = keyed
        .iter()
        .map(|(base, key)| (base.as_str(), *key))
        .collect::<Vec<_>>();
    for (seeded, ordinal) in probes.iter_mut().zip(collision_ordinals(&entries)) {
        if ordinal > 1 {
            seeded.probe.id.0 = format!("{}.{ordinal}", seeded.probe.id.0);
        }
    }
}

/// Whether `after` only respells `before` in a way the compiler resolves to
/// the same program: an elided lifetime argument written out
/// (`Chunk` -> `Chunk<'_>`, the `elided_lifetimes_in_paths` lint) or a
/// primitive integer constant moved from its deprecated module to the
/// associated constant (`core::i32::MAX` -> `i32::MAX`). Anything else,
/// including a line that differs elsewhere, stays probed.
fn is_behavior_neutral_respelling(after: &str, before: &str) -> bool {
    // A line that differs only in leading or trailing whitespace is a pure
    // reformat, which is also neutral; a byte-identical pair is not an edit.
    let raw_differs = after != before;
    let (after, before) = (after.trim(), before.trim());
    // String and comment text is output or prose, so a line holding either is
    // never a respelling. A position-observing macro (`line!`, `column!`)
    // expands from where it sits, so even a reindent moves its value.
    let prose = |line: &str| {
        line.contains('"')
            || line.contains("//")
            || line.contains("/*")
            || observes_tokens(line)
            || observes_position(line)
    };
    !prose(after)
        && !prose(before)
        && raw_differs
        && neutral_spelling(after) == neutral_spelling(before)
}

/// Whether `after` differs from `before` only in runs of formatting whitespace
/// or in spacing before a trailing line comment, so the active tokens are
/// unchanged (#9166). Uses the same Rust expression normalization as finding
/// ids. Fails closed when indentation changes, the texts are identical, or
/// either side sits on a position-observing macro line or a multi-line string
/// literal continuation (the caller's guards).
fn is_whitespace_or_comment_spacing_only_change(after: &str, before: &str) -> bool {
    if after == before {
        return false;
    }
    let indent = |text: &str| text.len() - text.trim_start().len();
    if after.get(..indent(after)) != before.get(..indent(before)) {
        return false;
    }
    normalize_rust_expression(after) == normalize_rust_expression(before)
}

/// Whether `after` is `before` with integer literals respelled to the same
/// value (`Some(0x15)` for `Some(21)`, `1_000` for `1000`), the literals'
/// suffixes unchanged and everything around them the same. Text holding a
/// string, character or macro is never a respelling: its characters or
/// expansion may observe the spelling.
fn is_integer_respelling(after: &str, before: &str) -> bool {
    let observes = |text: &str| text.contains(['"', '\'', '!']);
    after != before
        && !observes(after)
        && !observes(before)
        && canonical_integer_literals(after) == canonical_integer_literals(before)
}

/// `text` with each plain integer literal (decimal, `0x`, `0o` or `0b`, with
/// optional `_` separators and an integer suffix) rewritten as its decimal
/// value. A literal that is part of a longer token (an identifier, a float,
/// a tuple index after `.`) or too large for `u128` is left as written.
fn canonical_integer_literals(text: &str) -> String {
    const SUFFIXES: [&str; 12] = [
        "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
    ];
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let free_start = text[..at]
            .chars()
            .next_back()
            .is_none_or(|prev| !(prev.is_alphanumeric() || matches!(prev, '_' | '.')));
        if !(byte.is_ascii_digit() && free_start) {
            let ch = text[at..].chars().next().unwrap_or(' ');
            out.push(ch);
            at += ch.len_utf8();
            continue;
        }
        let (radix, digits_at) = match (byte, bytes.get(at + 1)) {
            (b'0', Some(b'x')) => (16, at + 2),
            (b'0', Some(b'o')) => (8, at + 2),
            (b'0', Some(b'b')) => (2, at + 2),
            _ => (10, at),
        };
        let mut end = digits_at;
        while end < bytes.len()
            && (bytes[end] == b'_'
                || char::from(bytes[end]).is_digit(if radix == 16 { 16 } else { 10 }))
        {
            end += 1;
        }
        // An `e` after a decimal run, or `.` and a digit, makes a float.
        let digits = text[digits_at..end].replace('_', "");
        let rest = &text[end..];
        let suffix = SUFFIXES
            .iter()
            .find(|suffix| rest.starts_with(**suffix))
            .copied()
            .unwrap_or("");
        let after = rest[suffix.len()..].chars().next();
        let boundary = after.is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_'))
            && !(rest.starts_with('.') && rest[1..].starts_with(|ch: char| ch.is_ascii_digit()));
        let value = u128::from_str_radix(&digits, radix).ok();
        match value {
            Some(value) if boundary && !digits.is_empty() => {
                out.push_str(&value.to_string());
                out.push_str(suffix);
            }
            _ => out.push_str(&text[at..end + suffix.len()]),
        }
        at = end + suffix.len();
    }
    out
}

/// Whether a block of added lines only rewraps and respells the block of
/// removed lines it replaced: the same statement joined or split across a
/// different number of lines (`= \n Index::new(core::isize::MAX - 1);` joined
/// onto one line as `isize::MAX`). Each side is joined with whitespace
/// normalized. A pure reformat whose joined token streams are identical is
/// behavior-neutral too, as is a rewrap that only respells. Blocks beyond
/// `MAX_REWRAP_LINES` stay probed.
fn is_behavior_neutral_rewrap(after: &[&str], before: &[&str]) -> bool {
    const MAX_REWRAP_LINES: usize = 8;
    if after.len() > MAX_REWRAP_LINES || before.len() > MAX_REWRAP_LINES {
        return false;
    }
    let prose = |line: &&str| {
        line.contains('"')
            || line.contains("//")
            || line.contains("/*")
            || observes_tokens(line)
            || observes_position(line)
            || has_whitespace_char_literal(line)
    };
    if after.iter().any(prose) || before.iter().any(prose) {
        return false;
    }
    // Bracket-adjacent spacing inside a line (`{ a + b }` on one line, split
    // as `{` / `a + b` / `}` across three) is formatting too, but a space can
    // be content inside a character literal, so the squeezed comparison
    // below fails closed when any line holds a single quote.
    let quoted = after
        .iter()
        .chain(before.iter())
        .any(|line| line.contains('\''));
    let (after, before) = (join_tokens(after), join_tokens(before));
    neutral_spelling(&after) == neutral_spelling(&before)
        || (!quoted
            && neutral_spelling(&squeeze_bracket_spaces(&after))
                == neutral_spelling(&squeeze_bracket_spaces(&before)))
}

/// `text` with spaces beside a delimiter removed, where spacing never
/// separates Rust tokens (`{ a }` and `{a}` read alike, also inside macro
/// token trees: a delimiter bounds its group, so spacing beside it is
/// invisible there too). Punctuation is excluded — squeezing beside `<`,
/// `,`, or `;` could merge two puncts into one joint punct (`-` `>` into
/// `->`, `-` `,` into `-,`), which macro matching distinguishes. Interior
/// spacing elsewhere is kept, so `a & &b` and `a && b` stay different, as
/// do separated range dots.
fn squeeze_bracket_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ' '
            && (matches!(out.chars().last(), Some('(' | '[' | '{'))
                || matches!(chars.peek(), Some(')' | ']' | '}')))
        {
            continue;
        }
        out.push(c);
    }
    out
}

/// `lines` joined into one statement: whitespace runs collapse to one space,
/// and a wrap point drops its space beside an opening or closing bracket, a
/// comma, a semicolon or a dot, where a wrap never changes the tokens
/// (`foo(\n  a)` and `foo(a)` read alike). Interior spacing is kept, so
/// `a & &b` and `a && b` stay different.
fn join_tokens(lines: &[&str]) -> String {
    let mut out = String::new();
    for line in lines {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        let Some(first) = line.chars().next() else {
            continue;
        };
        // Two dots are one range token when joint and two tokens when
        // separated, so a wrap between them keeps its space.
        let mut tail = out.chars().rev();
        let (last, before_last) = (tail.next(), tail.next());
        let dots = (last == Some('.') && before_last == Some('.'))
            || (first == '.' && last == Some('.'))
            || (first == '.' && line.chars().nth(1) == Some('.'));
        // A wrap before `,` or `;` after another punct would join the two
        // into one joint punct (`-` `,` into `-,`) when the space drops,
        // which macro matching distinguishes, so that space is kept.
        // Joining beside a dot can manufacture a float token: `1\n.0`
        // and `1.\n0` are not the single literal `1.0` in a macro. Keep
        // those boundaries; a named method continuation still joins.
        let numeric_dot = (first == '.'
            && last.is_some_and(|c| c.is_ascii_digit() || c == '_')
            && line
                .chars()
                .nth(1)
                .is_none_or(|c| c.is_ascii_digit() || !continues_identifier(c)))
            || (last == Some('.') && before_last.is_some_and(|c| c.is_ascii_digit() || c == '_'));
        let joint = matches!(first, ',' | ';')
            && matches!(last, Some(c) if c.is_ascii_punctuation() && !matches!(c, '(' | '[' | '{'));
        if let Some(last) = last
            && (dots
                || numeric_dot
                || joint
                || !(matches!(last, '(' | '[' | '{' | '.')
                    || matches!(first, ')' | ']' | '}' | '.' | ',' | ';')))
        {
            out.push(' ');
        }
        out.push_str(&line);
    }
    out
}

/// A changed line that is only closing braces (`}`, `};`, `},`) and lies
/// outside every indexed function span, in a file that has indexed functions
/// (#10090). Typically it closes a `trait`, `impl`, `mod` or `struct` body
/// (diff alignment often reports an existing item's closer as added when new
/// items are appended after it); the check is positional and does not look at
/// the kind of item. It holds no expression, and the items it delimits are
/// probed through their own changed lines. A closer on or inside a function
/// span can end a branch that moves existing code, so it keeps its probe
/// (#4216); so does a file with no indexed functions or no file facts, where
/// "outside every function" is not established.
fn is_item_level_closing_brace(index: &RustIndex, path: &Path, line: usize, text: &str) -> bool {
    is_closers_only(text)
        && find_file_facts(index, path).is_some_and(|facts| !facts.functions.is_empty())
        && find_owner_function(index, path, line).is_none()
}

/// A function's own closing `}` that git's diff slider reported as added
/// (#15270). Appending an item after a function (`agent stub --write` adds
/// `#[cfg(test)] mod ripr_tests { .. }`) lets git align the function's old
/// closer with the new item's closer, so the function's `}` reads as the
/// first line of the added run and the item's closer as unchanged context.
/// Both alignments describe the same two files; this one is chosen only when
/// the alternative leaves nothing to probe:
///
/// - the line is closers only and is its owner function's `end_line`;
/// - the added lines run contiguously from it to some line `b`;
/// - line `b + 1` is unchanged context with the same text; and
/// - that context line is an item-level closer, which seeds no probe either
///   way (#10090).
///
/// Then sliding the added run down one line makes the function's closer
/// context and the item's closer the added line, so no behavior changed on
/// this line. A closer that ends a new branch inside a function is not its
/// function's `end_line`, so it keeps its probe (#4216).
fn is_slid_function_closer(index: &RustIndex, changed: &ChangedFile, added_index: usize) -> bool {
    let Some(added) = changed.added_lines.get(added_index) else {
        return false;
    };
    let line = added.new_side_line;
    if !is_closers_only(&added.text)
        || find_owner_function(index, &changed.path, line).is_none_or(|f| f.end_line != line)
    {
        return false;
    }
    let mut run_end = line;
    for next in changed.added_lines.iter().skip(added_index + 1) {
        if next.new_side_line != run_end + 1 {
            break;
        }
        run_end = next.new_side_line;
    }
    if run_end == line {
        return false;
    }
    let context_line = run_end + 1;
    if changed
        .added_lines
        .iter()
        .any(|other| other.new_side_line == context_line)
    {
        return false;
    }
    let Some(context_text) = find_file_facts(index, &changed.path).and_then(|facts| {
        facts
            .source
            .lines()
            .nth(context_line - 1)
            .map(str::to_string)
    }) else {
        return false;
    };
    // A slide needs byte-identical lines: indentation must match, so a nested
    // closer never pairs with an outer one. Only a CRLF carriage return is
    // ignored (`lines()` already strips it from the context side).
    context_text.trim_end_matches('\r') == added.text.trim_end_matches('\r')
        && is_item_level_closing_brace(index, &changed.path, context_line, &context_text)
}

/// Text that is only closing delimiters (`}`, `};`, `},`, `)`, `]`) once
/// comments and strings are masked.
fn is_closers_only(text: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    let body = masked.trim().trim_end_matches([';', ',']).trim_end();
    !body.is_empty()
        && body
            .chars()
            .all(|ch| matches!(ch, '}' | ')' | ']') || ch.is_whitespace())
}

/// 1-based lines of `source` that continue a multi-line outer or inner
/// attribute (`#![allow(\n    clippy::x,\n)]`): every line after the one whose
/// first token is `#[` or `#![`, through the line that closes its bracket.
/// Read from comment/string-masked text. Fail closed: the closing line counts
/// only when nothing but whitespace follows the bracket (`)] fn f() {` does
/// not), and an attribute that never closes marks nothing.
fn attribute_continuation_lines(source: &str) -> std::collections::BTreeSet<usize> {
    let masked = mask_comments_and_strings(source);
    let lines = masked.lines().collect::<Vec<_>>();
    let mut out = std::collections::BTreeSet::new();
    let mut at = 0;
    while at < lines.len() {
        let rest = lines[at].trim_start();
        let Some(open) = rest.strip_prefix("#![").or_else(|| rest.strip_prefix("#[")) else {
            at += 1;
            continue;
        };
        let mut depth = 1usize;
        let mut text = open;
        let mut end = at;
        let closed = loop {
            let mut tail_after_close = None;
            for (offset, ch) in text.char_indices() {
                match ch {
                    '[' => depth += 1,
                    ']' => {
                        depth -= 1;
                        if depth == 0 {
                            tail_after_close = Some(&text[offset + 1..]);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(tail) = tail_after_close {
                break Some(tail.trim().is_empty());
            }
            end += 1;
            match lines.get(end) {
                Some(next) => text = next,
                None => break None,
            }
        };
        let Some(clean_close) = closed else {
            at += 1;
            continue;
        };
        if end > at {
            // 1-based: line index `at` is line `at + 1`.
            let last = if clean_close { end } else { end - 1 };
            out.extend(at + 2..=last + 1);
        }
        at = end + 1;
    }
    out
}

/// 1-based lines of `source` that continue a multi-line `use` declaration
/// (`use std::collections::{\n    BTreeMap,\n    HashMap,\n};`): every line
/// after the one whose first token is `use` or `pub use`, through the line
/// holding the terminating `;`. The openers are exactly the single-line forms
/// `should_ignore_changed_line` skips, so a visibility-qualified re-export
/// (`pub(crate) use`) keeps its probes on every line. Read from
/// comment/string-masked text. Fail closed: the closing line counts only when
/// nothing but whitespace follows the `;`, and a declaration that never
/// closes, closes outside its braces, or holds a character no `use` tree can
/// hold marks nothing, and neither does a line inside a token-observing
/// macro invocation ([`token_macro_lines`]). A declaration that opens on the
/// line where the previous one closed (`}; use b::{`) is not an opener, so its
/// entries keep their probes.
fn use_continuation_lines(source: &str) -> std::collections::BTreeSet<usize> {
    let mut out = std::collections::BTreeSet::new();
    // Cheap reject: most files hold no wrapped import.
    if !source.contains("use ") {
        return out;
    }
    let masked = mask_comments_and_strings(source);
    let lines = masked.lines().collect::<Vec<_>>();
    let mut at = 0;
    while at < lines.len() {
        let rest = lines[at].trim_start();
        let Some(mut text) = rest
            .strip_prefix("pub use ")
            .or_else(|| rest.strip_prefix("use "))
        else {
            at += 1;
            continue;
        };
        let mut depth = 0usize;
        let mut end = at;
        // `Some(clean)` once the terminating `;` is found; `clean` is whether
        // only whitespace follows it. `None` when the text is not a `use` tree.
        let closed = 'scan: loop {
            for (offset, ch) in text.char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' => match depth.checked_sub(1) {
                        Some(next) => depth = next,
                        None => break 'scan None,
                    },
                    ';' if depth == 0 => {
                        break 'scan Some(text[offset + 1..].trim().is_empty());
                    }
                    ':' | ',' | '*' | '_' | '#' | '$' => {}
                    ch if ch.is_alphanumeric() || ch.is_whitespace() => {}
                    _ => break 'scan None,
                }
            }
            end += 1;
            match lines.get(end) {
                Some(next) => text = next,
                None => break None,
            }
        };
        let Some(clean_close) = closed else {
            at += 1;
            continue;
        };
        if end > at {
            // 1-based: line index `at` is line `at + 1`.
            let last = if clean_close { end } else { end - 1 };
            out.extend(at + 2..=last + 1);
        }
        at = end + 1;
    }
    // A token-observing macro (`stringify!`, `assert!`, ..) turns its
    // arguments into data, so import-shaped tokens inside one are not an
    // import and keep their probes.
    if !out.is_empty() {
        let observed = token_macro_lines(source);
        out.retain(|line| !observed.contains(line));
    }
    out
}

/// 1-based lines of `source` that hold string or comment text, or sit inside
/// a token- or position-observing macro (see [`token_macro_lines`] and
/// [`position_macro_lines`]), read from the
/// whole file so a continuation line inside a multi-line literal counts (the
/// per-line quote check cannot see it). A line whose only masked spans are
/// character literals (`'x'`) holds code, which the mask also erases.
fn prose_lines(source: &str) -> std::collections::BTreeSet<usize> {
    let masked = mask_comments_and_strings(source);
    let mut lines = source
        .lines()
        .zip(masked.lines())
        .enumerate()
        .filter(|(_, (original, masked))| {
            original != masked && !only_char_literals(original, masked)
        })
        .map(|(at, _)| at + 1)
        .collect::<std::collections::BTreeSet<_>>();
    lines.extend(token_macro_lines(source));
    lines.extend(position_macro_lines(source));
    lines
}

/// Whether every span the mask erased from `original` is shaped like a
/// character literal: quote, up to a dozen bytes without a double quote,
/// quote.
fn only_char_literals(original: &str, masked: &str) -> bool {
    let (original, masked) = (original.as_bytes(), masked.as_bytes());
    let mut at = 0;
    while at < original.len() {
        if original.get(at) == masked.get(at) {
            at += 1;
            continue;
        }
        let start = at;
        while at < original.len() && original.get(at) != masked.get(at) {
            at += 1;
        }
        let span = &original[start..at];
        let char_shaped = span.len() <= 12
            && span.first() == Some(&b'\'')
            && span.last() == Some(&b'\'')
            && !span.contains(&b'"');
        if !char_shaped {
            return false;
        }
    }
    true
}

/// Macros that render an argument as source text (`stringify!`, the failure
/// message of `assert!` and `assert_matches!`, `dbg!`), so a respelled path
/// inside one changes the produced string. `assert_eq!` and `assert_ne!` print
/// operand values, not source text, and are not listed.
const TOKEN_MACROS: [&str; 6] = [
    "stringify",
    "dbg",
    "assert",
    "debug_assert",
    "assert_matches",
    "debug_assert_matches",
];

/// Rust's `Pattern_White_Space`: the whitespace the lexer skips between a
/// macro name, its `!` and its delimiter (ASCII plus U+0085, U+200E/F, U+2028/9).
fn is_rust_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n'
            | '\u{b}'
            | '\u{c}'
            | '\r'
            | ' '
            | '\u{85}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// Byte offset of the first non-whitespace char of `text` at or after `from`.
fn skip_rust_whitespace(text: &str, from: usize) -> usize {
    let rest = &text[from..];
    from + rest.len() - rest.trim_start_matches(is_rust_whitespace).len()
}

/// Whether `ch` can continue a Rust identifier. Every non-ASCII char except
/// Rust whitespace counts, so combining marks and other identifier
/// continuations never split a name.
fn continues_identifier(ch: char) -> bool {
    !is_rust_whitespace(ch) && (ch.is_alphanumeric() || ch == '_' || !ch.is_ascii())
}

/// Macros that expand from their source position (`line!`, `column!`), so a
/// rewrap or reindent changes their value even when every token is unchanged.
const POSITION_MACROS: [&str; 2] = ["line", "column"];

/// Each invocation of a macro named in `names` in `masked` text as the byte
/// offset of its name and of the first byte after its `!`. Trivia
/// (whitespace, and comments the mask turned into spaces) may sit before the
/// bang, as Rust allows. A name inside a longer identifier, or a `!=`
/// comparison, is not an invocation.
fn macro_bangs(masked: &str, names: &[&str]) -> Vec<(usize, usize)> {
    let bytes = masked.as_bytes();
    let mut found = Vec::new();
    for name in names {
        for (at, _) in masked.match_indices(name) {
            let before_ok = masked[..at]
                .chars()
                .next_back()
                .is_none_or(|ch| !continues_identifier(ch));
            let after = at + name.len();
            let after_ok = masked[after..]
                .chars()
                .next()
                .is_none_or(|ch| !continues_identifier(ch));
            if !before_ok || !after_ok {
                continue;
            }
            let cursor = skip_rust_whitespace(masked, after);
            if bytes.get(cursor) == Some(&b'!') && bytes.get(cursor + 1) != Some(&b'=') {
                found.push((at, cursor + 1));
            }
        }
    }
    found
}

/// Whether `line` holds a token-observing macro invocation. A single-line
/// check for callers without the whole file; [`token_macro_lines`] also
/// covers the continuation lines of a multi-line invocation.
fn observes_tokens(line: &str) -> bool {
    !macro_bangs(&mask_comments_and_strings(line), &TOKEN_MACROS).is_empty()
}

/// Whether `line` holds a position-observing macro invocation (`line!` or
/// `column!`): its expansion is the source position it sits at, so moving
/// the line changes the program even when its tokens are untouched.
fn observes_position(line: &str) -> bool {
    !macro_bangs(&mask_comments_and_strings(line), &POSITION_MACROS).is_empty()
}

/// Whether `line` holds a character or byte literal whose content is one
/// whitespace character (`' '`, `'\t'` written with a real tab). Joining
/// lines collapses whitespace runs, so that content would be erased from
/// the comparison and a changed literal could read as a pure reformat.
fn has_whitespace_char_literal(line: &str) -> bool {
    let chars = line.chars().collect::<Vec<_>>();
    // `char::is_whitespace`, not the lexer's narrower Pattern_White_Space:
    // joining collapses every Unicode whitespace (a no-break space too).
    chars
        .windows(3)
        .any(|window| window[0] == '\'' && window[1].is_whitespace() && window[2] == '\'')
}

/// 1-based lines of `source` inside a token-observing macro invocation, from
/// the macro name through its closing delimiter, read from the masked file so
/// a name inside a string or comment does not count. An invocation that never
/// closes runs to the end of the file, which keeps its probes.
fn token_macro_lines(source: &str) -> std::collections::BTreeSet<usize> {
    macro_invocation_lines(source, &TOKEN_MACROS)
}

/// 1-based lines of `source` inside a position-observing macro invocation
/// (`line!`, `column!`), from the macro name through its closing delimiter,
/// with the same whole-file read as [`token_macro_lines`]. A name and its `!`
/// may sit on different lines, where no single line names the macro, so the
/// per-line [`observes_position`] alone cannot be the guard: a rewrap or
/// reindent of the split invocation still moves the expansion's position.
fn position_macro_lines(source: &str) -> std::collections::BTreeSet<usize> {
    macro_invocation_lines(source, &POSITION_MACROS)
}

/// 1-based lines of `source` inside an invocation of a macro named in
/// `names`, from the macro name through its closing delimiter, read from the
/// masked file so a name inside a string or comment does not count. An
/// invocation that never closes runs to the end of the file, which keeps its
/// probes.
fn macro_invocation_lines(source: &str, names: &[&str]) -> std::collections::BTreeSet<usize> {
    let masked = mask_comments_and_strings(source);
    let newlines = masked
        .bytes()
        .enumerate()
        .filter(|(_, byte)| *byte == b'\n')
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    let line_of = |at: usize| newlines.partition_point(|&newline| newline < at) + 1;
    macro_invocation_extents(&masked, names)
        .into_iter()
        .flat_map(|(at, end)| line_of(at)..=line_of(end))
        .collect()
}

/// Byte extents `(name offset, closing delimiter offset)` of each invocation
/// of a macro named in `names` in `masked` text, outermost first. An
/// invocation that never closes ends at `masked.len()` and is the last entry,
/// since it already covers every later invocation.
pub(super) fn macro_invocation_extents(masked: &str, names: &[&str]) -> Vec<(usize, usize)> {
    let bytes = masked.as_bytes();
    let mut extents = Vec::new();
    let mut bangs = macro_bangs(masked, names);
    bangs.sort_unstable();
    let mut covered_to = 0usize;
    for (at, after_bang) in bangs {
        if at < covered_to {
            continue;
        }
        let cursor = skip_rust_whitespace(masked, after_bang);
        if !matches!(bytes.get(cursor), Some(b'(' | b'[' | b'{')) {
            continue;
        }
        let mut depth = 0usize;
        let mut end = bytes.len();
        for (offset, byte) in bytes[cursor..].iter().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = cursor + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        extents.push((at, end));
        if end == bytes.len() {
            break;
        }
        covered_to = end;
    }
    extents
}

fn neutral_spelling(line: &str) -> String {
    const INTS: [&str; 12] = [
        "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
    ];
    let mut out = line.replace("<'_>", "").replace("<'_, ", "<");
    for int in INTS {
        for root in ["core", "std"] {
            for item in ["MAX", "MIN"] {
                let from = format!("{root}::{int}::{item}");
                let to = format!("{int}::{item}");
                let mut rewritten = String::with_capacity(out.len());
                let mut rest = out.as_str();
                while let Some(at) = rest.find(&from) {
                    // Only a free-standing path: a longer path or identifier
                    // ending in `core`/`std` resolves differently.
                    let free = rest[..at]
                        .chars()
                        .next_back()
                        .is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_' || ch == ':'));
                    rewritten.push_str(&rest[..at]);
                    rewritten.push_str(if free { &to } else { &from });
                    rest = &rest[at + from.len()..];
                }
                rewritten.push_str(rest);
                out = rewritten;
            }
        }
    }
    out
}

/// Per-file state for wrapped-signature handling (#8999): header-bound lines
/// parsed lazily once, and each function's body-opening line found once.
#[derive(Default)]
struct SignatureContext {
    bounds: std::cell::OnceCell<Vec<bool>>,
    open_lines: std::cell::RefCell<std::collections::BTreeMap<usize, Option<usize>>>,
}

/// The line holding the body-opening `{` of `function`, when its signature
/// spans physical lines (`start_line..=open_line`). `None` for a body-less
/// declaration, a one-line body (`fn f() { x }`) or an unreadable shape: a
/// signature is grouped only when its extent is unambiguous (#8999).
fn signature_open_line(
    index: &RustIndex,
    path: &Path,
    function: &crate::analysis::rust_index::FunctionSummary,
    line: usize,
    cx: &SignatureContext,
) -> Option<usize> {
    /// Bound on the downward walk; a longer header is not grouped.
    const MAX_SIGNATURE_LINES: usize = 64;
    // Cheap pre-filter: a line far below the `fn` line is never in the header,
    // so no source is read or masked for it.
    if line < function.start_line || line - function.start_line > MAX_SIGNATURE_LINES {
        return None;
    }
    if let Some(found) = cx.open_lines.borrow().get(&function.start_line) {
        return *found;
    }
    let found = scan_signature_open_line(index, path, function, MAX_SIGNATURE_LINES);
    cx.open_lines
        .borrow_mut()
        .insert(function.start_line, found);
    found
}

fn scan_signature_open_line(
    index: &RustIndex,
    path: &Path,
    function: &crate::analysis::rust_index::FunctionSummary,
    max_lines: usize,
) -> Option<usize> {
    let facts = find_file_facts(index, path)?;
    let count = function.end_line.checked_sub(function.start_line)?;
    // Only a bounded window from the `fn` line is masked (that line starts in
    // code, so the window starts outside any comment or string). Comment and
    // string text is masked (length and lines preserved), so a trailing
    // `// note {` or a brace in a literal cannot move the extent.
    let window = facts
        .source
        .lines()
        .skip(function.start_line.checked_sub(1)?)
        .take(count.min(max_lines) + 1)
        .collect::<Vec<_>>()
        .join("\n");
    let masked = mask_comments_and_strings(&window);
    for (offset, raw) in masked.lines().enumerate() {
        let text = raw.trim();
        if text.contains('{') {
            return (text.ends_with('{') && text.matches('{').count() == 1)
                .then_some(function.start_line + offset);
        }
        if text.ends_with(';') {
            return None;
        }
    }
    None
}

/// Whether an added `text` line belongs to the signature of a NEW function
/// whose body lines are added too: the signature (one line, or the physical
/// lines from the `fn` line through the line opening the body) starts on the
/// owner's first line, no line of its span was removed and no removed line
/// declared a function of the same name (so the signature did not change, even
/// when git pairs the old signature with an unrelated inserted line), and
/// another added body line carries the behavior. A signature has no runtime
/// behavior of its own (Rust has no default arguments), so probing it, once
/// per physical line for a wrapped one, only repeats the body findings. One-line
/// bodies keep their probes.
fn opens_new_function_with_added_body(
    index: &RustIndex,
    changed: &ChangedFile,
    added_index: usize,
    cx: &SignatureContext,
) -> bool {
    let line = changed.added_lines[added_index].new_side_line;
    let Some(function) = find_owner_function(index, &changed.path, line) else {
        return false;
    };
    let Some(open_line) = signature_open_line(index, &changed.path, function, line, cx) else {
        return false;
    };
    line <= open_line
        && function.end_line > open_line
        && !is_signature_type_bound(index, changed, added_index, cx)
        && changed
            .added_lines
            .iter()
            .any(|added| added.new_side_line == function.start_line)
        && !changed.removed_lines.iter().any(|removed| {
            (function.start_line..=function.end_line).contains(&removed.new_side_line)
                || declares_fn_named(&removed.text, &function.name)
        })
        && changed.added_lines.iter().any(|other| {
            other.new_side_line > open_line
                && other.new_side_line <= function.end_line
                && !should_ignore_changed_line(other.text.trim())
        })
}

/// The position of the emitted probe that already carries this multi-line
/// signature's change, when this added line is a later physical line of the
/// same declaration (#8999). The first retained line keeps the probe (its id
/// and span stay stable); only lines of one function's header from `fn`
/// through the body-opening line group. Reads emitted probes, never assumes
/// one: a carrier line a later filter dropped leaves this line its own probe.
fn signature_carrier_probe(
    index: &RustIndex,
    changed: &ChangedFile,
    added_index: usize,
    emitted: &[SeededProbe],
    cx: &SignatureContext,
) -> Option<usize> {
    let line = changed.added_lines[added_index].new_side_line;
    let function = find_owner_function(index, &changed.path, line)?;
    let open_line = signature_open_line(index, &changed.path, function, line, cx)?;
    if line > open_line
        || line <= function.start_line
        || is_signature_type_bound(index, changed, added_index, cx)
    {
        return None;
    }
    emitted.iter().position(|seeded| {
        let carried = seeded.probe.location.line;
        carried >= function.start_line
            && carried < line
            && changed
                .added_lines
                .iter()
                .position(|other| other.new_side_line == carried)
                .is_some_and(|earlier| !is_signature_type_bound(index, changed, earlier, cx))
    })
}

/// Append one grouped signature line's text to a retained probe's before/after
/// evidence, space-separated like the original parameter list.
fn append_signature_text(slot: &mut Option<String>, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    match slot {
        Some(existing) => {
            existing.push(' ');
            existing.push_str(text);
        }
        None => *slot = Some(text.to_string()),
    }
}

/// Whether added line `added_index` touches a type bound anywhere on the line
/// (`where`, a bound predicate, `<T: Clone>`, `impl Trait`): such a line keeps
/// its own probe so a changed bound is disclosed, and a bound sharing a line
/// with parameters or the body opener is never grouped away.
fn is_signature_type_bound(
    index: &RustIndex,
    changed: &ChangedFile,
    added_index: usize,
    cx: &SignatureContext,
) -> bool {
    cx.bounds
        .get_or_init(|| added_header_bound_lines(index, changed))
        .get(added_index)
        .copied()
        .unwrap_or(true)
}

/// Whether `text` holds `fn <name>` (raw `r#` spelling included).
fn declares_fn_named(text: &str, name: &str) -> bool {
    text.match_indices("fn").any(|(start, _)| {
        let keyword_starts = start == 0
            || !text.as_bytes()[start - 1].is_ascii_alphanumeric()
                && text.as_bytes()[start - 1] != b'_';
        let rest = &text[start + 2..];
        let declared = rest.trim_start();
        let declared = declared.strip_prefix("r#").unwrap_or(declared);
        keyword_starts
            && rest.len() != declared.len()
            && declared.starts_with(name)
            && !declared[name.len()..]
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}

/// Tests are the instrument, not the surface under test: a probe on a line
/// inside a `#[test]` function (e.g. the error path of a `?` in the test body)
/// is unactionable, because the test failing *is* the discrimination (#1055).
fn changed_line_is_test_evidence(
    index: &RustIndex,
    path: &Path,
    line: usize,
    test_module_ranges: &[InlineModuleRange],
) -> bool {
    if let Some(function) = find_owner_function(index, path, line) {
        // Stimulus changes must remain visible as unknown findings (#11545).
        if function.source_role == crate::analysis::facts::FunctionSourceRole::TestInputGenerator {
            return false;
        }
        // Ownership is line-granular: a production fn and a `#[test]` fn
        // opening on one physical line both own it, and the later-listed
        // one wins `find_owner_function`. Without columns the line cannot be
        // attributed to the test, so it stays production-eligible (fail
        // closed) rather than silently dropping the production candidate.
        // Only the shared opening line is ambiguous; later lines inside the
        // nested evidence fn's body are unambiguously test evidence.
        let shares_line_with_production = line == function.start_line
            && find_file_facts(index, path).is_some_and(|facts| {
                facts.functions.iter().any(|other| {
                    other.start_line == function.start_line
                        && other.start_line <= line
                        && line <= other.end_line
                        && !other.source_role.is_evidence_role()
                })
            });
        // A helper `fn` declared inside a `#[test]` body is itself indexed as
        // a production-role function; it is still part of the test, so a
        // strictly enclosing evidence-role function makes it test evidence
        // (#9177). A same-start-line sibling is not enclosing (the strict
        // `<` keeps the #9076 shared-line rule intact).
        let nested_in_evidence_fn = !function.source_role.is_evidence_role()
            && find_file_facts(index, path).is_some_and(|facts| {
                facts.functions.iter().any(|outer| {
                    outer.source_role.is_evidence_role()
                        && outer.source_role
                            != crate::analysis::facts::FunctionSourceRole::TestInputGenerator
                        && function.start_line < outer.end_line
                        && function.end_line <= outer.end_line
                        && (outer.start_line < function.start_line
                            || (outer.start_line == function.start_line
                                && line > function.start_line))
                })
            });
        return (function.source_role.is_evidence_role() && !shares_line_with_production)
            || nested_in_evidence_fn;
    }
    // Lines outside functions but inside an inline `#[cfg(test)]` module
    // (fixture constants, raw-string data) are test evidence even when the
    // file itself is production (#3718). Unknown module structure fails
    // closed to production-eligible below.
    if line_in_module_ranges(test_module_ranges, line) {
        return true;
    }
    file_is_composed_test_evidence(index, path)
}

fn file_is_composed_test_evidence(index: &RustIndex, path: &Path) -> bool {
    let Some(facts) = find_file_facts(index, path) else {
        return false;
    };
    // Declarations outside functions consume the composer's existing evidence
    // authority (#3695), without guessing from filenames or parsing cfg again.
    // Missing or unresolved provenance cannot remove production eligibility.
    !facts.used_lexical_fallback
        && facts.role_provenance.earliest_unresolved_reason.is_none()
        && facts
            .role_provenance
            .edges
            .iter()
            .any(|edge| edge.requires_test)
}

/// Cap on the upward walk for a module item's attached attribute lines.
/// Attributes attach directly; anything further away is not this item's
/// gate, and the walk must stay bounded on pathological files.
const MAX_ATTRIBUTE_LOOKBEHIND_LINES: usize = 32;

/// One inline module scope: 1-based lines strictly inside the braces.
/// `close_line` is the closing-brace line, or [`usize::MAX`] when the
/// block never closes. The opening line is never a member (fail-closed:
/// bare syntax lines stay eligible); the closing line is (#1428).
struct InlineModuleRange {
    open_line: usize,
    close_line: usize,
    requires_test: bool,
}

/// Inline test-module scopes for one file, built once per file (the
/// per-line check is then a membership test, not a rescan).
fn test_module_ranges_for(index: &RustIndex, path: &Path) -> Vec<InlineModuleRange> {
    find_file_facts(index, path)
        .map(|facts| inline_test_module_ranges(&facts.source))
        .unwrap_or_default()
}

/// Whether `line` (1-based) sits inside a `requires_test` inline-module
/// range (#3718). The closing brace belongs to its module (#1428): it is
/// test-only text, and excluding it mints production-debt seams on added
/// test modules. The opener stays outside: it may carry the module's own
/// declaration weight.
fn line_in_module_ranges(ranges: &[InlineModuleRange], line: usize) -> bool {
    ranges
        .iter()
        .any(|range| range.requires_test && range.open_line < line && line <= range.close_line)
}

/// Whether `line` (1-based) sits inside an inline `mod` block whose own
/// attributes — or any enclosing inline `mod`'s — require a test build
/// (#3718). Unit-test entry point; production calls precompute ranges
/// once per file with [`test_module_ranges_for`].
#[cfg(test)]
fn line_in_cfg_test_module(source: &str, line: usize) -> bool {
    line_in_module_ranges(&inline_test_module_ranges(source), line)
}

/// Collect every inline module scope in `source` as line ranges.
/// Each open entry binds to its module's own opening brace: a block
/// already closed on its opening line (`mod tests {}`) contributes no
/// range, and a same-line nested opener never shifts its parent's
/// entry — only the parent scope (already on the stack) covers the
/// lines beneath.
fn inline_test_module_ranges(source: &str) -> Vec<InlineModuleRange> {
    let masked = mask_comments_and_strings(source);
    let masked_lines: Vec<&str> = masked.lines().collect();
    let original_lines: Vec<&str> = source.lines().collect();
    let mut ranges = Vec::new();
    // Open entries as (entry depth bound to the module's own brace,
    // requires_test, 1-based opening line).
    let mut stack: Vec<(usize, bool, usize)> = Vec::new();
    let mut depth = 0usize;
    for (index, masked_line) in masked_lines.iter().enumerate() {
        let line_number = index + 1;
        if let Some((requires_test, Some(brace))) =
            parse_inline_module(&original_lines, &masked_lines, index)
        {
            // Only a block continuing past this line opens a scope.
            // Out-of-line `mod name;` (no brace index) and self-closed
            // blocks contribute no scope; the composer owns cross-file
            // roles and bare syntax lines stay eligible.
            let (opens, closes) = brace_delta(masked_line.get(brace..).unwrap_or_default());
            if opens > closes {
                stack.push((depth + 1, requires_test, line_number));
            }
        }
        let (opens, closes) = brace_delta(masked_line);
        depth = depth.saturating_add(opens).saturating_sub(closes);
        let mut still_open = Vec::new();
        for (entry_depth, requires_test, open_line) in stack.drain(..) {
            if entry_depth > depth {
                ranges.push(InlineModuleRange {
                    open_line,
                    close_line: line_number,
                    requires_test,
                });
            } else {
                still_open.push((entry_depth, requires_test, open_line));
            }
        }
        stack = still_open;
    }
    for (_, requires_test, open_line) in stack {
        ranges.push(InlineModuleRange {
            open_line,
            close_line: usize::MAX,
            requires_test,
        });
    }
    ranges
}

/// Count `{` and `}` in one pass.
fn brace_delta(line: &str) -> (usize, usize) {
    line.bytes()
        .fold((0, 0), |(opens, closes), byte| match byte {
            b'{' => (opens + 1, closes),
            b'}' => (opens, closes + 1),
            _ => (opens, closes),
        })
}

/// Parse an inline or out-of-line module item starting at line `index`.
/// Structure (the `mod` keyword, name, and opening brace) is read from
/// the masked lines; attribute text is read from the original lines so
/// string-bearing predicates (`feature = "slow"`) keep their literals.
/// Returns (requires_test, byte index of the module's opening `{` in the
/// masked line) — `None` for out-of-line items and non-module lines.
fn parse_inline_module(
    original_lines: &[&str],
    masked_lines: &[&str],
    index: usize,
) -> Option<(bool, Option<usize>)> {
    let mut attributes: Vec<String> = Vec::new();
    let masked_line = masked_lines[index];
    // #14089: every step below only drops a prefix, so `masked_rest` stays a
    // suffix of `masked_line` and the brace offset can be returned relative
    // to the whole line. Trimming the end too left the offset relative to
    // the rest after attributes and indentation, and the caller sliced the
    // whole line there, inside a multibyte char on `#[cfg(test)] mod dक्x {`.
    let mut masked_rest = masked_line.trim_start();
    let mut original_rest = original_lines[index].trim();
    // Same-line attributes, in lockstep: structure from masked text, text
    // from the original. Divergence fails closed (fewer attributes).
    while let (Some((_, masked_remainder)), Some((attribute, original_remainder))) = (
        split_leading_attribute(masked_rest),
        split_leading_attribute(original_rest),
    ) {
        attributes.push(attribute.to_string());
        masked_rest = masked_remainder.trim_start();
        original_rest = original_remainder.trim();
    }
    let masked_rest = strip_visibility(masked_rest);
    let after_mod = masked_rest.strip_prefix("mod")?;
    if after_mod
        .chars()
        .next()
        .is_some_and(|next| next == '_' || unicode_ident::is_xid_continue(next))
    {
        return None;
    }
    let name_start = masked_rest.len() - after_mod.trim_start().len();
    let name = after_mod.trim_start();
    // Module name: one identifier (Unicode `XID_Continue`, #14089); anything
    // else is not an item we scope.
    let end = name
        .find(|character: char| !(character == '_' || unicode_ident::is_xid_continue(character)))
        .unwrap_or(name.len());
    if end == 0 {
        return None;
    }
    let after_name = &masked_rest[name_start + end..];
    let brace_offset = after_name.find('{')?;
    // A `;` before any `{` is an out-of-line declaration: no scope here.
    if after_name.find(';').is_some_and(|semi| semi < brace_offset) {
        return None;
    }
    // Attached attribute lines directly above: blank masked lines
    // (comments included) are skipped; text comes from the original
    // lines; anything else stops the walk.
    let mut cursor = index;
    let mut skipped = 0usize;
    while cursor > 0 && skipped < MAX_ATTRIBUTE_LOOKBEHIND_LINES {
        cursor -= 1;
        skipped += 1;
        if !masked_lines[cursor].trim().is_empty() {
            let mut pending = original_lines[cursor].trim();
            let mut found = false;
            while let Some((attribute, remainder)) = split_leading_attribute(pending) {
                attributes.push(attribute.to_string());
                pending = remainder.trim();
                found = true;
            }
            if !(found && pending.is_empty()) {
                break;
            }
        }
    }
    let rest_start = masked_line.len() - masked_rest.len();
    Some((
        attributes_require_test(&attributes),
        Some(rest_start + name_start + end + brace_offset),
    ))
}

/// Strip a leading `pub`, `pub(...)`, or `pub(crate)` visibility qualifier
/// (whitespace between `pub` and the qualifier is legal Rust).
/// Text without a qualifier passes through unchanged; unrecognized shapes
/// fall through so the module parse fails closed below.
pub(super) fn strip_visibility(text: &str) -> &str {
    let Some(after_pub) = text.strip_prefix("pub") else {
        return text;
    };
    // `pub` followed by an identifier character is another token
    // (`publish`); there is no visibility qualifier here.
    if after_pub
        .chars()
        .next()
        .is_some_and(|next| next == '_' || unicode_ident::is_xid_continue(next))
    {
        return text;
    }
    let after_pub = after_pub.trim_start();
    match after_pub.strip_prefix('(') {
        Some(rest) => match rest.find(')') {
            Some(close) => rest[close + 1..].trim_start(),
            None => text,
        },
        None => after_pub,
    }
}

struct ProbeBuildContext<'a> {
    root: &'a Path,
    changed: &'a ChangedFile,
    index: &'a RustIndex,
    changed_nodes: &'a [SyntaxNodeFact],
    added_run_starts: &'a std::collections::BTreeMap<usize, usize>,
    entirely_removed_function_old_lines: &'a BTreeSet<usize>,
}

/// Old-side line numbers that belonged to a function whose whole span the diff
/// removed. A removed-only probe on such a line must not borrow a neighbour
/// through the projected new-side coordinate (#9168).
fn entirely_removed_function_old_lines(
    root: &Path,
    registrations: &[crate::config::TestHarnessRegistration],
    old_source: Option<&str>,
    changed: &ChangedFile,
) -> BTreeSet<usize> {
    let mut ownerless = BTreeSet::new();
    let Some(source) = old_source else {
        return ownerless;
    };
    if changed.removed_lines.is_empty() {
        return ownerless;
    }
    let removed_old_lines: BTreeSet<usize> =
        changed.removed_lines.iter().map(|line| line.line).collect();
    let Ok(facts) = RaRustSyntaxAdapter.summarize_file(&changed.path, source) else {
        return ownerless;
    };
    let mut old_index = RustIndex::default();
    old_index.insert_file(changed.path.clone(), facts, true);
    if crate::analysis::facts::normalize_reconstructed_source_roles(
        &mut old_index,
        root,
        registrations,
    )
    .is_err()
    {
        return ownerless;
    }
    let Some(file_facts) = find_file_facts(&old_index, &changed.path) else {
        return ownerless;
    };
    for function in &file_facts.functions {
        let span = function.start_line..=function.end_line;
        if span.clone().all(|line| removed_old_lines.contains(&line)) {
            ownerless.extend(span);
        }
    }
    ownerless
}

fn build_probe(
    context: &ProbeBuildContext<'_>,
    changed_line: &ChangedLine,
    family: ProbeFamily,
    before: Option<String>,
    after: Option<String>,
) -> Probe {
    let text = changed_line.text.trim();
    // Only candidate-side generator subjects have established role identity.
    // A deleted production body must not borrow its replacement's role.
    let family = if after.is_some()
        && crate::analysis::facts::is_generator_subject(
            context.index,
            &context.changed.path,
            changed_line.new_side_line,
        ) {
        ProbeFamily::StaticUnknown
    } else {
        family
    };
    // #9080: no value or effect assertion observes a memory-ordering swap, so
    // a call whose only edit is an atomic `Ordering` variant has no honest
    // value/effect family; it stays an explicit unknown.
    let family = if matches!(family, ProbeFamily::CallDeletion | ProbeFamily::SideEffect)
        && before
            .as_deref()
            .zip(after.as_deref())
            .is_some_and(|(before, after)| {
                super::path_only_argument::only_atomic_ordering_differs(before, after)
            }) {
        ProbeFamily::StaticUnknown
    } else {
        family
    };
    let delta = delta_for_family(&family);
    // Use `new_side_line` for all index lookups and the SourceLocation: for
    // added lines this equals `line`; for removed lines it is the new-file
    // coordinate, which is what the RustIndex (built from the new file),
    // the flow/value classifiers, and any IDE navigation into the new file
    // require (RANK-1 fix, #1222). #3280 keeps this coordinate in the
    // producer slice — a removed-only probe's revision semantics are stated
    // by its `source_currentness` disposition, and re-coordinating
    // deleted-side evidence is the #3212 projection slice's consumer work.
    let new_line = changed_line.new_side_line;
    let owner = if before.is_some()
        && after.is_none()
        && context
            .entirely_removed_function_old_lines
            .contains(&changed_line.line)
    {
        None
    } else {
        context
            .changed_nodes
            .iter()
            .find(|node| node.start_line <= new_line && new_line <= node.end_line)
            .and_then(|node| node.owner.clone())
            .or_else(|| {
                find_owner_function(context.index, &context.changed.path, new_line)
                    .map(|function| function.id.clone())
            })
    };
    // Ordinal 1 here; post-hoc dedup in probes_for_file handles collisions.
    let id = diff_probe_id(&context.changed.path, &family, owner.as_ref(), text, 1);
    let expected_sinks = expected_sinks(text, &family);
    let required_oracles = required_oracles(text, &family);

    Probe {
        id,
        location: SourceLocation::new(context.root.join(&context.changed.path), new_line, 1),
        owner,
        family,
        delta,
        before,
        after,
        before_condition: None,
        expression: text.to_string(),
        expected_sinks,
        required_oracles,
    }
}

/// Producer-owned source-currentness resolution for one diff probe
/// (#3212 / #3280).
///
/// `after`-carrying probes are candidate-side by construction: the probe's
/// expression is head-side code. Removed-only probes (`before` set, `after`
/// absent) are base-side evidence: when the same trimmed expression
/// re-appears among the file's added lines, movement evidence exists but the
/// exact candidate identity of the source cannot be established, so the probe is
/// `MovedOrRenamed`; otherwise the source was deleted from the candidate and
/// the probe is `BaseDeleted`. The defensive no-evidence shape stays the
/// explicit unknown rather than guessing.
pub(crate) fn resolve_probe_source_currentness(
    changed: &ChangedFile,
    probe: &Probe,
) -> crate::domain::SourceCurrentness {
    use crate::domain::SourceCurrentness;
    match (&probe.after, &probe.before) {
        (Some(_), _) => SourceCurrentness::CandidateCurrent,
        (None, Some(before)) => {
            let expression_moved = changed
                .added_lines
                .iter()
                .any(|added| added.text.trim() == before.trim());
            if expression_moved {
                SourceCurrentness::MovedOrRenamed
            } else {
                SourceCurrentness::BaseDeleted
            }
        }
        (None, None) => SourceCurrentness::UnresolvedSubject,
    }
}

/// The old-file line of a removed-only probe's source (#15335).
///
/// A removed-only probe keeps the projected current-file coordinate in its
/// location, and every line of one removed run shares that coordinate. The
/// old line is read back from the diff: the removed line at the probe's
/// coordinate whose trimmed text is the probe's `before`. Two removed lines
/// with the same text in one run cannot be told apart from the probe, so
/// that case, a candidate-side probe and a probe with no match all return
/// `None` instead of guessing.
pub(crate) fn resolve_probe_base_line(changed: &ChangedFile, probe: &Probe) -> Option<usize> {
    if probe.after.is_some() {
        return None;
    }
    let before = probe.before.as_deref()?.trim();
    let mut matches = changed.removed_lines.iter().filter(|removed| {
        removed.new_side_line == probe.location.line && removed.text.trim() == before
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first.line)
}

// A removed line and an added line are considered a plausible pairing only
// when their new-file coordinates are adjacent. Compare `new_side_line` (not
// `line`, the old-side coordinate) on both sides: `new_side_line` is the
// coordinate that stays consistent for removed and added lines alike even
// when an earlier hunk in the same file shifted the old/new line counters
// apart from each other.
//
// A single `abs_diff <= 1` check is not enough for a multi-line replacement
// block (`-a\n-b\n-c\n+x\n+y\n+z`): the diff parser assigns every removed
// line in a contiguous run the SAME `new_side_line` (it only advances on `+`
// or context lines), while the added lines in the paired run advance one per
// line. So `z` (the third added line) sits 2 away from the shared removed
// coordinate even though it belongs to the same replacement. Widen the
// window to the start of the added line's contiguous run so every removed
// line in a same-shaped run is still considered adjacent to every added line
// in the paired run.
fn lines_are_adjacent(removed_new_side_line: usize, added_new_side_line: usize) -> bool {
    removed_new_side_line.abs_diff(added_new_side_line) <= 1
}

fn added_run_start(
    added_new_side_line: usize,
    starts: &std::collections::BTreeMap<usize, usize>,
) -> usize {
    ChangedFile::added_run_start_from(starts, added_new_side_line)
}

/// Whether two bindings are named in the same `&&`/`||` term of a predicate
/// line, so they are operands of one comparison (#14132).
fn bindings_share_a_comparison(predicate_line: &str, first: &str, second: &str) -> bool {
    let names = |term: &str, name: &str| {
        term.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| word == name)
    };
    // Comment and string text is not an operand: `a < lo && c < hi { // a`.
    mask_comments_and_strings(predicate_line)
        .split("&&")
        .flat_map(|term| term.split("||"))
        .any(|term| names(term, first) && names(term, second))
}

fn has_matching_added_line(
    removed_line: &ChangedLine,
    removed_family: &ProbeFamily,
    changed: &ChangedFile,
    added_static_only: &[bool],
    added_run_starts: &std::collections::BTreeMap<usize, usize>,
) -> bool {
    let removed_tokens = extract_identifier_tokens(&removed_line.text);
    !removed_tokens.is_empty()
        && changed.added_lines.iter().enumerate().any(|(index, line)| {
            let run_start = added_run_start(line.new_side_line, added_run_starts);
            if !lines_are_adjacent(removed_line.new_side_line, line.new_side_line)
                && !lines_are_adjacent(removed_line.new_side_line, run_start)
            {
                return false;
            }
            let added_families = if added_static_only[index] {
                vec![ProbeFamily::StaticUnknown]
            } else {
                classify_changed_line(line.text.trim())
            };
            // `total = compute(x);` rewritten as `total += compute(x);`: the
            // added line consumes the same call into an accumulator, which
            // reads `static_unknown` rather than `call_deletion` (#8027).
            // A different callee is a real deletion and does not pair.
            let accumulator_rewrite = *removed_family == ProbeFamily::CallDeletion
                && !added_static_only[index]
                && is_accumulator_rewrite_of(&removed_line.text, &line.text);
            if !accumulator_rewrite && !added_families.iter().any(|family| family == removed_family)
            {
                return false;
            }
            let added_tokens = extract_identifier_tokens(&line.text);
            added_tokens
                .iter()
                .any(|token| removed_tokens.iter().any(|other| other == token))
        })
}

/// #7807: absence of long identifier tokens is not absence of a replacement.
/// The same proof also prevents a canonical parsed field edit from emitting
/// a second historical whole-line field when lexical classification changes.
/// Admit an exact old line/family only when an emitted probe at its positional
/// counterpart faithfully carries the edit. A whole old `before` beside a
/// smaller `after` is insufficient: one selected constructor may not own all
/// edits on that line. Uneven blocks and unrepresented families stay historical.
fn represented_replacements(
    changed: &ChangedFile,
    probes: &[SeededProbe],
) -> std::collections::BTreeSet<(usize, &'static str)> {
    let counterparts = changed.replacement_counterparts();
    let added_at = changed
        .added_lines
        .iter()
        .map(|line| (line.new_side_line, line))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut represented = std::collections::BTreeSet::new();
    for seeded in probes {
        let probe = &seeded.probe;
        let Some(removed) = counterparts.get(&probe.location.line) else {
            continue;
        };
        if !(extract_identifier_tokens(&removed.text).is_empty()
            || probe.family == ProbeFamily::FieldConstruction && seeded.parser_span.is_some())
        {
            continue;
        }
        let Some(added) = added_at.get(&probe.location.line) else {
            continue;
        };
        let (Some(before), Some(after)) = (&probe.before, &probe.after) else {
            continue;
        };
        let old_span = if after == added.text.trim() {
            Some(removed.text.trim().to_string())
        } else {
            removed_span_of_shape(added.text.trim(), after, removed.text.trim())
        };
        if old_span.as_deref() == Some(before.as_str()) {
            represented.insert((removed.line, probe.family.as_str()));
        }
    }
    represented
}

/// #6675: a removed line whose adjacent added replacement holds exactly the
/// same non-whitespace characters only reorders them (an operand swap such
/// as `(hi << 8) | lo` -> `lo | (hi << 8)`). The added line's own probe
/// already carries the change, with this removed text as its `before`, so
/// the removed side's catch-all `static_unknown` adds nothing. The caller
/// suppresses it only when an added-side probe really carries this removed
/// text as its `before`. Only the static-unknown catch-all is suppressed
/// this way; a removed line with a concrete family keeps the existing
/// family-and-token pairing.
///
/// The character comparison reads only plain `".."` strings: a line with a
/// raw string (`r#"a" b"#`) or a `'"'` char literal is never read as a
/// reorder (fail closed: the removed probe stays).
fn has_adjacent_reordered_added_line(
    removed_line: &ChangedLine,
    changed: &ChangedFile,
    added_run_starts: &std::collections::BTreeMap<usize, usize>,
) -> bool {
    if has_unpaired_quote_literal(&removed_line.text) {
        return false;
    }
    let removed = sorted_code_characters(&removed_line.text);
    !removed.is_empty()
        && changed.added_lines.iter().any(|line| {
            let run_start = added_run_start(line.new_side_line, added_run_starts);
            (lines_are_adjacent(removed_line.new_side_line, line.new_side_line)
                || lines_are_adjacent(removed_line.new_side_line, run_start))
                && !has_unpaired_quote_literal(&line.text)
                && sorted_code_characters(&line.text) == removed
        })
}

/// Whether a line holds a literal whose `"` the plain string scan of
/// [`sorted_code_characters`] would misread: a raw string (`r".."`,
/// `r#".."#`, `br".."`, `cr".."`) or a char literal `'"'`.
fn has_unpaired_quote_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.contains("'\"'")
        || bytes.iter().enumerate().any(|(offset, byte)| {
            *byte == b'r'
                && matches!(bytes.get(offset + 1), Some(b'"' | b'#'))
                && (offset == 0
                    || !(bytes[offset - 1].is_ascii_alphanumeric() || bytes[offset - 1] == b'_')
                    || (matches!(bytes[offset - 1], b'b' | b'c')
                        && (offset == 1
                            || !(bytes[offset - 2].is_ascii_alphanumeric()
                                || bytes[offset - 2] == b'_'))))
        })
}

/// The characters of a line in sorted order, without whitespace outside
/// string literals: `"a b"` and `"ab"` differ, so changing a literal's
/// spacing is never read as a reorder.
fn sorted_code_characters(text: &str) -> Vec<char> {
    let mut characters = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for character in text.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
        } else if character == '"' {
            in_string = true;
        }
        if in_string || character == '"' || !character.is_whitespace() {
            characters.push(character);
        }
    }
    characters.sort_unstable();
    characters
}

/// The removed line this added line replaced, paired by position inside one
/// replacement block. The diff parser gives every removed line of a block
/// the new-side coordinate where the block's added run starts, so the k-th
/// added line pairs with the k-th removed line when both runs have the same
/// length. Unequal runs pair nothing: shape selection treats a removed line
/// as proof that a field was left unchanged, and a guessed pairing (such as
/// the first removed line sharing a type name with every added line) would
/// turn that proof against the edited field.
fn replaced_line_counterpart(added_new_side_line: usize, changed: &ChangedFile) -> Option<String> {
    changed
        .replaced_line_counterpart(added_new_side_line)
        .map(|line| line.text.trim().to_string())
}

/// The two predicate texts join their operands with the same sequence of
/// `&&` and `||`, so an edit between them stays inside one operand.
pub(crate) fn same_connectives(after: &str, before: &str) -> bool {
    // Masked, so `&&` or `||` inside a string or comment is not a connective.
    // A `||` that opens an argument or a value (`unwrap_or_else(|| x)`,
    // `= || x`) is an empty closure, not an operator.
    // Masking blanks a literal too, so `s == "a" || x` would end in `=` and
    // pass for `= || x`. The context text therefore keeps a quote where each
    // live literal opens: a literal before `||` reads as an operand, while
    // comments stay blank and cannot pose as an opener or an operand (#7943
    // review). Masking keeps byte offsets, so `at` lines up with the source.
    let connectives = |source: &str| {
        let (mut text, char_literals) = crate::analysis::extract::mask_with_char_literals(source);
        let opens = crate::analysis::extract::string_literal_spans(source)
            .into_iter()
            .map(|(open, _, _)| open)
            .chain(char_literals.into_iter().map(|(start, _)| start))
            .collect::<Vec<_>>();
        for open in opens {
            if text.get(open..=open) == Some(" ") {
                text.replace_range(open..=open, "\"");
            }
        }
        let opens_closure = |at: usize| {
            let before = text[..at].trim_end();
            // `move` and `return` count only as whole keywords: `should_remove
            // || x` and the raw identifier `r#move || x` are operators
            // (#7943 review).
            let ends_with_word = |word: &str| {
                before.strip_suffix(word).is_some_and(|head| {
                    !head
                        .chars()
                        .next_back()
                        .is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '#')
                })
            };
            before.is_empty()
                || before.ends_with(['(', ',', '=', '{', ';', '[', ':'])
                || before.ends_with("=>")
                || ends_with_word("move")
                || ends_with_word("return")
        };
        text.match_indices("&&")
            .chain(
                text.match_indices("||")
                    .filter(|&(at, _)| !opens_closure(at)),
            )
            .map(|(at, connective)| (at, connective.to_string()))
            .collect::<std::collections::BTreeMap<_, _>>()
            .into_values()
            .collect::<Vec<_>>()
    };
    connectives(after) == connectives(before)
}

/// The span of `removed_line` that corresponds to `shape_text` within
/// `added_line`, when the edit between the two lines falls inside the shape.
/// Outside that case (the edit touches text around the shape, or the shape
/// is not on this line) there is no faithful cut, so the caller keeps the
/// whole old line. The shape text must occur once on the line: a repeat
/// (`"a >= b"` in a literal before `if a >= b`) could align the cut with
/// the wrong occurrence.
fn removed_span_of_shape(added_line: &str, shape_text: &str, removed_line: &str) -> Option<String> {
    if shape_text.is_empty() || added_line.matches(shape_text).count() != 1 {
        return None;
    }
    let start = added_line.find(shape_text)?;
    let end = start + shape_text.len();
    let (prefix, suffix) = common_prefix_suffix(added_line, removed_line);
    // Unchanged text must anchor both ends of the shape: when the shape ends
    // the line and no common suffix reaches into it (`if a != b` from
    // `if a == b {`), the old line's tail cannot be split from the shape.
    let tail = added_line.len() - end;
    if prefix < start || suffix < tail || (start == 0 && prefix == 0) || (tail == 0 && suffix == 0)
    {
        return None;
    }
    let removed_end = removed_line.len().checked_sub(added_line.len() - end)?;
    let span = removed_line.get(start..removed_end)?.trim();
    (!span.is_empty()).then(|| span.to_string())
}

/// Byte lengths of the text the two lines share at the start and at the
/// end. The suffix never reaches back into the prefix.
fn common_prefix_suffix(added_line: &str, removed_line: &str) -> (usize, usize) {
    let mut prefix = 0;
    for (added, removed) in added_line.chars().zip(removed_line.chars()) {
        if added != removed {
            break;
        }
        prefix += added.len_utf8();
    }
    let room = added_line.len().min(removed_line.len()) - prefix;
    let mut suffix = 0;
    for (added, removed) in added_line.chars().rev().zip(removed_line.chars().rev()) {
        if added != removed || suffix + added.len_utf8() > room {
            break;
        }
        suffix += added.len_utf8();
    }
    (prefix, suffix)
}

/// Whether `shape_text` lies wholly in text the old and new lines share, so
/// the edit between them never touches it. The shape must occur once on the
/// added line and the lines must differ.
fn shape_outside_edit(added_line: &str, shape_text: &str, removed_line: &str) -> bool {
    if shape_text.is_empty()
        || added_line == removed_line
        || added_line.matches(shape_text).count() != 1
    {
        return false;
    }
    let Some(start) = added_line.find(shape_text) else {
        return false;
    };
    let end = start + shape_text.len();
    let (prefix, suffix) = common_prefix_suffix(added_line, removed_line);
    end <= prefix || start >= added_line.len() - suffix
}

/// A probe's `before` text: the positional counterpart when the replacement
/// block pairs one, so it names the same old line that shape selection
/// compared against, else the nearest token-sharing removed line.
fn removed_before(
    added_new_side_line: usize,
    added: &str,
    changed: &ChangedFile,
    added_run_starts: &std::collections::BTreeMap<usize, usize>,
) -> Option<String> {
    replaced_line_counterpart(added_new_side_line, changed)
        .or_else(|| nearby_removed_line(added_new_side_line, added, changed, added_run_starts))
}

/// A probe's `before` text for its family. A predicate whose old side
/// continues one `&&`/`||` chain across removed lines reads that whole
/// chain (`removed_connective_block`); everything else reads
/// `removed_before`.
///
/// The chain's old lines go to `represented`: the predicate now holds them
/// as its old side, so probing each again as deleted behavior would read one
/// operand of the chain (`if other > 0`) as a predicate of its own and
/// credit an input at that operand's boundary (#7945).
fn family_before(
    family: &ProbeFamily,
    added_new_side_line: usize,
    added: &str,
    changed: &ChangedFile,
    added_run_starts: &std::collections::BTreeMap<usize, usize>,
    represented: &mut Vec<usize>,
) -> Option<String> {
    if *family == ProbeFamily::Predicate
        && let Some((block, chain_lines)) =
            removed_connective_block(added_new_side_line, changed, added_run_starts)
    {
        represented.extend(chain_lines);
        return Some(block);
    }
    removed_before(added_new_side_line, added, changed, added_run_starts)
}

/// The whole old side of a replacement block whose removed lines continue
/// one `&&`/`||` chain across lines (rustfmt's `if a` / `&& b` / `{`), with
/// the old-side numbers of the chain's lines: each line that starts or ends
/// with a connective and the neighbour it continues. `None` unless the block
/// removes at least two consecutive old lines, one of them starts or ends
/// with a connective, and the block is one statement head: outside strings
/// and comments it holds no `;`, no `}` and at most one `{`.
///
/// #7945: pairing names one removed line as a predicate's `before`, which
/// hides an operand on another line from `same_connectives`, so a dropped
/// conjunct kept the surviving comparison's boundary credit. The lines are
/// joined into the chain's one-line spelling so the shape cut and the
/// connective comparison read it as they read a one-line edit. A block
/// holding a comment keeps its line breaks instead, so a `//` comment cannot
/// swallow the lines after it; such a block is never cut and is compared
/// whole.
///
/// A block holding more than one statement head (`if a &&` / `b { return
/// 1; }` / `if points < 100 {`) is not read whole: its connectives belong to
/// several predicates, and one predicate's old `&&` could stand in for an
/// operand another predicate gained. Such a block keeps the single-line
/// pairing of `removed_before`, and its lines keep their own probes.
fn removed_connective_block(
    added_new_side_line: usize,
    changed: &ChangedFile,
    added_run_starts: &std::collections::BTreeMap<usize, usize>,
) -> Option<(String, Vec<usize>)> {
    let run_start = added_run_start(added_new_side_line, added_run_starts);
    let block = changed
        .removed_lines
        .iter()
        .filter(|line| line.new_side_line == run_start)
        .collect::<Vec<_>>();
    if block.len() < 2
        || block
            .windows(2)
            .any(|pair| pair[1].line != pair[0].line + 1)
    {
        return None;
    }
    let source = block
        .iter()
        .map(|line| line.text.trim())
        .collect::<Vec<_>>()
        .join("\n");
    // Masked, so a connective inside a string or comment is not one. Masking
    // keeps byte offsets and line breaks.
    let masked = crate::analysis::extract::mask_comments_and_strings(&source);
    if masked.contains([';', '}']) || masked.matches('{').count() > 1 {
        return None;
    }
    let masked = masked.lines().map(str::trim).collect::<Vec<_>>();
    let leads = |line: &str| line.starts_with("&&") || line.starts_with("||");
    let trails = |line: &str| line.ends_with("&&") || line.ends_with("||");
    let mut chain_lines = Vec::new();
    for (at, removed) in block.iter().enumerate() {
        let line = masked.get(at).copied().unwrap_or_default();
        let next = masked.get(at + 1).copied().unwrap_or_default();
        let previous = at
            .checked_sub(1)
            .and_then(|previous| masked.get(previous).copied())
            .unwrap_or_default();
        if leads(line) || trails(line) || leads(next) || trails(previous) {
            chain_lines.push(removed.line);
        }
    }
    if chain_lines.is_empty() {
        return None;
    }
    // Raw text, so a `//` inside a string keeps the line breaks too: that
    // only forgoes the cut.
    let commented = source.contains("//") || source.contains("/*");
    let block = if commented {
        source
    } else {
        source.replace('\n', " ")
    };
    Some((block, chain_lines))
}

/// A match-arm probe's whole old line, with an uncut arm head joined to
/// its body (`with_old_arm_body`); any other family's line as it was.
fn arm_before(
    family: &ProbeFamily,
    line: String,
    changed: &ChangedFile,
    old_source: Option<&str>,
) -> String {
    if *family == ProbeFamily::MatchArm {
        with_old_arm_body(&line, changed, old_source)
    } else {
        line
    }
}

/// Whether a changed arm pattern keeps its whole old line instead of a
/// head cut. Arm selection reads a head cut as this arm with only its
/// pattern changed and the rest of the current `match` as the original
/// one; when the diff also changes another arm line of the owner, that
/// reading may be false, so the cut is not made (#5992 review). A guarded
/// arm is never judged by arm selection and keeps its cut.
fn keeps_whole_old_arm(
    line: &str,
    after: &str,
    new_line: usize,
    changed: &ChangedFile,
    index: &RustIndex,
) -> bool {
    let guarded = |text: &str| {
        text.split("=>")
            .next()
            .is_some_and(|head| head.split_whitespace().any(|word| word == "if"))
    };
    !guarded(line) && !guarded(after) && another_arm_changed(new_line, changed, index)
}

/// Whether the diff adds, or removes, more than one arm line (a line with
/// `=>`) inside the function that owns `new_line`.
fn another_arm_changed(new_line: usize, changed: &ChangedFile, index: &RustIndex) -> bool {
    let Some(owner) = find_owner_function(index, &changed.path, new_line) else {
        return false;
    };
    let arm_lines = |lines: &[ChangedLine]| {
        lines
            .iter()
            .filter(|line| {
                (owner.start_line..=owner.end_line).contains(&line.new_side_line)
                    && line.text.contains("=>")
            })
            .count()
    };
    arm_lines(&changed.added_lines) > 1 || arm_lines(&changed.removed_lines) > 1
}

/// A whole old arm head that ends at `=>` (`0 =>`), joined with the line
/// that follows it in the old file, removed or kept: the arm's old body.
/// Arm selection trusts an old text ending at `=>` as a head cut anchored
/// on this line's unchanged body (#5992), so an uncut head must not reach
/// it bare. Any other old line comes back as it was.
fn with_old_arm_body(line: &str, changed: &ChangedFile, old_source: Option<&str>) -> String {
    if !line.trim_end().ends_with("=>") {
        return line.to_string();
    }
    old_arm_with_body(line.trim(), line, changed, old_source)
}

/// Whether the old line holds nothing after the head `cut` but an optional
/// comment, so its body sits on the next old line.
fn head_ends_line(cut: &str, line: &str) -> bool {
    if !cut.ends_with("=>") {
        return false;
    }
    let Some(start) = line.find(cut) else {
        return false;
    };
    let rest = line[start + cut.len()..].trim();
    rest.is_empty() || rest.starts_with("//") || rest.starts_with("/*")
}

/// The old arm `head`, read from the removed `line`, joined with the old
/// body on the next old line, or marked unread when that body is unknown.
fn old_arm_with_body(
    head: &str,
    line: &str,
    changed: &ChangedFile,
    old_source: Option<&str>,
) -> String {
    let heads = changed
        .removed_lines
        .iter()
        .filter(|removed| removed.text.trim() == line.trim())
        .map(|removed| removed.line)
        .collect::<Vec<_>>();
    // The paired line's identity is not carried here, so heads with this
    // text elsewhere in the file must all share one old body; otherwise
    // the body may be another arm's, and the head stays unread.
    let body = old_source.and_then(|old| {
        let bodies = heads
            .iter()
            .map(|head| {
                // `line` is 1-based, so the next old line sits at index `line`.
                old.lines()
                    .nth(*head)
                    .map(str::trim)
                    .filter(|body| !body.is_empty())
            })
            .collect::<Option<std::collections::BTreeSet<_>>>()?;
        match bodies.into_iter().collect::<Vec<_>>().as_slice() {
            [body] => Some(body.to_string()),
            _ => None,
        }
    });
    match body {
        Some(body) => format!("{head} {body}"),
        // Without the old file the head stays unread as an arm: an old text
        // with a trailing marker never passes for a head cut.
        None => format!("{head} /* old body unread */"),
    }
}

fn nearby_removed_line(
    added_new_side_line: usize,
    added: &str,
    changed: &ChangedFile,
    added_run_starts: &std::collections::BTreeMap<usize, usize>,
) -> Option<String> {
    let added_tokens = extract_identifier_tokens(added);
    // Only consider removed lines adjacent to this added line, or to the
    // start of the added line's contiguous run (see `added_run_start`) so a
    // multi-line replacement block still pairs its later added lines with
    // the removed lines it replaced. Falling back to *any* removed line in
    // the file (regardless of hunk or position) previously produced a
    // `before` value taken from an unrelated hunk whenever no removed line
    // shared a token with the added line.
    let run_start = added_run_start(added_new_side_line, added_run_starts);
    let nearby = changed
        .removed_lines
        .iter()
        .filter(|line| {
            lines_are_adjacent(line.new_side_line, added_new_side_line)
                || lines_are_adjacent(line.new_side_line, run_start)
        })
        .collect::<Vec<_>>();
    // A match arm whose pattern stands unchanged on a removed line is that
    // arm's original: a qualified enum name is shared by every arm of a
    // multi-line hunk, so the token rule alone pairs later arms with the
    // first removed arm.
    let arm_pattern = |text: &str| {
        text.split_once("=>")
            .map(|(pattern, _)| pattern.split_whitespace().collect::<Vec<_>>().join(" "))
    };
    let same_arm = arm_pattern(added).and_then(|pattern| {
        nearby
            .iter()
            .find(|line| arm_pattern(&line.text).as_ref() == Some(&pattern))
    });
    same_arm
        .or_else(|| {
            nearby.iter().find(|line| {
                let removed_tokens = extract_identifier_tokens(&line.text);
                !added_tokens.is_empty()
                    && added_tokens
                        .iter()
                        .any(|token| removed_tokens.iter().any(|other| other == token))
            })
        })
        .or_else(|| nearby.first())
        .map(|line| line.text.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::super::super::diff::ChangedLine;
    use super::super::super::rust_index::{
        FileFacts, FunctionFact, ProbeShapeFact, ProbeShapeKind, RustIndex,
    };
    use super::*;
    use crate::analysis::facts::{
        FunctionSourceRole, SourceRoleProvenance, SourceRoleProvenanceEdge,
        SourceRoleProvenanceEdgeKind,
    };
    use crate::domain::SymbolId;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    #[test]
    fn removed_entire_function_body_does_not_borrow_neighbour_owner() -> Result<(), String> {
        let candidate = "pub struct Wrapper(pub u32);\n\npub trait Ext: Sized {\n    fn take(self, limit: u64) -> u64 {\n        limit + 1\n    }\n}\n";
        let diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,14 +1,7 @@\n pub struct Wrapper(pub u32);\n \n pub trait Ext: Sized {\n     fn take(self, limit: u64) -> u64 {\n         limit + 1\n     }\n-\n-    fn compat(self) -> Wrapper\n-    where\n-        Self: Into<u32>,\n-    {\n-        Wrapper::new(self)\n-    }\n }\n";
        let path = PathBuf::from("src/lib.rs");
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(path.clone(), candidate.to_string()),
        );
        let changed = crate::analysis::diff::parse_unified_diff(diff)
            .into_iter()
            .next()
            .ok_or_else(|| "diff fixture yields no changed file".to_string())?;
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let body = probes
            .iter()
            .find(|probe| probe.before.as_deref() == Some("Wrapper::new(self)"))
            .ok_or_else(|| format!("expected deleted compat body probe: {probes:?}"))?;
        assert_eq!(
            body.owner, None,
            "deleted compat body must not borrow take as owner: {body:?}"
        );
        Ok(())
    }

    #[test]
    fn probes_for_file_uses_syntax_shape_owner_and_removed_context() {
        let path = PathBuf::from("src/lib.rs");
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "if amount >= threshold {".to_string(),
            }],
            removed_lines: vec![ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "if amount > threshold {".to_string(),
            }],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    functions: vec![FunctionFact {
                        id: SymbolId("pricing::discounted_total".to_string()),
                        name: "discounted_total".to_string(),
                        file: path.clone(),
                        start_line: 1,
                        end_line: 5,
                        body: "fn discounted_total() { if amount >= threshold {} }".into(),
                        calls: crate::analysis::facts::SharedFactSlice::empty(),
                        returns: vec![],
                        literals: crate::analysis::facts::SharedFactSlice::empty(),
                        source_role: FunctionSourceRole::Production,
                        attrs: crate::analysis::facts::SharedFactSlice::empty(),
                        impl_attrs: Vec::new(),
                        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                        item: Default::default(),
                        impl_context: Default::default(),
                    }],
                    probe_shapes: vec![ProbeShapeFact {
                        start_line: 3,
                        end_line: 3,
                        start_byte: 20,
                        end_byte: 44,
                        kind: ProbeShapeKind::Predicate,
                        text: "if amount >= threshold {".into(),
                        value_consumed: false,
                        source_lines: None,
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);

        assert_eq!(probes.len(), 1);
        let probe = &probes[0];
        assert_eq!(probe.id.0, "probe:src_lib.rs:predicate:b6638ef3");
        assert_eq!(probe.family, ProbeFamily::Predicate);
        assert_eq!(
            probe.owner,
            Some(SymbolId("pricing::discounted_total".to_string()))
        );
        assert_eq!(probe.before, Some("if amount > threshold {".to_string()));
        assert_eq!(probe.after, Some("if amount >= threshold {".to_string()));
        assert!(
            probe
                .expected_sinks
                .iter()
                .any(|sink| sink == "branch result")
        );
    }

    #[test]
    fn block_comment_prose_seeds_no_probe_but_the_same_text_as_code_does() {
        // dogfood (regex `e358341`): `For example:` inside a block doc comment
        // was read as a `name: value` field construction.
        let path = PathBuf::from("src/lib.rs");
        let probes_for = |source: &str| {
            let changed = ChangedFile {
                path: path.clone(),
                added_lines: vec![ChangedLine {
                    line: 2,
                    new_side_line: 2,
                    text: "limit: threshold,".to_string(),
                }],
                removed_lines: vec![],
            };
            let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                files: BTreeMap::from([(
                    path.clone(),
                    FileFacts {
                        path: path.clone(),
                        source: source.into(),
                        ..FileFacts::default()
                    },
                )]),
                ..Default::default()
            });
            probes_for_file(Path::new("workspace"), &changed, &index)
        };
        let as_code = probes_for("let c = Config {\n limit: threshold,\n};\n");
        assert!(
            !as_code.is_empty(),
            "control: the same text outside a comment must still seed a probe"
        );
        let in_comment = probes_for("/*\n limit: threshold,\n*/\n");
        assert!(in_comment.is_empty(), "{in_comment:?}");
    }

    #[test]
    fn multiline_string_literal_continuation_lines_seed_one_probe_on_the_opening_line() {
        // #9174: string literal text is data, not behavior.
        let source = "pub fn value() -> u32 { 1 }\npub const TEMPLATE: &str = \"\\\npub mod generated {\n    pub use crate::value;\n}\n\";\n";
        let probes = block_probes(
            source,
            &[
                (2, "pub const TEMPLATE: &str = \"\\"),
                (3, "pub mod generated {"),
                (4, "    pub use crate::value;"),
                (5, "}"),
                (6, "\";"),
            ],
            &[],
        );
        assert_eq!(probes.len(), 1, "{probes:?}");
        assert_eq!(probes[0].location.line, 2);
    }

    #[test]
    fn code_after_a_multiline_string_closing_quote_on_the_same_line_still_seeds_a_probe() {
        let source = "let s = \"a\nb\"; let live = 1;\n";
        let probes = block_probes(source, &[(3, "b\"; let live = 1;")], &[]);
        assert_eq!(probes.len(), 1, "{probes:?}");
        assert_eq!(probes[0].location.line, 3);
    }

    #[test]
    fn multi_line_attribute_entries_seed_no_probe_but_the_same_text_as_code_does() {
        // #10089, dogfood (serde `56c29b3`): a renamed lint inside a
        // multi-line `#![allow(..)]` is attribute text, not behavior.
        let path = PathBuf::from("src/lib.rs");
        let probes_for = |source: &str| {
            // The changed line is wherever the entry sits in this source.
            let at = source
                .lines()
                .position(|line| line.trim() == "limit: threshold,")
                .map_or(0, |index| index + 1);
            assert!(at > 0, "premise: the source holds the entry: {source}");
            let changed = ChangedFile {
                path: path.clone(),
                added_lines: vec![ChangedLine {
                    line: at,
                    new_side_line: at,
                    text: "limit: threshold,".to_string(),
                }],
                removed_lines: vec![],
            };
            let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                files: BTreeMap::from([(
                    path.clone(),
                    FileFacts {
                        path: path.clone(),
                        source: source.into(),
                        ..FileFacts::default()
                    },
                )]),
                ..Default::default()
            });
            probes_for_file(Path::new("workspace"), &changed, &index)
        };
        let as_code = probes_for("let c = Config {\n limit: threshold,\n};\n");
        assert!(
            !as_code.is_empty(),
            "control: the same text outside an attribute must still seed a probe"
        );
        for attribute in [
            "#![allow(\n limit: threshold,\n)]\n",
            "#[cfg_attr(\n    feature = \"x\",\n    allow(\n limit: threshold,\n    ),\n)]\nfn f() {}\n",
        ] {
            let in_attribute = probes_for(attribute);
            assert!(in_attribute.is_empty(), "{attribute}: {in_attribute:?}");
        }
    }

    #[test]
    fn multi_line_use_entries_seed_no_probe_but_the_same_text_as_code_does() {
        // #8389, dogfood (ripgrep `68b3c9e`): an entry added to or removed
        // from a wrapped `use a::{..};` is import text, like `use a::B;`.
        let entry = "limit::threshold,";
        let added = |source: &str| {
            let at = source
                .lines()
                .position(|line| line.trim() == entry)
                .map_or(0, |index| index + 1);
            assert!(at > 0, "premise: the source holds the entry: {source}");
            block_probes(source, &[(at, entry)], &[])
        };
        let as_code = added("let c = call(\n    limit::threshold,\n);\n");
        assert!(
            !as_code.is_empty(),
            "control: the same text outside a use declaration must still seed a probe"
        );
        for import in [
            "use config::{\n    limit::threshold,\n};\nfn f() {}\n",
            "pub use config::{\n    inner::{\n        limit::threshold,\n    },\n    other,\n};\n",
        ] {
            let in_import = added(import);
            assert!(in_import.is_empty(), "{import}: {in_import:?}");
        }
        // A visibility-qualified re-export can retarget existing call sites,
        // so its single-line form is probed and its entries stay probed too.
        let scoped = added("pub(crate) use config::{\n    limit::threshold,\n};\n");
        assert!(!scoped.is_empty(), "{scoped:?}");
        // The removed side reads the old file: dropping the entry from the
        // wrapped import seeds nothing; dropping the same text from a call does.
        let removed = |head: &str| block_probes(head, &[], &[(2, 2, entry)]);
        let dropped_import = removed("use config::{\n};\nfn f() {}\n");
        assert!(dropped_import.is_empty(), "{dropped_import:?}");
        let dropped_argument = removed("let c = call(\n);\n");
        assert!(
            !dropped_argument.is_empty(),
            "control: {dropped_argument:?}"
        );
    }

    #[test]
    fn use_continuation_lines_cover_the_span_and_fail_closed() {
        let lines = |source: &str| {
            use_continuation_lines(source)
                .into_iter()
                .collect::<Vec<_>>()
        };
        // Lines after the opener through the closing `};`.
        assert_eq!(
            lines("use a::{\n    B,\n    c::D as E,\n};\nfn f() {}\n"),
            [2, 3, 4]
        );
        assert_eq!(lines("    pub use a::\n        b::*;\n"), [2]);
        // A one-line import has no continuation line.
        assert!(lines("use a::{B, C};\nfn f() {}\n").is_empty());
        // The closing line counts only when nothing follows the `;`.
        assert_eq!(lines("use a::{\n    B,\n}; fn f() {\n    g();\n}\n"), [2]);
        // Comment text does not move the span.
        assert_eq!(lines("use a::{\n    B, // ; }\n    C,\n};\n"), [2, 3, 4]);
        // Unclosed, closed outside its braces, or not a `use` tree: nothing.
        assert!(lines("use a::{\n    B,\nfn f() {}\n").is_empty());
        assert!(lines("use a::{\n    B,\n    C\n").is_empty());
        assert!(lines("use a::\n    B }\n;\n").is_empty());
        assert!(lines("use a::{\n    B = c(1),\n};\n").is_empty());
        // Import-shaped tokens inside a token-observing macro are its data.
        assert!(
            lines("fn f() -> &'static str {\n    stringify!({\n        use a::{\n            B,\n        };\n    })\n}\n")
                .is_empty()
        );
        // Only `use` and `pub use` as the first token of a line open a span.
        assert!(lines("pub(crate) use a::{\n    B,\n};\n").is_empty());
        assert!(lines("let v = x; use a::{\n    B,\n};\n").is_empty());
        assert!(lines("reuse a::{\n    B,\n};\n").is_empty());
    }

    #[test]
    fn attribute_continuation_lines_cover_the_span_and_fail_closed() {
        let lines = |source: &str| {
            attribute_continuation_lines(source)
                .into_iter()
                .collect::<Vec<_>>()
        };
        // Lines after the opener through the closing `)]`.
        assert_eq!(
            lines("#![allow(\n    a,\n    b,\n)]\nfn f() {}\n"),
            [2, 3, 4]
        );
        // A one-line attribute has no continuation line.
        assert!(lines("#[allow(a)]\nfn f() {}\n").is_empty());
        // The closing line counts only when nothing follows the bracket.
        assert_eq!(lines("#[allow(\n    a,\n)] fn f() {\n    g();\n}\n"), [2]);
        // Bracket text in a string or comment does not move the span, and an
        // attribute that never closes marks nothing.
        assert_eq!(lines("#[doc = \"]\"]\nfn f() {}\n"), Vec::<usize>::new());
        assert_eq!(lines("#[a(\n    \"]\", // ]\n    b,\n)]\n"), [2, 3, 4]);
        assert!(lines("#[allow(\n    a,\nfn f() {}\n").is_empty());
        // A `#[` that is not the first token of its line starts nothing.
        assert!(lines("let v = x; #[allow(\n    a,\n)]\n").is_empty());
    }

    #[test]
    fn an_item_level_closing_brace_seeds_no_probe_but_one_inside_a_function_does() {
        // #10090, dogfood (itertools `b2a978a`): appending `fn two` and a
        // struct after a trait method makes git report the trait's closing
        // `}` as added. It closes an item, not a branch.
        let path = PathBuf::from("src/lib.rs");
        let function = |name: &str, start_line: usize, end_line: usize| FunctionFact {
            id: SymbolId(name.to_string()),
            name: name.to_string(),
            file: path.clone(),
            start_line,
            end_line,
            body: String::new().into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let index = |functions: Vec<FunctionFact>| {
            RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                files: BTreeMap::from([(
                    path.clone(),
                    FileFacts {
                        path: path.clone(),
                        functions,
                        ..FileFacts::default()
                    },
                )]),
                ..Default::default()
            })
        };
        let probe_lines = |index: &RustIndex, added: &[(usize, &str)]| {
            let changed = ChangedFile {
                path: path.clone(),
                added_lines: added
                    .iter()
                    .map(|(line, text)| ChangedLine {
                        line: *line,
                        new_side_line: *line,
                        text: (*text).to_string(),
                    })
                    .collect(),
                removed_lines: vec![],
            };
            probes_for_file(Path::new("workspace"), &changed, index)
                .iter()
                .map(|probe| probe.location.line)
                .collect::<Vec<_>>()
        };

        // `trait Ext` is lines 1-9, `fn one` 2-4, the new `fn two` 6-8.
        let trait_index = index(vec![function("one", 2, 4), function("two", 6, 8)]);
        let appended = [
            (7, "        self.one() + 1"),
            (9, "}"),
            (11, "pub struct Err {"),
            (12, "    pub x: i32,"),
        ];
        let lines = probe_lines(&trait_index, &appended);
        assert!(
            lines.contains(&7),
            "control: the body line stays: {lines:?}"
        );
        assert!(!lines.contains(&9), "{lines:?}");
        for closer in ["}", "};", "},", "} // end", "})", "],", "];"] {
            let lines = probe_lines(&trait_index, &[(9, closer)]);
            assert!(lines.is_empty(), "`{closer}`: {lines:?}");
        }
        // A closer that is part of a changed expression line is not delimiter-only.
        let lines = probe_lines(&trait_index, &[(9, "    foo(x) }")]);
        assert!(lines.contains(&9), "expression closer: {lines:?}");

        // The same closer inside a function body keeps its probe (#4216): it
        // can end a branch that moves existing code.
        let body_index = index(vec![function("f", 1, 6)]);
        let lines = probe_lines(&body_index, &[(3, "        a();"), (4, "    }")]);
        assert!(lines.contains(&4), "{lines:?}");
        // A closer exactly on a function's `end_line` is inside its span.
        let lines = probe_lines(&body_index, &[(6, "}")]);
        assert!(lines.contains(&6), "{lines:?}");
        // A file with no indexed function cannot show "outside every function".
        let lines = probe_lines(&index(vec![]), &[(9, "}")]);
        assert!(lines.contains(&9), "{lines:?}");
        // Nor can a file with no file facts at all.
        let lines = probe_lines(&RustIndex::default(), &[(9, "}")]);
        assert!(lines.contains(&9), "{lines:?}");
    }

    #[test]
    fn a_function_closer_slid_ahead_of_an_appended_item_seeds_no_probe() {
        // #15270: `agent stub --write` appends `mod ripr_tests { .. }` after
        // `is_adult`. git reports the function's own `}` (line 3) as the first
        // added line and the module's `}` (line 11) as unchanged context.
        let path = PathBuf::from("src/lib.rs");
        let source = "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n\n#[cfg(test)]\nmod ripr_tests {\n    #[test]\n    fn t() {\n        assert!(super::is_adult(18));\n    }\n}\n";
        let function = |name: &str, start_line: usize, end_line: usize| FunctionFact {
            id: SymbolId(name.to_string()),
            name: name.to_string(),
            file: path.clone(),
            start_line,
            end_line,
            body: String::new().into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let index = |functions: Vec<FunctionFact>| {
            RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                files: BTreeMap::from([(
                    path.clone(),
                    FileFacts {
                        path: path.clone(),
                        source: source.into(),
                        functions,
                        ..FileFacts::default()
                    },
                )]),
                ..Default::default()
            })
        };
        // `closer` overrides the added text of line 3 (the function closer).
        let probe_lines_with = |index: &RustIndex, added: &[usize], closer: &str| {
            let lines = source.lines().collect::<Vec<_>>();
            let changed = ChangedFile {
                path: path.clone(),
                added_lines: added
                    .iter()
                    .map(|&line| ChangedLine {
                        line,
                        new_side_line: line,
                        text: if line == 3 {
                            closer.to_string()
                        } else {
                            lines.get(line - 1).copied().unwrap_or_default().to_string()
                        },
                    })
                    .collect(),
                removed_lines: vec![],
            };
            probes_for_file(Path::new("workspace"), &changed, index)
                .iter()
                .map(|probe| probe.location.line)
                .collect::<Vec<_>>()
        };
        let probe_lines = |index: &RustIndex, added: std::ops::RangeInclusive<usize>| {
            probe_lines_with(index, &added.collect::<Vec<_>>(), "}")
        };

        let appended = index(vec![function("is_adult", 1, 3), function("t", 8, 10)]);
        let lines = probe_lines(&appended, 2..=10);
        assert!(
            lines.contains(&2),
            "control: the changed predicate stays: {lines:?}"
        );
        assert!(!lines.contains(&3), "the slid function closer: {lines:?}");

        // Without a following context closer the function's closer stays
        // probed (the run ends at the file's last added line).
        let lines = probe_lines(&appended, 2..=11);
        assert!(
            lines.contains(&3),
            "no context closer to slide onto: {lines:?}"
        );
        // A context closer inside a function span is not item-level: sliding
        // onto it would move a probe-worthy closer, so line 3 keeps its probe.
        let enclosing = index(vec![function("is_adult", 1, 3), function("t", 8, 11)]);
        let lines = probe_lines(&enclosing, 2..=10);
        assert!(
            lines.contains(&3),
            "context closer inside a function: {lines:?}"
        );
        // A closer that is not its function's `end_line` (a branch closer)
        // keeps its probe even when the same context follows.
        let longer = index(vec![function("is_adult", 1, 4), function("t", 8, 10)]);
        let lines = probe_lines(&longer, 2..=10);
        assert!(
            lines.contains(&3),
            "a closer before the function's end: {lines:?}"
        );
        // A slide needs identical lines: an indented closer never pairs with
        // the item-level `}` that follows, so it keeps its probe.
        let lines = probe_lines_with(&appended, &(2..=10).collect::<Vec<_>>(), "    }");
        assert!(lines.contains(&3), "indentation differs: {lines:?}");
        // A gap ends the added run early (at line 5), so the context closer
        // after the last added line is not the one the run slides onto.
        let gapped = [2, 3, 4, 5, 7, 8, 9, 10];
        let lines = probe_lines_with(&appended, &gapped, "}");
        assert!(lines.contains(&3), "gap in the added run: {lines:?}");
    }

    #[test]
    fn an_accumulator_rewrite_of_a_call_leaves_no_removed_call_deletion() {
        // #8027: the removed `total = compute(x);` is paired away by its
        // accumulator rewrite instead of minting a base-side call_deletion.
        for (removed, added) in [
            (
                "        total = compute(*x);",
                "        total += compute(*x);",
            ),
            (
                "        count = count + line.split_whitespace().count();",
                "        count += line.split_whitespace().count();",
            ),
        ] {
            let probes = shapes_probes(added, removed, &[], "");
            assert!(
                probes
                    .iter()
                    .all(|probe| probe.family != ProbeFamily::CallDeletion),
                "{removed} -> {added}: {probes:?}"
            );
        }
        // A real call deletion on the removed side is still reported: the
        // update calls nothing, another callee, only the deleted call's
        // argument, the same method on another receiver, or appends to
        // another accumulator.
        for (removed, added) in [
            ("        notify(total);", "        total += 1;"),
            ("        notify(total);", "        total += compute(*x);"),
            (
                "        notify(total);",
                "        total = total + compute(*x);",
            ),
            (
                "        notify(compute(*x));",
                "        total += compute(*x);",
            ),
            (
                "        total = notify.compute(*x);",
                "        total += other.compute(*x);",
            ),
            (
                "        notify.push_str(&format!(\"{}\", x));",
                "        total += &format!(\"{}\", x);",
            ),
        ] {
            let probes = shapes_probes(added, removed, &[], "");
            assert!(
                probes
                    .iter()
                    .any(|probe| probe.family == ProbeFamily::CallDeletion
                        && (probe.expression.contains("notify")
                            || probe
                                .before
                                .as_deref()
                                .is_some_and(|before| before.contains("notify")))),
                "{removed} -> {added}: {probes:?}"
            );
        }
    }

    /// One changed line `removed` -> `added` with a single parser shape.
    /// `file_source` is the file text the shape offsets resolve against; call
    /// shapes need the real bytes (a line-leading shape followed by `;`) to
    /// route as standalone, while other families only need the shape text.
    fn single_shape_probes(
        added: &str,
        removed: &str,
        kind: ProbeShapeKind,
        shape_text: &str,
        file_source: &str,
    ) -> Vec<Probe> {
        shapes_probes(added, removed, &[(kind, shape_text)], file_source)
    }

    /// Probes for one changed line whose parser shapes are `shapes`, each
    /// found by its first occurrence in `file_source`, else on the added line.
    fn shapes_probes(
        added: &str,
        removed: &str,
        shapes: &[(ProbeShapeKind, &str)],
        file_source: &str,
    ) -> Vec<Probe> {
        shapes_probes_with_deletions(added, removed, &[], shapes, file_source)
    }

    /// `shapes_probes` plus pure deletions in a separate later hunk, each
    /// `(old line, text)` with no added counterpart.
    fn shapes_probes_with_deletions(
        added: &str,
        removed: &str,
        deletions: &[(usize, &str)],
        shapes: &[(ProbeShapeKind, &str)],
        file_source: &str,
    ) -> Vec<Probe> {
        let path = PathBuf::from("src/lib.rs");
        let line = |text: &str| ChangedLine {
            line: 3,
            new_side_line: 3,
            text: text.to_string(),
        };
        let mut removed_lines = vec![line(removed)];
        removed_lines.extend(deletions.iter().map(|(old_line, text)| ChangedLine {
            line: *old_line,
            new_side_line: *old_line,
            text: (*text).to_string(),
        }));
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![line(added)],
            removed_lines,
        };
        let probe_shapes = shapes
            .iter()
            .map(|(kind, shape_text)| {
                let start_byte = file_source
                    .find(shape_text)
                    .unwrap_or_else(|| 20 + added.find(shape_text).unwrap_or(0));
                ProbeShapeFact {
                    start_line: 3,
                    end_line: 3,
                    start_byte: crate::analysis::facts::probe_shape_position(start_byte),
                    end_byte: crate::analysis::facts::probe_shape_position(
                        start_byte + shape_text.len(),
                    ),
                    kind: *kind,
                    text: (*shape_text).into(),
                    value_consumed: false,
                    source_lines: None,
                }
            })
            .collect();
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    functions: vec![FunctionFact {
                        id: SymbolId("buf::format".to_string()),
                        name: "format".to_string(),
                        file: path.clone(),
                        start_line: 1,
                        end_line: 5,
                        body: format!("fn format() {{ {added} }}").into(),
                        calls: crate::analysis::facts::SharedFactSlice::empty(),
                        returns: vec![],
                        literals: crate::analysis::facts::SharedFactSlice::empty(),
                        source_role: FunctionSourceRole::Production,
                        attrs: crate::analysis::facts::SharedFactSlice::empty(),
                        impl_attrs: Vec::new(),
                        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                        item: Default::default(),
                        impl_context: Default::default(),
                    }],
                    probe_shapes,
                    source: file_source.into(),
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        probes_for_file(Path::new("workspace"), &changed, &index)
    }

    /// Pair wiring: a neutral respelling beside a real change in one hunk
    /// seeds no probe for the neutral pair and still probes the real change,
    /// with old-file line numbers that differ from the new-side ones.
    #[test]
    fn a_neutral_pair_is_skipped_beside_a_changed_pair() {
        let path = PathBuf::from("src/lib.rs");
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![
                ChangedLine {
                    line: 13,
                    new_side_line: 13,
                    text: "fn next(&mut self) -> Option<Chunk<'_>> {".to_string(),
                },
                ChangedLine {
                    line: 14,
                    new_side_line: 14,
                    text: "fn peek(&mut self) -> Option<Other> {".to_string(),
                },
            ],
            removed_lines: vec![
                ChangedLine {
                    line: 3,
                    new_side_line: 13,
                    text: "fn next(&mut self) -> Option<Chunk> {".to_string(),
                },
                ChangedLine {
                    line: 4,
                    new_side_line: 13,
                    text: "fn peek(&mut self) -> Option<Chunk> {".to_string(),
                },
            ],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: "".into(),
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        assert!(
            probes.iter().all(|probe| probe.location.line == 14),
            "{probes:?}"
        );
        assert!(!probes.is_empty(), "the changed pair keeps its probe");
    }

    fn replacement(removed: &[(usize, &str)], added: &[(usize, &str)]) -> ChangedFile {
        let start = added.first().map_or(1, |(line, _)| *line);
        let line = |(line, text): &(usize, &str), new_side_line: usize| ChangedLine {
            line: *line,
            new_side_line,
            text: (*text).to_string(),
        };
        ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: added.iter().map(|l| line(l, l.0)).collect(),
            removed_lines: removed.iter().map(|l| line(l, start)).collect(),
        }
    }

    /// #8389 (syn 96801f7): a line identical on both sides of an uneven
    /// replacement block is unchanged, so it seeds no probe, while the real
    /// edit beside it still does.
    #[test]
    fn an_identical_line_inside_a_replacement_block_seeds_no_probe() {
        let same = "end: span.end.prev_span(),";
        let changed = replacement(
            &[(10, "start: old_start.offset(1),"), (11, same)],
            &[
                (20, same),
                (21, "start: new_start.offset(1),"),
                (22, "extra: span.len(),"),
            ],
        );
        let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
        assert!(
            probes.iter().all(|probe| probe.expression != same),
            "the unchanged line must not seed a probe: {probes:?}"
        );
        assert!(
            probes
                .iter()
                .any(|probe| probe.expression == "start: new_start.offset(1),"),
            "the real edit keeps its probe: {probes:?}"
        );
    }

    /// Fail-closed: a repeated identical line pairs by guess, so it keeps
    /// its probes; a line edited by one character is still a change.
    #[test]
    fn identical_line_suppression_is_fail_closed() {
        let same = "end: span.end.prev_span(),";
        let twice = replacement(
            &[(10, same), (11, same)],
            &[(20, same), (21, same), (22, "extra: span.len(),")],
        );
        assert!(twice.identical_replacement_lines().is_empty());
        let probes = probes_for_file(Path::new("workspace"), &twice, &RustIndex::default());
        assert!(
            probes.iter().any(|probe| probe.expression == same),
            "{probes:?}"
        );
        let edited = replacement(
            &[(10, "end: span.start.prev_span(),"), (11, "let z = 1;")],
            &[(20, same), (21, "let y = 2;"), (22, "let w = 3;")],
        );
        assert!(edited.identical_replacement_lines().is_empty());
        let probes = probes_for_file(Path::new("workspace"), &edited, &RustIndex::default());
        assert!(
            probes.iter().any(|probe| probe.expression == same),
            "{probes:?}"
        );
    }

    /// #14428: a `match` rewritten as `let ... else` (clippy
    /// `manual_let_else`) keeps its diverging statement, so the removed
    /// `None => return R,` arm and the added `return R;` pair and seed no
    /// probe. A changed scrutinee or a changed return value keeps both.
    #[test]
    fn a_manual_let_else_rewrite_pairs_its_diverging_statement() {
        let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
            line,
            new_side_line,
            text: text.to_string(),
        };
        let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: added,
            removed_lines: removed,
        };
        let rewritten = changed(
            vec![
                line(20, 20, "let Some(rhs) = rhs.next() else {"),
                line(24, 24, "return Ordering::Greater;"),
            ],
            vec![
                line(20, 20, "let rhs = match rhs.next() {"),
                line(24, 24, "None => return Ordering::Greater,"),
                line(25, 24, "Some(rhs) => rhs,"),
            ],
        );
        assert_eq!(rewritten.let_else_diverging_pairs(), vec![(24, 24)]);
        let probes = probes_for_file(Path::new("workspace"), &rewritten, &RustIndex::default());
        assert!(
            probes
                .iter()
                .all(|probe| !probe.expression.contains("return Ordering::Greater")),
            "the paired diverging statement must not seed a probe: {probes:?}"
        );
        let changed_scrutinee = changed(
            vec![
                line(20, 20, "let Some(rhs) = other.next() else {"),
                line(24, 24, "return Ordering::Greater;"),
            ],
            vec![
                line(20, 20, "let rhs = match rhs.next() {"),
                line(24, 24, "None => return Ordering::Greater,"),
                line(25, 24, "Some(rhs) => rhs,"),
            ],
        );
        assert!(changed_scrutinee.let_else_diverging_pairs().is_empty());
        let changed_value = changed(
            vec![
                line(20, 20, "let Some(rhs) = rhs.next() else {"),
                line(24, 24, "return Ordering::Less;"),
            ],
            vec![
                line(20, 20, "let rhs = match rhs.next() {"),
                line(24, 24, "None => return Ordering::Greater,"),
                line(25, 24, "Some(rhs) => rhs,"),
            ],
        );
        assert!(changed_value.let_else_diverging_pairs().is_empty());
        let probes = probes_for_file(
            Path::new("workspace"),
            &changed_value,
            &RustIndex::default(),
        );
        assert!(
            probes
                .iter()
                .any(|probe| probe.expression.contains("return Ordering::Less")),
            "a changed diverging statement keeps its probe: {probes:?}"
        );
    }

    #[test]
    fn manual_let_else_pairing_requires_an_unqualified_adjacent_some_pattern() {
        for (pattern, expected) in [
            ("Some(x)", vec![(21, 22)]),
            ("None", vec![]),
            ("Option::Some(x)", vec![]),
            ("Some (x)", vec![]),
        ] {
            let opener = format!("let {pattern} = option else {{");
            let changed = replacement(
                &[(20, "let x = match option {"), (22, "None => return 0,")],
                &[(20, &opener), (21, "return 0;")],
            );
            assert_eq!(changed.let_else_diverging_pairs(), expected, "{pattern}");
        }
    }

    /// #14428 fail-closed: a repeated diverging statement, a multi-line arm,
    /// or a second statement in the `else` block never pairs by guess.
    #[test]
    fn manual_let_else_pairing_is_fail_closed() {
        let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
            line,
            new_side_line,
            text: text.to_string(),
        };
        let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: added,
            removed_lines: removed,
        };
        let repeated = changed(
            vec![
                line(20, 20, "let Some(rhs) = rhs.next() else {"),
                line(24, 24, "return Ordering::Greater;"),
            ],
            vec![
                line(20, 20, "let rhs = match rhs.next() {"),
                line(24, 24, "None => return Ordering::Greater,"),
                line(25, 24, "None => return Ordering::Greater,"),
            ],
        );
        assert!(repeated.let_else_diverging_pairs().is_empty());
        let block_arm = changed(
            vec![
                line(20, 20, "let Some(rhs) = rhs.next() else {"),
                line(24, 24, "return Ordering::Greater;"),
            ],
            vec![
                line(20, 20, "let rhs = match rhs.next() {"),
                line(24, 24, "None => {"),
                line(25, 24, "return Ordering::Greater;"),
                line(26, 24, "}"),
            ],
        );
        assert!(block_arm.let_else_diverging_pairs().is_empty());
        let second_statement = changed(
            vec![
                line(20, 20, "let Some(rhs) = rhs.next() else {"),
                line(21, 21, "log();"),
                line(24, 24, "return Ordering::Greater;"),
            ],
            vec![
                line(20, 20, "let rhs = match rhs.next() {"),
                line(24, 24, "None => return Ordering::Greater,"),
            ],
        );
        assert!(second_statement.let_else_diverging_pairs().is_empty());
    }

    /// A reversed `let None = ... else` pattern diverges on the opposite
    /// variant, so it must not pair with a removed `None => return R,` arm.
    #[test]
    fn a_reversed_let_else_pattern_never_pairs() {
        let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
            line,
            new_side_line,
            text: text.to_string(),
        };
        let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: added,
            removed_lines: removed,
        };
        let reversed = changed(
            vec![
                line(20, 20, "let None = rhs.next() else {"),
                line(24, 24, "return Ordering::Greater;"),
            ],
            vec![
                line(20, 20, "let rhs = match rhs.next() {"),
                line(24, 24, "None => return Ordering::Greater,"),
                line(25, 24, "Some(rhs) => rhs,"),
            ],
        );
        assert!(
            reversed.let_else_diverging_pairs().is_empty(),
            "reversed pattern paired: {:?}",
            reversed.let_else_diverging_pairs()
        );
    }

    /// A removed arm in one function must not pair with an added
    /// `let ... else` in a neighbouring function.
    #[test]
    fn a_neighbouring_functions_arm_never_pairs() {
        let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
            line,
            new_side_line,
            text: text.to_string(),
        };
        let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: added,
            removed_lines: removed,
        };
        let cross = changed(
            vec![
                line(30, 23, "let Some(v) = option else {"),
                line(31, 24, "return 0;"),
            ],
            vec![
                line(10, 20, "let x = match option {"),
                line(12, 20, "None => return 0,"),
            ],
        );
        assert!(
            cross.let_else_diverging_pairs().is_empty(),
            "cross-function paired: {:?}",
            cross.let_else_diverging_pairs()
        );
    }

    /// ` = ` inside a string literal in the scrutinee must not defeat
    /// pairing.
    #[test]
    fn a_scrutinee_with_an_equals_sign_still_pairs() {
        let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
            line,
            new_side_line,
            text: text.to_string(),
        };
        let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: added,
            removed_lines: removed,
        };
        let s = changed(
            vec![
                line(20, 20, "let Some(x) = lookup(\"a = b\") else {"),
                line(24, 24, "return 0;"),
            ],
            vec![
                line(20, 20, "let x = match lookup(\"a = b\") {"),
                line(24, 24, "None => return 0,"),
            ],
        );
        assert_eq!(
            s.let_else_diverging_pairs(),
            vec![(24, 24)],
            "string scrutinee lost the pair"
        );
    }

    /// A pattern that itself holds ` = ` inside a string literal cannot be
    /// split from the scrutinee by the first ` = `, so it fails closed
    /// rather than pairing the wrong text.
    #[test]
    fn a_pattern_with_an_equals_sign_never_pairs() {
        let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
            line,
            new_side_line,
            text: text.to_string(),
        };
        let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: added,
            removed_lines: removed,
        };
        let s = changed(
            vec![
                line(20, 20, "let Some(\"a = b\") = lookup() else {"),
                line(24, 24, "return 0;"),
            ],
            vec![
                line(20, 20, "let x = match lookup() {"),
                line(24, 24, "None => return 0,"),
            ],
        );
        assert!(
            s.let_else_diverging_pairs().is_empty(),
            "pattern with ` = ` paired: {:?}",
            s.let_else_diverging_pairs()
        );
    }

    /// Review of #8913: pairing must not hide a reorder, an argument swap, or a
    /// line hoisted across a block boundary; each is an edit.
    #[test]
    fn identical_line_pairing_never_hides_reorders_or_block_moves() {
        let reordered = replacement(
            &[(10, "validate(x);"), (11, "commit(x);")],
            &[(20, "commit(x);"), (21, "validate(x);")],
        );
        assert!(reordered.identical_replacement_lines().is_empty());
        let swapped_args = replacement(
            &[(10, "f("), (11, "a,"), (12, "b,"), (13, ")")],
            &[(20, "f("), (21, "b,"), (22, "a,"), (23, ")")],
        );
        assert!(swapped_args.identical_replacement_lines().is_empty());
        let hoisted = replacement(
            &[(10, "if a {"), (11, "x"), (12, "}")],
            &[(20, "if a {"), (21, "}"), (22, "x")],
        );
        assert!(hoisted.identical_replacement_lines().is_empty());
        let closed_early = replacement(&[(10, "x")], &[(20, "}"), (21, "x")]);
        assert!(closed_early.identical_replacement_lines().is_empty());
        let in_order = replacement(
            &[(10, "let a = 1;"), (11, "end: span.end.prev_span(),")],
            &[(20, "let b = 2;"), (21, "end: span.end.prev_span(),")],
        );
        assert_eq!(in_order.identical_replacement_lines().len(), 1);
        let moved_continuation = replacement(
            &[
                (10, "let a = load();"),
                (11, "let b = load2()"),
                (12, ".unwrap_or_default();"),
            ],
            &[
                (20, "let a = load()"),
                (21, ".unwrap_or_default();"),
                (22, "let b = load2();"),
            ],
        );
        assert!(moved_continuation.identical_replacement_lines().is_empty());
        let crossed_edit = replacement(
            &[(10, "report_state();"), (11, "update_state(2);")],
            &[(20, "update_state(1);"), (21, "report_state();")],
        );
        assert!(crossed_edit.identical_replacement_lines().is_empty());
        let commented_out = replacement(
            &[(10, "deploy();")],
            &[(20, "/*"), (21, "deploy();"), (22, "*/")],
        );
        assert!(commented_out.identical_replacement_lines().is_empty());
        let revived = replacement(
            &[(10, "/*"), (11, "deploy();"), (12, "*/")],
            &[(20, "deploy();")],
        );
        assert!(revived.identical_replacement_lines().is_empty());
        let trailing_space = replacement(&[(10, "Usage: foo ")], &[(20, "Usage: foo")]);
        assert!(trailing_space.identical_replacement_lines().is_empty());
        let arm_order = replacement(
            &[(10, "first(),"), (11, "second(),")],
            &[(20, "second(),"), (21, "third(),")],
        );
        assert!(arm_order.identical_replacement_lines().is_empty());
        let non_ascii = replacement(
            &[(10, "é: x,"), (11, "a();")],
            &[(20, "b();"), (21, "é: x,")],
        );
        let _ = non_ascii.identical_replacement_lines();
        let reindented_string_line = replacement(&[(10, "payload")], &[(20, "    payload")]);
        assert!(
            reindented_string_line
                .identical_replacement_lines()
                .is_empty()
        );
    }

    /// Probes for `source` (the new file) with the given added
    /// `(new_side_line, text)` and removed `(old_line, new_side_line, text)`.
    fn block_probes(
        source: &str,
        added: &[(usize, &str)],
        removed: &[(usize, usize, &str)],
    ) -> Vec<Probe> {
        let path = PathBuf::from("src/lib.rs");
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: added
                .iter()
                .map(|&(line, text)| ChangedLine {
                    line,
                    new_side_line: line,
                    text: text.to_string(),
                })
                .collect(),
            removed_lines: removed
                .iter()
                .map(|&(line, new_side_line, text)| ChangedLine {
                    line,
                    new_side_line,
                    text: text.to_string(),
                })
                .collect(),
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: source.into(),
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        probes_for_file(Path::new("workspace"), &changed, &index)
    }

    /// #8747: two removed lines joined onto one added line, with the same
    /// respelling, pair nothing by position yet change no behavior.
    #[test]
    fn a_rewrapped_respelling_seeds_no_probe_but_a_rewrapped_change_does() {
        let source = "pub const MAX: SmallIndex = SmallIndex::new_unchecked(isize::MAX - 1);\n";
        let neutral = block_probes(
            source,
            &[(
                1,
                "pub const MAX: SmallIndex = SmallIndex::new_unchecked(isize::MAX - 1);",
            )],
            &[
                (7, 1, "pub const MAX: SmallIndex ="),
                (8, 1, "    SmallIndex::new_unchecked(core::isize::MAX - 1);"),
            ],
        );
        assert!(neutral.is_empty(), "{neutral:?}");
        let changed_source =
            "pub const MAX: SmallIndex = SmallIndex::new_unchecked(isize::MAX - 2);\n";
        let changed = block_probes(
            changed_source,
            &[(
                1,
                "pub const MAX: SmallIndex = SmallIndex::new_unchecked(isize::MAX - 2);",
            )],
            &[
                (7, 1, "pub const MAX: SmallIndex ="),
                (8, 1, "    SmallIndex::new_unchecked(core::isize::MAX - 1);"),
            ],
        );
        assert!(!changed.is_empty(), "a changed value keeps its probe");
    }

    /// #9450: a pure reformat — one line split across lines, the reverse
    /// join, or a reindent — holds the same tokens, so it seeds no probe,
    /// while the same split with one token changed still does.
    #[test]
    fn a_pure_reformat_rewrap_seeds_no_probe_but_a_changed_token_does() {
        let split_source = "fn add(a: i32, b: i32) -> i32 {\n    let total =\n        a +\n        b;\n    total\n}\n";
        let split = block_probes(
            split_source,
            &[
                (2, "    let total ="),
                (3, "        a +"),
                (4, "        b;"),
            ],
            &[(2, 2, "    let total = a + b;")],
        );
        assert!(split.is_empty(), "{split:?}");
        let joined_source =
            "fn add(a: i32, b: i32) -> i32 {\n    let total = a + b;\n    total\n}\n";
        let joined = block_probes(
            joined_source,
            &[(2, "    let total = a + b;")],
            &[
                (2, 2, "    let total ="),
                (3, 2, "        a +"),
                (4, 2, "        b;"),
            ],
        );
        assert!(joined.is_empty(), "{joined:?}");
        let changed_source = "fn add(a: i32, b: i32) -> i32 {\n    let total =\n        a +\n        c;\n    total\n}\n";
        let changed = block_probes(
            changed_source,
            &[
                (2, "    let total ="),
                (3, "        a +"),
                (4, "        c;"),
            ],
            &[(2, 2, "    let total = a + b;")],
        );
        assert!(!changed.is_empty(), "a changed token keeps its probe");
        let reindented_source =
            "fn add(a: i32, b: i32) -> i32 {\n        let total = a + b;\n    total\n}\n";
        let reindented = block_probes(
            reindented_source,
            &[(2, "        let total = a + b;")],
            &[(2, 2, "    let total = a + b;")],
        );
        assert!(reindented.is_empty(), "{reindented:?}");
    }

    /// #9450 witness shape: a one-line function body split at its braces.
    #[test]
    fn a_function_body_split_at_its_braces_seeds_no_probe() {
        let source = "pub fn add(a: i64, b: i64) -> i64 {\n    a + b\n}\n";
        let split = block_probes(
            source,
            &[
                (1, "pub fn add(a: i64, b: i64) -> i64 {"),
                (2, "    a + b"),
                (3, "}"),
            ],
            &[(1, 1, "pub fn add(a: i64, b: i64) -> i64 { a + b }")],
        );
        assert!(split.is_empty(), "{split:?}");
    }

    /// #9450: a one-line body split at its braces (`{ a + b }` over three
    /// lines) joins at wrap points only; the bracket-adjacent spaces inside
    /// the one-line side need the squeezed comparison.
    #[test]
    fn rewrap_squeezes_bracket_spaces_but_fails_closed_on_quotes() {
        assert!(is_behavior_neutral_rewrap(
            &["pub fn add(a: i64, b: i64) -> i64 {", "    a + b", "}"],
            &["pub fn add(a: i64, b: i64) -> i64 { a + b }"]
        ));
        assert_eq!(squeeze_bracket_spaces("{ a + b }"), "{a + b}");
        assert_eq!(squeeze_bracket_spaces("a & &b"), "a & &b");
        assert_eq!(squeeze_bracket_spaces("a && b"), "a && b");
        // A single quote anywhere in the block disables the squeezed
        // comparison: a space can be literal content (`' '`), so a
        // bracket-spacing difference beside a quote stays probed.
        assert!(!is_behavior_neutral_rewrap(
            &["let c = 'x'; f(a, b);"],
            &["let c = 'x'; f(a,b);"]
        ));
    }

    /// Review controls for #9450: position-observing macros, whitespace
    /// character literals, and joint punctuation each keep a
    /// formatting-only-looking change probed, because each changes the
    /// program when the lines move.
    #[test]
    fn position_literal_and_joint_punct_guards_keep_reformats_probed() {
        // `line!` expands to the line it sits on: splitting the statement
        // moves it.
        assert!(!is_behavior_neutral_rewrap(
            &["    let l =", "        line!();"],
            &["    let l = line!();"]
        ));
        // `column!` expands to its column: a pure reindent moves it.
        assert!(!is_behavior_neutral_respelling(
            "        let d = column!();",
            "    let d = column!();"
        ));
        assert!(is_behavior_neutral_respelling(
            "        let d = 1;",
            "    let d = 1;"
        ));
        // A whitespace character literal (real tab) joined against a space
        // literal would collapse to the same joined text.
        assert!(has_whitespace_char_literal("let c = '\t';"));
        assert!(!is_behavior_neutral_rewrap(
            &["let c = ' ';", "f(a, b);"],
            &["let c = '\t'; f(a, b);"]
        ));
        // Squeezing must not merge `-` and `>` into the joint punct `->`,
        // or `<` and `=` into `<=`: macro matching distinguishes them.
        assert_eq!(squeeze_bracket_spaces("m!(a -> b)"), "m!(a -> b)");
        assert!(!is_behavior_neutral_rewrap(
            &["let v = selector!(<=);"],
            &["let v = selector!(< =);"]
        ));
        // A no-break space is whitespace to joining too, so a literal
        // holding one vetoes neutrality like a space or tab literal.
        assert!(has_whitespace_char_literal("let c = '\u{a0}';"));
        // A wrap before a comma after another punct must not join them
        // (`-` `,` into `-,`), and squeezing never touches commas.
        assert_eq!(
            join_tokens(&["let v = m!(a -", "    , b);"]),
            "let v = m!(a - , b);"
        );
        assert!(!is_behavior_neutral_rewrap(
            &["let v = m!(a -, b);"],
            &["let v = m!(a -", "    , b);"]
        ));
        assert_eq!(squeeze_bracket_spaces("f(a, b)"), "f(a, b)");
        assert!(!is_behavior_neutral_rewrap(
            &["let v = m!(a -> b);"],
            &["let v = m!(a -", "    > b);"]
        ));
    }

    /// A position macro whose name and `!` sit on different lines names no
    /// single line, so the per-line guard reads nothing; the whole-file
    /// invocation-span scan must still keep the block probed, because the
    /// rewrap moves the expansion's line.
    #[test]
    fn a_split_position_macro_keeps_its_rewrap_probed() {
        let lines = position_macro_lines("fn f() {\n    line\n    !()\n}\n");
        assert_eq!(lines, std::collections::BTreeSet::from([2, 3]), "{lines:?}");
        // The rewrap changes the value (1 -> 2) while the joined token
        // streams stay identical.
        let source = "pub fn value() -> u32 {\n    line\n    !()\n}\n";
        let split = block_probes(
            source,
            &[
                (1, "pub fn value() -> u32 {"),
                (2, "    line"),
                (3, "    !()"),
                (4, "}"),
            ],
            &[(1, 1, "pub fn value() -> u32 { line"), (2, 1, "!() }")],
        );
        assert!(
            !split.is_empty(),
            "a split line!() keeps its probe: {split:?}"
        );
    }

    /// Indenting only the name of a split `column!()` moves its expansion
    /// column while the replaced pair stays trim-equal, so the reindent path
    /// must be vetoed by the whole-file span scan too.
    #[test]
    fn a_reindented_split_position_macro_keeps_its_probe() {
        let new_source = "pub fn value() -> u32 {\n    column\n  !()\n}\n";
        let reindented = block_probes(new_source, &[(2, "    column")], &[(2, 2, "  column")]);
        assert!(
            !reindented.is_empty(),
            "a reindented split column!() keeps its probe: {reindented:?}"
        );
    }

    #[test]
    fn rewrap_normalization_keeps_word_boundaries() {
        assert!(is_behavior_neutral_rewrap(
            &["let max = i32::MAX;"],
            &["let max =", "    core::i32::MAX;"],
        ));
        // Joining `let` and `max` into one word is a different program text.
        assert!(!is_behavior_neutral_rewrap(
            &["letmax = i32::MAX;"],
            &["let", "max = core::i32::MAX;"],
        ));
        // A pure reformat holds no respelling, but its joined token stream
        // is identical, so it is behavior-neutral too.
        assert!(is_behavior_neutral_rewrap(
            &["let a = b;"],
            &["let a =", "b;"]
        ));
    }

    /// A continuation line of a multi-line string literal carries no quote on
    /// that line, yet it is output text, not code.
    #[test]
    fn a_respelling_inside_a_multiline_string_literal_is_not_neutral() {
        let source =
            "fn f() -> String {\n    format!(\"range\n        limit i32::MAX\n        end\")\n}\n";
        let prose = prose_lines(source);
        assert!(prose.contains(&3), "{prose:?}");
        assert!(!prose.contains(&1) && !prose.contains(&5), "{prose:?}");
        let inside = block_probes(
            source,
            &[(3, "        limit i32::MAX")],
            &[(3, 3, "        limit core::i32::MAX")],
        );
        let code = block_probes(
            "let a = i32::MAX;\n",
            &[(1, "let a = i32::MAX;")],
            &[(1, 1, "let a = core::i32::MAX;")],
        );
        assert!(code.is_empty(), "{code:?}");
        assert!(!inside.is_empty(), "string text keeps its probe");
    }

    /// A character literal is masked like a string, but it is code.
    #[test]
    fn a_char_literal_line_still_reads_as_a_respelling() {
        let code = block_probes(
            "let c = 'x'; let m = i32::MAX;\n",
            &[(1, "let c = 'x'; let m = i32::MAX;")],
            &[(1, 1, "let c = 'x'; let m = core::i32::MAX;")],
        );
        assert!(code.is_empty(), "{code:?}");
        let prose = prose_lines("let s = \"a\"; let c = 'x';\nlet c = 'x';\n");
        assert_eq!(prose, std::collections::BTreeSet::from([1]));
    }

    #[test]
    fn rewrap_joins_wrap_points_without_merging_operators() {
        assert!(is_behavior_neutral_rewrap(
            &["fn f() -> Foo<T> {"],
            &["fn f() -> Foo<'_,", "    T> {"],
        ));
        assert!(!is_behavior_neutral_rewrap(
            &["let m = a && b + i32::MAX;"],
            &["let m = a & &b", " + core::i32::MAX;"],
        ));
    }

    /// Old-file lines shift against new-side ones, and a prose line on only
    /// one side keeps the block probed.
    #[test]
    fn a_prose_line_on_one_side_keeps_a_shifted_rewrap_probed() {
        let source = "fn a() {}\nfn b() {}\nlet m = i32::MAX;\n";
        let neutral = block_probes(
            source,
            &[(3, "let m = i32::MAX;")],
            &[(9, 3, "let m ="), (10, 3, "    core::i32::MAX;")],
        );
        assert!(neutral.is_empty(), "{neutral:?}");
        let string_source = "fn a() {}\nfn b() {}\nlet m = i32::MAX;\n";
        let kept = block_probes(
            string_source,
            &[(3, "let m = i32::MAX;")],
            &[(9, 3, "let m = \"x\" +"), (10, 3, "    core::i32::MAX;")],
        );
        assert!(
            !kept.is_empty(),
            "a quote on the removed side keeps the probe"
        );
    }

    /// `stringify!` reads source tokens, so a respelled path inside it
    /// changes the produced text.
    #[test]
    fn a_respelling_inside_stringify_is_not_neutral() {
        assert!(!is_behavior_neutral_respelling(
            "let label = stringify!(i32::MAX);",
            "let label = stringify!(core::i32::MAX);",
        ));
        assert!(!is_behavior_neutral_rewrap(
            &["let label = stringify!(i32::MAX);"],
            &["let label = stringify!(", "    core::i32::MAX);"],
        ));
    }

    /// Numeric-dot joins change the token stream even when joining the
    /// raw text would make it identical. Exercise both production sides.
    #[test]
    fn numeric_dot_split_and_join_keep_their_probes() {
        for (joined, split) in [
            (
                "pub fn value()->u32 { pick!(1.0) }",
                ["pub fn value()->u32 { pick!(1", ".0) }"],
            ),
            (
                "pub fn value()->u32 { pick!(1_.0) }",
                ["pub fn value()->u32 { pick!(1_", ".0) }"],
            ),
            (
                "pub fn value()->u32 { pick!(1.0) }",
                ["pub fn value()->u32 { pick!(1.", "0) }"],
            ),
            (
                "pub fn value()->u32 { pick!(1.e0) }",
                ["pub fn value()->u32 { pick!(1.", "e0) }"],
            ),
        ] {
            assert!(!is_behavior_neutral_rewrap(&split, &[joined]));
            assert!(!is_behavior_neutral_rewrap(&[joined], &split));
            assert_eq!(join_tokens(&["pick!(1", ".0)"]), "pick!(1 .0)");
            assert_eq!(join_tokens(&["pick!(1.", "0)"]), "pick!(1. 0)");
            assert_eq!(join_tokens(&["pick!(1_.", "0)"]), "pick!(1_. 0)");
            assert_eq!(join_tokens(&["pick!(1.", "word)"]), "pick!(1. word)");
            // Named methods (including a digit-ending receiver) and ordinary
            // tuple fields still join when no numeric token can be formed.
            assert_eq!(join_tokens(&["value2", ".method()"]), "value2.method()");
            assert_eq!(join_tokens(&["value", ".0"]), "value.0");
            for (source, added, removed) in [
                (
                    format!("{}\n{}\n", split[0], split[1]),
                    vec![(1, split[0]), (2, split[1])],
                    vec![(1, 1, joined)],
                ),
                (
                    format!("{joined}\n"),
                    vec![(1, joined)],
                    vec![(1, 1, split[0]), (2, 1, split[1])],
                ),
            ] {
                let probes = block_probes(&source, &added, &removed);
                assert!(
                    !probes.is_empty(),
                    "changed float tokens keep probes: {probes:?}"
                );
            }
        }
    }

    #[test]
    fn rewrap_keeps_separated_dots_apart() {
        assert_eq!(join_tokens(&["a .", ". b"]), "a . . b");
        assert_eq!(join_tokens(&["a", ".b()"]), "a.b()");
        assert!(!is_behavior_neutral_rewrap(
            &["let v = (x, i32::MAX); a .. b"],
            &["let v = (x, core::i32::MAX); a .", ". b"],
        ));
    }

    /// `assert!` and `dbg!` render their argument as source text too, and a
    /// continuation line of a multi-line invocation holds neither the macro
    /// name nor a quote.
    #[test]
    fn a_respelling_inside_a_token_macro_is_not_neutral() {
        for line in [
            "assert!(x == core::i32::MAX);",
            "dbg!(core::i32::MAX);",
            "debug_assert!(x == core::i32::MAX);",
        ] {
            assert!(observes_tokens(line), "{line}");
        }
        assert!(!observes_tokens("assert_eq!(x, core::i32::MAX);"));
        assert!(!observes_tokens("let my_assert = core::i32::MAX;"));
        assert!(!observes_tokens("let a = x.assert_ok(core::i32::MAX);"));
        let source = "fn f() {\n    let a = 1;\n    let s = stringify!(\n        i32::MAX\n    );\n    let b = 2;\n}\n";
        let lines = token_macro_lines(source);
        assert_eq!(
            lines,
            std::collections::BTreeSet::from([3, 4, 5]),
            "{lines:?}"
        );
        let multi = "fn f() {\n    assert!(\n        x == core::i32::MAX\n    );\n    dbg!(\n        core::i32::MAX,\n    );\n    assert_matches!(\n        y,\n        Some(core::i32::MAX)\n    );\n}\n";
        let lines = token_macro_lines(multi);
        assert_eq!(
            lines,
            std::collections::BTreeSet::from([2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
            "{lines:?}"
        );
        let inside = block_probes(
            source,
            &[(4, "        i32::MAX")],
            &[(4, 4, "        core::i32::MAX")],
        );
        let outside = block_probes(
            "let a = i32::MAX;\n",
            &[(1, "let a = i32::MAX;")],
            &[(1, 1, "let a = core::i32::MAX;")],
        );
        assert!(outside.is_empty(), "{outside:?}");
        assert!(!inside.is_empty(), "macro argument text keeps its probe");
        let in_assert = block_probes(
            multi,
            &[(3, "        x == i32::MAX")],
            &[(3, 3, "        x == core::i32::MAX")],
        );
        assert!(
            !in_assert.is_empty(),
            "assert! argument text keeps its probe"
        );
        assert!(token_macro_lines("fn f() {\n    éassert!(\n        x\n    );\n}\n").is_empty());
    }

    #[test]
    fn trivia_before_the_bang_still_reads_as_a_token_macro() {
        for source in [
            "fn f() {\n    let s = stringify !(\n        i32::MAX\n    );\n}\n",
            "fn f() {\n    let s = stringify\n        !(\n        i32::MAX\n    );\n}\n",
            "fn f() {\n    let s = stringify /* c */ !(\n        i32::MAX\n    );\n}\n",
        ] {
            let lines = token_macro_lines(source);
            assert!(
                lines.contains(&3) || lines.contains(&4),
                "{source}: {lines:?}"
            );
        }
        assert!(observes_tokens("dbg !(core::i32::MAX);"));
        assert!(observes_tokens("assert /* c */ !(x);"));
        assert!(!observes_tokens("let ok = dbg != 1;"));
        let spaced = "fn f() {\n    let s = stringify !(\n        i32::MAX\n    );\n}\n";
        let probes = block_probes(
            spaced,
            &[(3, "        i32::MAX")],
            &[(3, 3, "        core::i32::MAX")],
        );
        assert!(
            !probes.is_empty(),
            "continuation-only change keeps its probe"
        );
        let unclosed = "assert!(x == 1;\n".repeat(2000);
        assert!(token_macro_lines(&unclosed).len() >= 2000);
        for (prefix, gap, after_bang) in
            [("\u{85}", "", ""), ("", "\u{85}", ""), ("", "", "\u{85}")]
        {
            let source = format!(
                "fn f() {{\n    let s = {prefix}stringify{gap}!{after_bang}(\n        i32::MAX\n    );\n}}\n"
            );
            let probes = block_probes(
                &source,
                &[(3, "        i32::MAX")],
                &[(3, 3, "        core::i32::MAX")],
            );
            assert!(!probes.is_empty(), "{source:?}");
        }
        let combining = "fn f() {\n    e\u{301}assert!(\n        x\n    );\n}\n";
        assert!(token_macro_lines(combining).is_empty());
    }

    #[test]
    fn a_respelled_signature_line_seeds_no_probe_but_a_changed_one_does() {
        let neutral = shapes_probes(
            "fn next(&mut self) -> Option<Chunk<'_>> {",
            "fn next(&mut self) -> Option<Chunk> {",
            &[],
            "",
        );
        assert!(neutral.is_empty(), "{neutral:?}");
        let changed = shapes_probes(
            "fn next(&mut self) -> Option<Chunk<'_>> {",
            "fn next(&mut self) -> Option<Other> {",
            &[],
            "",
        );
        assert!(!changed.is_empty());
    }

    /// #9166: rustfmt spacing and trailing-comment spacing seed no probes; token
    /// merges and literal whitespace stay probed.
    #[test]
    fn whitespace_only_line_edits_seed_no_probe() {
        for (added, removed) in [
            (
                "self.0 as usize  ==  filter_as_usize(other.0)",
                "self.0 as usize == filter_as_usize(other.0)",
            ),
            (
                "'\\x1b' => self.inner.write_str(\"\\\\x1b\")?, // ESC",
                "'\\x1b' => self.inner.write_str(\"\\\\x1b\")?,  // ESC",
            ),
        ] {
            assert!(
                is_whitespace_or_comment_spacing_only_change(added, removed),
                "{added} vs {removed}"
            );
        }
        assert!(!is_whitespace_or_comment_spacing_only_change(
            "let x = a && b;",
            "let x = a & & b;",
        ));
        assert!(!is_whitespace_or_comment_spacing_only_change(
            r#"let x = "a b";"#,
            r#"let x = "a  b";"#,
        ));
        let source = "match c {\n    'a' => f()?, // ESC\n    _ => {}\n}\n";
        let probes = block_probes(
            source,
            &[(2, "    'a' => f()?, // ESC")],
            &[(2, 2, "    'a' => f()?,  // ESC")],
        );
        assert!(probes.is_empty(), "{probes:?}");
        let column_shift = block_probes(
            "fn f() {\n    let c = column!();\n}\n",
            &[(2, "    let c = column!();")],
            &[(2, 2, "    let c  = column!();")],
        );
        assert!(
            !column_shift.is_empty(),
            "column!() column move keeps its probe: {column_shift:?}"
        );
        let multiline = "fn f() -> String {\n    format!(\"a\n        b c\n        end\")\n}\n";
        let string_interior =
            block_probes(multiline, &[(3, "        b c")], &[(3, 3, "        b  c")]);
        assert!(
            !string_interior.is_empty(),
            "multiline literal interior whitespace keeps its probe: {string_interior:?}"
        );
    }

    /// #14175: a trailing line comment added, removed or reworded beside
    /// unchanged code seeds no probe; a changed token beside it, and a `//`
    /// that is string or block-comment content, keep theirs.
    #[test]
    fn trailing_line_comment_only_edits_seed_no_probe() {
        let source = |line: &str| format!("fn f(total: u32) -> u32 {{\n{line}\n    total\n}}\n");
        let probes = |added: &str, removed: &str| {
            block_probes(&source(added), &[(2, added)], &[(2, 2, removed)])
        };
        for (added, removed) in [
            // Added, removed, reworded.
            ("    if total > 100 { // big orders", "    if total > 100 {"),
            ("    if total > 100 {", "    if total > 100 { // big orders"),
            (
                "    if total > 100 { // large",
                "    if total > 100 { // big",
            ),
            // Spacing before the comment and a string beside it.
            ("    log(\"a // b\");   // note", "    log(\"a // b\");"),
            ("    let c = '/'; // slash", "    let c = '/'; // divide"),
        ] {
            let seeded = probes(added, removed);
            assert!(seeded.is_empty(), "{added} vs {removed}: {seeded:?}");
        }
        for (added, removed) in [
            // The code changed too.
            (
                "    if total >= 100 { // big orders",
                "    if total > 100 {",
            ),
            ("    if total > 100 { // big", "    if total > 10 { // big"),
            // The `//` is string content on one or both sides.
            ("    log(\"a // c\");", "    log(\"a // b\");"),
            ("    log(\"a\"); // b", "    log(\"a // b\");"),
            // The `//` sits in a block comment that then closes onto code.
            ("    /* x // y */ g(total);", "    /* x // y */ h(total);"),
            // Indentation is code layout the whitespace rule owns.
            ("        g(total); // note", "    g(total);"),
        ] {
            let seeded = probes(added, removed);
            assert!(!seeded.is_empty(), "{added} vs {removed} lost its probe");
        }
        // The closing line of a multi-line string: the first `//` is string
        // content, so rewording it changes the value.
        let multiline =
            "fn f() -> &'static str {\n    let s = \"open\n  see // here\"; // note\n    s\n}\n";
        let string_tail = block_probes(
            multiline,
            &[(3, "  see // here\"; // note")],
            &[(3, 3, "  see // there\"; // note")],
        );
        assert!(
            !string_tail.is_empty(),
            "a `//` inside a multi-line string keeps its probe"
        );
        let comment_tail = block_probes(
            multiline,
            &[(3, "  see // here\"; // note")],
            &[(3, 3, "  see // here\"; // remark")],
        );
        assert!(comment_tail.is_empty(), "{comment_tail:?}");

        assert!(
            !super::super::unchanged_code_line::is_trailing_line_comment_only_change(
                "a(); // x",
                Some(5),
                "a(); // x",
                Some(5)
            )
        );
        assert!(
            !super::super::unchanged_code_line::is_trailing_line_comment_only_change(
                "a();", None, "a(); ", None
            )
        );
        // A column that does not land on `//` in the changed text.
        assert!(
            !super::super::unchanged_code_line::is_trailing_line_comment_only_change(
                "a(); // x",
                Some(4),
                "a();",
                None
            )
        );
        assert!(
            !super::super::unchanged_code_line::is_trailing_line_comment_only_change(
                "a(); // x",
                Some(40),
                "a();",
                None
            )
        );
        // A line that is only a comment is not this rule's subject.
        assert!(
            !super::super::unchanged_code_line::is_trailing_line_comment_only_change(
                "    // x",
                Some(4),
                "    // y",
                Some(4)
            )
        );
        assert_eq!(
            super::super::unchanged_code_line::line_comment_columns(
                "a(); // x\nlet u = \"http://h\";\n  b(); // y\n"
            ),
            std::collections::BTreeMap::from([(1, 5), (3, 7)])
        );
    }

    /// #14175: a positional pair with the same text (a line-ending rewrite,
    /// a final newline added or removed) seeds no probe, also beside a real
    /// edit in the same block and for punctuation-only lines; the edited line
    /// keeps its probe.
    #[test]
    fn line_ending_only_pairs_seed_no_probe() {
        let source = "pub fn discount(total: u32) -> u32 {\r\n    if total > 100 {\r\n        total - 10\r\n    } else {\r\n        total\r\n    }\r\n}\r\n";
        let lines = [
            "pub fn discount(total: u32) -> u32 {",
            "    if total > 100 {",
            "        total - 10",
            "    } else {",
            "        total",
            "    }",
            "}",
        ];
        let added = lines
            .iter()
            .enumerate()
            .map(|(at, text)| (at + 1, *text))
            .collect::<Vec<_>>();
        let removed = lines
            .iter()
            .enumerate()
            .map(|(at, text)| (at + 1, 1, *text))
            .collect::<Vec<_>>();
        let churn = block_probes(source, &added, &removed);
        assert!(churn.is_empty(), "{churn:?}");

        // The same rewrite with one real edit: only that line is probed.
        let mut edited = removed.clone();
        edited[1] = (2, 1, "    if total >= 100 {");
        let mixed = block_probes(source, &added, &edited);
        assert!(!mixed.is_empty(), "the edited line lost its probe");
        assert!(
            mixed.iter().all(|probe| probe.location.line == 2),
            "{mixed:?}"
        );

        // A diff file with CRLF line endings leaves the carriage return on
        // one side only.
        let one_sided = block_probes(
            "fn f(total: u32) -> u32 {\n    total - 10\n}\n",
            &[(2, "    total - 10")],
            &[(2, 2, "    total - 10\r")],
        );
        assert!(one_sided.is_empty(), "{one_sided:?}");
    }

    #[test]
    fn behavior_neutral_respellings_seed_no_probe() {
        for (added, removed) in [
            (
                "fn next(&mut self) -> Option<Result<Chunk<'_>>> {",
                "fn next(&mut self) -> Option<Result<Chunk>> {",
            ),
            (
                "let max = SmallIndex::new_unchecked(i32::MAX as usize - 1);",
                "let max = SmallIndex::new_unchecked(core::i32::MAX as usize - 1);",
            ),
        ] {
            assert!(is_behavior_neutral_respelling(added, removed), "{added}");
        }
        for (added, removed) in [
            ("if digit >= b'9' {", "if digit > b'9' {"),
            ("let max = u32::MAX;", "let max = u32::MIN;"),
            ("let max = i32::MAX - 1;", "let max = core::i32::MAX;"),
            ("let max = u32::MAX;", "let max = u32::MAX;"),
            (
                r#"panic!("bad i32::MAX")"#,
                r#"panic!("bad core::i32::MAX")"#,
            ),
            ("x = myi32::MAX;", "x = mycore::i32::MAX;"),
            ("x = foo::u8::MAX;", "x = foo::std::u8::MAX;"),
        ] {
            assert!(!is_behavior_neutral_respelling(added, removed), "{added}");
        }
    }

    /// #6995: a predicate shape narrower than its line takes the same span
    /// of the old line as `before`, so the two sides read alike
    /// (`a > b` / `a >= b`, not `if a > b {` / `a >= b`).
    #[test]
    fn predicate_before_is_cut_to_the_parser_shape_span() {
        let probes = single_shape_probes(
            "if string.len() >= MAX_LEN {",
            "if string.len() > MAX_LEN {",
            ProbeShapeKind::Predicate,
            "string.len() >= MAX_LEN",
            "",
        );

        assert_eq!(probes.len(), 1);
        let probe = &probes[0];
        assert_eq!(probe.family, ProbeFamily::Predicate);
        assert_eq!(probe.after.as_deref(), Some("string.len() >= MAX_LEN"));
        assert_eq!(probe.before.as_deref(), Some("string.len() > MAX_LEN"));
    }

    #[test]
    fn predicate_before_keeps_the_whole_old_line_when_the_body_changes_too() {
        // #15420: classifiers rebuild the old owner from `before`
        // (`guard_side_flip` reads a changed `Err` payload from it), so a
        // condition-plus-body edit must not cut the old line.
        let probes = single_shape_probes(
            "if total > 200 { total - 25 } else { total }",
            "if total >= 100 { total - 10 } else { total }",
            ProbeShapeKind::Predicate,
            "total > 200",
            "",
        );

        assert_eq!(probes.len(), 1);
        let probe = &probes[0];
        assert_eq!(probe.after.as_deref(), Some("total > 200"));
        assert_eq!(
            probe.before.as_deref(),
            Some("if total >= 100 { total - 10 } else { total }")
        );
    }

    /// `with_old_arm_body` over the old source rebuilt from `index`, as the
    /// probe builder shares it per file.
    fn joined_old_arm(line: &str, changed: &ChangedFile, index: &RustIndex) -> String {
        let old = super::super::classify::old_source(index, changed);
        with_old_arm_body(line, changed, old.as_deref())
    }

    /// #5992 review: an uncut old arm head is joined with the next old
    /// line, removed or kept as context, so it never reads as a head cut of
    /// the current line; other old lines come back unchanged.
    #[test]
    fn an_uncut_old_arm_head_carries_its_old_body() {
        let line = |line: usize, text: &str| ChangedLine {
            line,
            new_side_line: line,
            text: text.to_string(),
        };
        // Old: `match n {` / `0 =>` / `0,` / `1..=4 =>` / `2,` / `_ => 0,` / `}`
        // New: `match n {` / `1..=2 => 3,` / `1..=5 =>` / `2,` / `_ => 0,` / `}`
        let new_source = "match n {\n    1..=2 => 3,\n    1..=5 =>\n        2,\n    _ => 0,\n}\n";
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![line(2, "    1..=2 => 3,"), line(3, "    1..=5 =>")],
            removed_lines: vec![
                line(2, "    0 =>"),
                line(3, "        0,"),
                line(4, "    1..=4 =>"),
            ],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                PathBuf::from("src/lib.rs"),
                FileFacts {
                    path: PathBuf::from("src/lib.rs"),
                    source: new_source.into(),
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        // The next old line was removed.
        assert_eq!(joined_old_arm("0 =>", &changed, &index), "0 => 0,");
        // The next old line was kept as context (review residual).
        assert_eq!(joined_old_arm("1..=4 =>", &changed, &index), "1..=4 => 2,");
        assert_eq!(joined_old_arm("_ => 0,", &changed, &index), "_ => 0,");
        // Two heads with this text and different old bodies: which one was
        // paired is not known, so the head is marked unread.
        let mut duplicated = changed.clone();
        duplicated.removed_lines.push(line(6, "    1..=4 =>"));
        assert_eq!(
            joined_old_arm("1..=4 =>", &duplicated, &index),
            "1..=4 => /* old body unread */"
        );
        // One of the duplicated heads has no non-blank next old line.
        let mut blank_after = changed.clone();
        blank_after.removed_lines.push(line(8, "    1..=4 =>"));
        assert_eq!(
            joined_old_arm("1..=4 =>", &blank_after, &index),
            "1..=4 => /* old body unread */"
        );
        // Without the old file the head is marked unread.
        let unindexed = RustIndex::default();
        assert_eq!(
            joined_old_arm("1..=4 =>", &changed, &unindexed),
            "1..=4 => /* old body unread */"
        );
    }

    /// #5992 review: a head-only arm line whose "cut" is the whole old
    /// line still reaches arm selection with its old body joined, never as
    /// a bare head that reads like a cut of this line.
    #[test]
    fn a_whole_line_head_cut_carries_its_old_body() {
        let probes = single_shape_probes(
            "    1..=8 =>",
            "    1..=9 =>",
            ProbeShapeKind::MatchArm,
            "1..=8 =>",
            "match n {\n    0 => 0,\n    1..=8 =>\n        \"many\",\n    _ => \"x\",\n}\n",
        );

        let arm = probes
            .iter()
            .find(|probe| probe.family == ProbeFamily::MatchArm);
        assert_eq!(
            arm.and_then(|probe| probe.before.as_deref()),
            Some("1..=9 => \"many\",")
        );
        // A trailing comment after the old head still leaves its body on
        // the next line, and the joined text drops the comment.
        let probes = single_shape_probes(
            "    1..=8 => // many",
            "    1..=9 => // many",
            ProbeShapeKind::MatchArm,
            "1..=8 =>",
            "match n {\n    0 => 0,\n    1..=8 => // many\n        \"many\",\n    _ => \"x\",\n}\n",
        );
        let arm = probes
            .iter()
            .find(|probe| probe.family == ProbeFamily::MatchArm);
        assert_eq!(
            arm.and_then(|probe| probe.before.as_deref()),
            Some("1..=9 => \"many\",")
        );
    }

    /// #5992 review: when the diff changes another arm of the same
    /// function, a changed pattern keeps its whole old line, so arm
    /// selection never reads the rest of the current `match` as the
    /// original one.
    #[test]
    fn a_changed_pattern_keeps_its_whole_old_line_when_another_arm_changed() {
        let path = PathBuf::from("src/lib.rs");
        let line = |line: usize, text: &str| ChangedLine {
            line,
            new_side_line: line,
            text: text.to_string(),
        };
        let function = FunctionFact {
            id: SymbolId("f".to_string()),
            name: "f".to_string(),
            file: path.clone(),
            start_line: 1,
            end_line: 7,
            body: String::new().into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    functions: vec![function],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        // Old `9 =>` / `1..=8 =>` become new `0 =>` / `1..=9 =>`.
        let both = ChangedFile {
            path: path.clone(),
            added_lines: vec![
                line(3, "        0 => \"zero\","),
                line(4, "        1..=9 => \"digit\","),
            ],
            removed_lines: vec![
                line(3, "        9 => \"digit\","),
                line(4, "        1..=8 => \"digit\","),
            ],
        };
        let line8 = "        1..=8 => \"digit\",";
        assert!(keeps_whole_old_arm(line8, "1..=9 =>", 4, &both, &index));
        // A guarded arm keeps its cut: arm selection never judges it.
        assert!(!keeps_whole_old_arm(
            "        x if x < 8 => \"digit\",",
            "x if x < 9 =>",
            4,
            &both,
            &index
        ));
        // One changed arm keeps its cut.
        let one = ChangedFile {
            path,
            added_lines: vec![line(4, "        1..=9 => \"digit\",")],
            removed_lines: vec![line(4, line8)],
        };
        assert!(!keeps_whole_old_arm(line8, "1..=9 =>", 4, &one, &index));
    }

    /// #7020: an edit inside a match arm's head cuts `before` to the old
    /// head (`x if x < 10 =>`), so the arm body does not read as deleted.
    #[test]
    fn match_arm_head_edit_cuts_before_to_the_old_head() {
        let probes = single_shape_probes(
            "x if x <= 10 => panic!(\"old\"),",
            "x if x < 10 => panic!(\"old\"),",
            ProbeShapeKind::MatchArm,
            "x if x <= 10 =>",
            "",
        );

        let arm = probes
            .iter()
            .find(|probe| probe.family == ProbeFamily::MatchArm);
        assert_eq!(
            arm.and_then(|probe| probe.before.as_deref()),
            Some("x if x < 10 =>"),
            "{probes:?}"
        );
    }

    /// #5312: the span cut is not predicate-only. A return shape narrower
    /// than its line (the trailing `;` is framing) takes the same span of
    /// the old line, so `before` reads against `after` like for like.
    #[test]
    fn return_value_before_is_cut_to_the_parser_shape_span() {
        let probes = single_shape_probes(
            "return Err(ParseError::InvalidData);",
            "return Err(ParseError::UnexpectedEof);",
            ProbeShapeKind::ReturnValue,
            "return Err(ParseError::InvalidData)",
            "",
        );

        assert_eq!(probes.len(), 1);
        let probe = &probes[0];
        assert_eq!(probe.family, ProbeFamily::ReturnValue);
        assert_eq!(
            probe.after.as_deref(),
            Some("return Err(ParseError::InvalidData)")
        );
        assert_eq!(
            probe.before.as_deref(),
            Some("return Err(ParseError::UnexpectedEof)")
        );
    }

    /// #5312: a call shape narrower than its line takes the same span of
    /// the old line, like every other non-arm canonical shape.
    #[test]
    fn call_deletion_before_is_cut_to_the_parser_shape_span() {
        let probes = single_shape_probes(
            "record_effect(rows);",
            "record_effect(&mut Vec::new());",
            ProbeShapeKind::CallDeletion,
            "record_effect(rows)",
            "fn format() {\nrecord_effect(rows);\n}\n",
        );

        assert_eq!(probes.len(), 1);
        let probe = &probes[0];
        assert_eq!(probe.family, ProbeFamily::CallDeletion);
        assert_eq!(probe.after.as_deref(), Some("record_effect(rows)"));
        assert_eq!(
            probe.before.as_deref(),
            Some("record_effect(&mut Vec::new())")
        );
    }

    /// #7037: a changed scrutinee is cut to the old scrutinee without the
    /// brace. #14722: no arm changed, so the header is not a match-arm probe;
    /// it reads as an unclassified change.
    #[test]
    fn match_scrutinee_edit_cuts_before_to_the_old_scrutinee() {
        let probes = single_shape_probes(
            "match kind.trim() {",
            "match kind {",
            ProbeShapeKind::MatchArm,
            "match kind.trim()",
            "",
        );

        assert!(
            probes
                .iter()
                .all(|probe| probe.family != ProbeFamily::MatchArm),
            "{probes:?}"
        );
        let header = probes
            .iter()
            .find(|probe| probe.family == ProbeFamily::StaticUnknown);
        assert_eq!(
            header.and_then(|probe| probe.before.as_deref()),
            Some("match kind"),
            "{probes:?}"
        );
    }

    /// #14722: a scrutinee edit whose changed comparison is its own shape is
    /// that predicate's finding; the header adds no second probe.
    #[test]
    fn a_scrutinee_predicate_edit_is_the_predicate_probe_alone() {
        let probes = shapes_probes(
            "match a >= b {",
            "match a > b {",
            &[
                (ProbeShapeKind::MatchArm, "match a >= b"),
                (ProbeShapeKind::Predicate, "a >= b"),
            ],
            "",
        );

        let families = probes
            .iter()
            .map(|probe| probe.family.clone())
            .collect::<Vec<_>>();
        assert_eq!(families, vec![ProbeFamily::Predicate], "{probes:?}");
    }

    /// #14722: a comparison that sits unchanged inside the scrutinee does
    /// not carry an edit elsewhere in it, so the header keeps the only
    /// probe; the unchanged comparison is no finding of its own.
    #[test]
    fn an_unchanged_comparison_in_the_scrutinee_does_not_carry_the_edit() {
        let probes = shapes_probes(
            "match bar(a >= b) {",
            "match foo(a >= b) {",
            &[
                (ProbeShapeKind::MatchArm, "match bar(a >= b)"),
                (ProbeShapeKind::Predicate, "a >= b"),
            ],
            "",
        );

        let families = probes
            .iter()
            .map(|probe| probe.family.clone())
            .collect::<Vec<_>>();
        assert_eq!(families, vec![ProbeFamily::StaticUnknown], "{probes:?}");
        assert_eq!(
            probes[0].before.as_deref(),
            Some("match foo(a >= b)"),
            "{probes:?}"
        );
    }

    /// #14722: a comparison outside the header whose text also appears
    /// inside it (in a string literal) is not the header's carrier: its text
    /// is not unique on the line, so it owns no cut of the edit.
    #[test]
    fn a_same_text_comparison_outside_the_header_does_not_carry_the_edit() {
        let probes = shapes_probes(
            "let marker = x > 0; match tag(\"x > 0\", after()) {",
            "let marker = x > 0; match tag(\"x > 0\", before()) {",
            &[
                (ProbeShapeKind::Predicate, "x > 0"),
                (ProbeShapeKind::MatchArm, "match tag(\"x > 0\", after())"),
            ],
            "",
        );

        let families = probes
            .iter()
            .map(|probe| probe.family.clone())
            .collect::<Vec<_>>();
        assert_eq!(families, vec![ProbeFamily::StaticUnknown], "{probes:?}");
        assert_eq!(
            probes[0].before.as_deref(),
            Some("match tag(\"x > 0\", before())"),
            "{probes:?}"
        );
    }

    /// #14722: a respelled integer inside the scrutinee (`Some(21)` to
    /// `Some(0x15)`) holds the whole edit but is dropped as no change of
    /// value, so it cannot license dropping the header too: the line keeps
    /// the header's unclassified probe.
    #[test]
    fn a_respelled_return_in_the_scrutinee_does_not_drop_the_header() {
        let probes = shapes_probes(
            "match pick(Some(0x15)) {",
            "match pick(Some(21)) {",
            &[
                (ProbeShapeKind::MatchArm, "match pick(Some(0x15))"),
                (ProbeShapeKind::ReturnValue, "Some(0x15)"),
            ],
            "",
        );

        let families = probes
            .iter()
            .map(|probe| probe.family.clone())
            .collect::<Vec<_>>();
        assert_eq!(families, vec![ProbeFamily::StaticUnknown], "{probes:?}");
        assert_eq!(
            probes[0].before.as_deref(),
            Some("match pick(Some(21))"),
            "{probes:?}"
        );
    }

    /// #14722: a return value whose cut ends where the edit starts
    /// (`f(Some(1), 2)` to `f(Some(1))`) owns a cut but is dropped as an
    /// unchanged return, so it cannot license dropping the header too.
    #[test]
    fn an_unchanged_return_beside_the_scrutinee_edit_does_not_drop_the_header() {
        let probes = shapes_probes(
            "match f(Some(1)) {",
            "match f(Some(1), 2) {",
            &[
                (ProbeShapeKind::MatchArm, "match f(Some(1))"),
                (ProbeShapeKind::ReturnValue, "Some(1)"),
            ],
            "",
        );

        let families = probes
            .iter()
            .map(|probe| probe.family.clone())
            .collect::<Vec<_>>();
        assert_eq!(families, vec![ProbeFamily::StaticUnknown], "{probes:?}");
    }

    /// #14722: a comparison that did change, beside a second edit in the
    /// same scrutinee (`(a >= b, c)` to `(a > b, d)`), owns no single cut
    /// but is not the old line's text, so it keeps its own finding beside
    /// the header's unclassified one.
    #[test]
    fn a_changed_comparison_beside_a_second_scrutinee_edit_is_kept() {
        let probes = shapes_probes(
            "match (a > b, d) {",
            "match (a >= b, c) {",
            &[
                (ProbeShapeKind::MatchArm, "match (a > b, d)"),
                (ProbeShapeKind::Predicate, "a > b"),
            ],
            "",
        );

        let mut families = probes
            .iter()
            .map(|probe| probe.family.as_str().to_string())
            .collect::<Vec<_>>();
        families.sort();
        assert_eq!(families, vec!["predicate", "static_unknown"], "{probes:?}");
    }

    /// #14722 review: a comparison whose text occurs in the old line only
    /// inside a longer identifier (`total > limit` in `subtotal > limit`)
    /// changed, so it keeps its own probe beside the unclassified header.
    #[test]
    fn a_comparison_found_only_inside_an_old_identifier_is_kept() {
        let probes = shapes_probes(
            "match (total > limit, true) {",
            "match (subtotal > limit, false) {",
            &[
                (ProbeShapeKind::MatchArm, "match (total > limit, true)"),
                (ProbeShapeKind::Predicate, "total > limit"),
            ],
            "",
        );

        let mut families = probes
            .iter()
            .map(|probe| probe.family.as_str().to_string())
            .collect::<Vec<_>>();
        families.sort();
        assert_eq!(families, vec!["predicate", "static_unknown"], "{probes:?}");
    }

    /// #14722 review: the old line holding the comparison's text only as
    /// part of a longer operand (`total > limit.max`, `x.total > limit`) does
    /// not make the comparison unchanged, so it keeps its own probe.
    #[test]
    fn a_comparison_found_only_inside_a_longer_old_operand_is_kept() {
        for removed in [
            "match (total > limit.max, false) {",
            "match (x.total > limit, false) {",
            "match (total > limit as u64, false) {",
            "match (total > limit | mask, false) {",
            "match (total > limit << 1, false) {",
            "match (total > limit!(x), false) {",
            "match (a | total > limit, false) {",
            "match (a >> total > limit, false) {",
        ] {
            let probes = shapes_probes(
                "match (total > limit, true) {",
                removed,
                &[
                    (ProbeShapeKind::MatchArm, "match (total > limit, true)"),
                    (ProbeShapeKind::Predicate, "total > limit"),
                ],
                "",
            );

            let mut families = probes
                .iter()
                .map(|probe| probe.family.as_str().to_string())
                .collect::<Vec<_>>();
            families.sort();
            assert_eq!(
                families,
                vec!["predicate", "static_unknown"],
                "{removed}: {probes:?}"
            );
        }
    }

    /// #14722 review: a `=>` inside a string literal in the scrutinee is not
    /// an arm, so the scrutinee-only header still reads as unclassified.
    #[test]
    fn a_string_arrow_in_the_scrutinee_does_not_keep_a_match_arm() {
        let probes = shapes_probes(
            "match text.find(\"=>\") {",
            "match text.rfind(\"=>\") {",
            &[(ProbeShapeKind::MatchArm, "match text.find(\"=>\")")],
            "",
        );

        let families = probes
            .iter()
            .map(|probe| probe.family.clone())
            .collect::<Vec<_>>();
        assert_eq!(families, vec![ProbeFamily::StaticUnknown], "{probes:?}");
    }

    /// #14722: an arm edit on a line that also holds the header reaches past
    /// the scrutinee, so the header stays a match-arm probe and is never
    /// read as an unclassified scrutinee edit.
    #[test]
    fn an_arm_edit_beside_an_unchanged_header_stays_a_match_arm() {
        let probes = shapes_probes(
            "match kind { 0 => 2, _ => 9 }",
            "match kind { 0 => 1, _ => 9 }",
            &[
                (ProbeShapeKind::MatchArm, "match kind"),
                (ProbeShapeKind::MatchArm, "0 =>"),
            ],
            "",
        );

        assert!(
            probes
                .iter()
                .all(|probe| probe.family != ProbeFamily::StaticUnknown),
            "{probes:?}"
        );
        // The edit reaches past the scrutinee, so the header keeps its
        // match-arm probe over the whole old line.
        assert!(
            probes.iter().any(|probe| {
                probe.family == ProbeFamily::MatchArm
                    && probe.before.as_deref() == Some("match kind { 0 => 1, _ => 9 }")
            }),
            "{probes:?}"
        );
    }

    /// #7020: a body edit falls outside the head shape, so `before` keeps
    /// the whole old arm that `tuple_match` parses for its old result.
    #[test]
    fn match_arm_body_edit_keeps_the_whole_old_arm() {
        let probes = single_shape_probes(
            "(true, false) => \"new\",",
            "(true, false) => \"old\",",
            ProbeShapeKind::MatchArm,
            "(true, false) =>",
            "",
        );

        let arm = probes
            .iter()
            .find(|probe| probe.family == ProbeFamily::MatchArm);
        assert_eq!(
            arm.and_then(|probe| probe.before.as_deref()),
            Some("(true, false) => \"old\","),
            "{probes:?}"
        );
    }

    /// #7074: an arm-head edit leaves the arm's return value untouched, so
    /// the line carries only the arm probe, not a return-value probe that
    /// would ask for a discriminator of a value that never changed.
    #[test]
    fn arm_head_edit_drops_the_unchanged_return_value() {
        let probes = shapes_probes(
            "\"warning\" | \"warn\" => Ok(Level::Warn),",
            "\"warn\" => Ok(Level::Warn),",
            &[
                (ProbeShapeKind::MatchArm, "\"warning\" | \"warn\" =>"),
                (ProbeShapeKind::ReturnValue, "Ok(Level::Warn)"),
            ],
            "",
        );

        let families = probes
            .iter()
            .map(|probe| probe.family.clone())
            .collect::<Vec<_>>();
        assert!(families.contains(&ProbeFamily::MatchArm), "{probes:?}");
        assert!(!families.contains(&ProbeFamily::ReturnValue), "{probes:?}");
    }

    /// #7074 control: a body edit changes the return value itself, so its
    /// probe stays.
    #[test]
    fn arm_body_edit_keeps_the_changed_return_value() {
        let probes = shapes_probes(
            "\"warn\" => Ok(Level::Error),",
            "\"warn\" => Ok(Level::Warn),",
            &[
                (ProbeShapeKind::MatchArm, "\"warn\" =>"),
                (ProbeShapeKind::ReturnValue, "Ok(Level::Error)"),
            ],
            "",
        );

        assert!(
            probes
                .iter()
                .any(|probe| probe.family == ProbeFamily::ReturnValue),
            "{probes:?}"
        );
    }

    /// #7074 control: when no other shape on the line holds the edit, the
    /// return value is kept so the line still has a probe, even though the
    /// edit (`warn()` to `log()`) lies outside it.
    #[test]
    fn unchanged_return_value_stays_when_no_other_shape_holds_the_edit() {
        let probes = shapes_probes(
            "log(); return Ok(Level::Warn);",
            "warn(); return Ok(Level::Warn);",
            &[(ProbeShapeKind::ReturnValue, "Ok(Level::Warn)")],
            "",
        );

        assert!(
            probes
                .iter()
                .any(|probe| probe.family == ProbeFamily::ReturnValue),
            "{probes:?}"
        );
    }

    /// #7074 control: a return value that contains the shape holding the
    /// edit changed with it, so it stays.
    #[test]
    fn a_return_value_containing_the_edit_stays() {
        let probes = shapes_probes(
            "Ok(if a >= b { 1 } else { 2 })",
            "Ok(if a > b { 1 } else { 2 })",
            &[
                (ProbeShapeKind::Predicate, "a >= b"),
                (
                    ProbeShapeKind::ReturnValue,
                    "Ok(if a >= b { 1 } else { 2 })",
                ),
            ],
            "",
        );

        let families = probes
            .iter()
            .map(|probe| probe.family.clone())
            .collect::<Vec<_>>();
        assert!(families.contains(&ProbeFamily::Predicate), "{probes:?}");
        assert!(families.contains(&ProbeFamily::ReturnValue), "{probes:?}");
    }

    /// A respelled integer literal in an arm's value holds the same value, so
    /// the line keeps the arm probe and drops the return-value probe that
    /// would ask for a discriminator of a value that never changed.
    #[test]
    fn a_respelled_arm_value_drops_the_return_value_probe() {
        let probes = shapes_probes(
            "\"ftp\" => Some(0x15),",
            "\"ftp\" => Some(21),",
            &[
                (ProbeShapeKind::MatchArm, "\"ftp\" =>"),
                (ProbeShapeKind::ReturnValue, "Some(0x15)"),
            ],
            "",
        );

        let families = probes
            .iter()
            .map(|probe| probe.family.clone())
            .collect::<Vec<_>>();
        assert!(families.contains(&ProbeFamily::MatchArm), "{probes:?}");
        assert!(!families.contains(&ProbeFamily::ReturnValue), "{probes:?}");
    }

    /// Controls: a different value, a respelling that is not an equal integer
    /// literal, and a respelled value with no other shape on the line all keep
    /// the return-value probe.
    #[test]
    fn a_changed_or_unreadable_arm_value_keeps_the_return_value_probe() {
        for (after, before, value) in [
            (
                "\"ftp\" => Some(0x16),",
                "\"ftp\" => Some(21),",
                "Some(0x16)",
            ),
            (
                "\"ftp\" => Some(21u8),",
                "\"ftp\" => Some(21),",
                "Some(21u8)",
            ),
            (
                "\"ftp\" => Some(1.5e0),",
                "\"ftp\" => Some(1.5),",
                "Some(1.5e0)",
            ),
            ("\"ftp\" => \"0x15\",", "\"ftp\" => \"21\",", "\"0x15\""),
        ] {
            let probes = shapes_probes(
                after,
                before,
                &[
                    (ProbeShapeKind::MatchArm, "\"ftp\" =>"),
                    (ProbeShapeKind::ReturnValue, value),
                ],
                "",
            );
            assert!(
                probes
                    .iter()
                    .any(|probe| probe.family == ProbeFamily::ReturnValue),
                "{after}: {probes:?}"
            );
        }
        let alone = shapes_probes(
            "Some(0x15)",
            "Some(21)",
            &[(ProbeShapeKind::ReturnValue, "Some(0x15)")],
            "",
        );
        assert!(
            alone
                .iter()
                .any(|probe| probe.family == ProbeFamily::ReturnValue),
            "{alone:?}"
        );
    }

    #[test]
    fn integer_respelling_compares_values_and_nothing_else() {
        assert!(is_integer_respelling("Some(0x15)", "Some(21)"));
        assert!(is_integer_respelling("n + 1_000", "n + 1000"));
        assert!(is_integer_respelling("x = 0b101u8;", "x = 5u8;"));
        assert!(is_integer_respelling("-0o17", "-15"));
        assert!(!is_integer_respelling("Some(21)", "Some(21)"));
        assert!(!is_integer_respelling("Some(0x16)", "Some(21)"));
        // A suffix, a float, a tuple index and a longer token are not integers.
        assert!(!is_integer_respelling("5u16", "5u8"));
        assert!(!is_integer_respelling("1e3", "1000"));
        assert!(!is_integer_respelling("x.0x1", "x.1"));
        assert!(!is_integer_respelling("v0x15", "v21"));
        assert!(!is_integer_respelling("na\u{ef}ve0x1", "na\u{ef}ve1"));
        // Text that can observe its spelling is never a respelling.
        assert!(!is_integer_respelling("f(\"a\", 0x15)", "f(\"a\", 21)"));
        assert!(!is_integer_respelling("stringify!(0x15)", "stringify!(21)"));
        assert!(!is_integer_respelling("'a' as u8 + 0x15", "'a' as u8 + 21"));
    }

    /// A guard-only edit is the guard's predicate finding: the arm head adds
    /// a selection question arm selection cannot answer through a guard,
    /// and the old line is not probed again as deleted behavior
    /// (grid-match-guard).
    #[test]
    fn guard_only_edit_keeps_only_the_guard_predicate() {
        let probes = shapes_probes(
            "n if 0 > n => -1,",
            "n if n < 0 => -1,",
            &[
                (ProbeShapeKind::MatchArm, "n if 0 > n =>"),
                (ProbeShapeKind::Predicate, "0 > n"),
            ],
            "",
        );

        let families = probes
            .iter()
            .map(|probe| probe.family.clone())
            .collect::<Vec<_>>();
        assert_eq!(families, vec![ProbeFamily::Predicate], "{probes:?}");
        assert_eq!(probes[0].before.as_deref(), Some("n < 0"), "{probes:?}");
    }

    /// Control: an edit that also renames the arm's binding reaches past the
    /// guard predicate, so the arm head keeps its probe.
    #[test]
    fn a_pattern_and_guard_edit_keeps_the_arm_head() {
        let probes = shapes_probes(
            "m if 0 > m => -1,",
            "n if n < 0 => -1,",
            &[
                (ProbeShapeKind::MatchArm, "m if 0 > m =>"),
                (ProbeShapeKind::Predicate, "0 > m"),
            ],
            "",
        );

        assert!(
            probes
                .iter()
                .any(|probe| probe.family == ProbeFamily::MatchArm),
            "{probes:?}"
        );
    }

    /// Control: a predicate edit in the arm body is not a guard edit, so the
    /// arm head stays.
    #[test]
    fn a_body_predicate_edit_keeps_the_arm_head() {
        let probes = shapes_probes(
            "Some(v) => v >= 4,",
            "Some(v) => v > 4,",
            &[
                (ProbeShapeKind::MatchArm, "Some(v) =>"),
                (ProbeShapeKind::Predicate, "v >= 4"),
            ],
            "",
        );

        assert!(
            probes
                .iter()
                .any(|probe| probe.family == ProbeFamily::MatchArm
                    && probe.after.as_deref() == Some("Some(v) =>")),
            "{probes:?}"
        );
    }

    #[test]
    fn match_arm_head_edit_on_a_two_arrow_line_keeps_the_whole_old_line() {
        for (added, removed, shape) in [
            (
                "\"a\" => 1, \"b\" | \"d\" => 2,",
                "\"a\" => 1, \"b\" | \"c\" => 2,",
                "\"b\" | \"d\" =>",
            ),
            (
                "\"b\" | \"d\" => match n { 0 => 3, _ => 2 },",
                "\"b\" | \"c\" => match n { 0 => 3, _ => 2 },",
                "\"b\" | \"d\" =>",
            ),
        ] {
            let probes = single_shape_probes(added, removed, ProbeShapeKind::MatchArm, shape, "");
            let arm = probes
                .iter()
                .find(|probe| probe.family == ProbeFamily::MatchArm);
            assert_eq!(
                arm.and_then(|probe| probe.before.as_deref()),
                Some(removed),
                "{probes:?}"
            );
        }
    }

    #[test]
    fn same_connectives_reads_operators_not_empty_closures() {
        // An edit inside one operand keeps the chain.
        assert!(same_connectives("a > 0 && b < 1", "a > 0 && b <= 1"));
        // A dropped or added operand changes it (#7898).
        assert!(!same_connectives("b < 1", "a > 0 && b <= 1"));
        assert!(!same_connectives("a > 0 || b < 1", "b <= 1"));
        assert!(!same_connectives("a || b && c", "a && b || c"));
        // `||` that opens an empty closure is not an operator.
        assert!(same_connectives(
            "x.unwrap_or_else(|| 0) > 1",
            "x.unwrap_or_else(|| 0) >= 1"
        ));
        assert!(!same_connectives(
            "n > 1",
            "n.map_or_else(|| 0, f) >= 1 && ok"
        ));
        assert!(same_connectives("f(|| 1) && g", "f(|| 2) && g"));
        assert!(same_connectives("move || 1", "return || 2"));
        assert!(same_connectives("x => || 1", "x => || 2"));
        assert!(same_connectives("Foo { f: || 1 }", "Foo { f: || 2 }"));
        assert!(same_connectives("remove || a", "remove || b"));
        // A name that merely ends in `move` or `return` is an operand.
        assert!(!same_connectives("100 < p", "should_remove || 100 <= p"));
        assert!(!same_connectives("100 < p", "early_return || 100 <= p"));
        assert!(!same_connectives("100 < p", "café_move || 100 <= p"));
        assert!(!same_connectives("100 < p", "r#move || 100 <= p"));
        assert!(!same_connectives("100 < p", "r#return || 100 <= p"));
        // A literal left of `||` is an operand, not a closure opener.
        assert!(!same_connectives(
            "100 < p",
            "name == \"admin\" || 100 <= p"
        ));
        assert!(!same_connectives("100 < p", "c == 'x' || 100 <= p"));
        assert!(!same_connectives("100 < p", "flag == '(' || 100 <= p"));
        assert!(same_connectives("f(\"a\", || 1)", "f(\"b\", || 2)"));
        // A comment before `||` changes neither reading.
        assert!(!same_connectives("x || y", "f(/*c*/ || 1)"));
        assert!(!same_connectives("100 < p", "a // note:\n || 100 <= p"));
        // A line comment ending in a quote is not a literal.
        assert!(same_connectives("f( // \"x\"\n || 1)", "f( // ok\n || 2)"));
        assert!(same_connectives("f( // r#\n || 1)", "f( // ok\n || 2)"));
        // A comment beside the literal does not hide it.
        assert!(!same_connectives(
            "a == \"x\" /* c */",
            "a == \"x\" /* c */ || b"
        ));
        assert!(!same_connectives(
            "a == 'x' /* c */",
            "a == 'x' /* c */ || b"
        ));
        assert!(!same_connectives(
            "a == /* c */ \"y\"",
            "a == /* c */ \"y\" || b"
        ));
        assert!(!same_connectives(
            "a == \"x\" // c\n",
            "a == \"x\" // c\n || b"
        ));
        assert!(!same_connectives("a == r#\"x\"#", "a == r#\"x\"# || b"));
        assert!(same_connectives(
            "f(\"a\" /*c*/, || 1)",
            "f(\"b\" /*c*/, || 2)"
        ));
        // Operators in strings or comments are masked.
        assert!(same_connectives("s == \"a && b\"", "s != \"a && b\""));
    }

    #[test]
    fn removed_span_of_shape_cuts_only_when_the_edit_is_inside_the_shape() {
        assert_eq!(
            removed_span_of_shape("if a >= b {", "a >= b", "if a > b {").as_deref(),
            Some("a > b")
        );
        // The edit is the shape's whole tail, including the line's end.
        assert_eq!(
            removed_span_of_shape("x if x <= 10 =>", "x <= 10", "x if x < 10 =>").as_deref(),
            Some("x < 10")
        );
        // Multibyte text around the edit keeps byte offsets on char boundaries.
        assert_eq!(
            removed_span_of_shape("if é >= ü {", "é >= ü", "if é > ü {").as_deref(),
            Some("é > ü")
        );
        // A shape that ends its line is anchored by a common suffix inside it…
        assert_eq!(
            removed_span_of_shape("return a >= b", "a >= b", "return a > b").as_deref(),
            Some("a > b")
        );
        // …and without one the old tail cannot be told apart from the shape.
        assert_eq!(
            removed_span_of_shape("if a != b", "a != b", "if a == b {"),
            None
        );
        // An edit outside the shape has no faithful cut.
        assert_eq!(
            removed_span_of_shape("if a >= b {", "a >= b", "while a > b {"),
            None
        );
        assert_eq!(
            removed_span_of_shape("if a >= b {", "a >= b", "if a >= b { x"),
            None
        );
        // A shape that is not on the added line.
        assert_eq!(
            removed_span_of_shape("if a >= b {", "c < d", "if a > b {"),
            None
        );
        // Identical lines: nothing changed inside the shape.
        assert_eq!(
            removed_span_of_shape("if a >= b {", "a >= b", "if a >= b {"),
            None
        );
        // A repeated shape text cannot say which occurrence the parser
        // chose: an unchanged decoy before a changed predicate, and a changed
        // decoy before an unchanged predicate, both keep the whole old line.
        assert_eq!(
            removed_span_of_shape(
                "let d = \"a >= b\"; if a >= b {",
                "a >= b",
                "let d = \"a >= b\"; if a > b {"
            ),
            None
        );
        assert_eq!(
            removed_span_of_shape(
                "let d = \"a >= b\"; if a >= b {",
                "a >= b",
                "let d = \"a > b\"; if a >= b {"
            ),
            None
        );
    }

    fn require_find(source: &str, needle: &str, label: &str) -> Result<usize, String> {
        source
            .find(needle)
            .ok_or_else(|| format!("{label} {needle:?} missing from {source:?}"))
    }

    fn require_second(source: &str, needle: &str) -> Result<(usize, usize), String> {
        let first = require_find(source, needle, "first")?;
        let rest = source
            .get(first.saturating_add(1)..)
            .ok_or_else(|| format!("slice after first {needle:?} is not a scalar boundary"))?;
        let second = rest
            .find(needle)
            .map(|offset| first.saturating_add(1).saturating_add(offset))
            .ok_or_else(|| format!("second {needle:?} missing from {source:?}"))?;
        Ok((first, second))
    }

    fn predicate_shape(
        start_byte: usize,
        text: &str,
    ) -> super::super::classify::ParserProbeShape<'_> {
        super::super::classify::ParserProbeShape {
            family: ProbeFamily::Predicate,
            start_line: 2,
            start_byte,
            text,
            standalone_call: false,
            unsafe_boundary: None,
            unsafe_interior: false,
            removed_arm: None,
        }
    }

    #[test]
    fn canonical_parser_span_skips_string_decoy_on_the_same_line() -> Result<(), String> {
        const PREDICATE: &str = "montant_é > discount_threshold";
        let path = PathBuf::from("src/lib.rs");
        let source = concat!(
            "pub fn price(montant_é: i32, discount_threshold: i32) -> bool {\n",
            "    let decoy = \"montant_é > discount_threshold\"; if montant_é > discount_threshold { false } else { true }\n",
            "}\n",
        );
        let (decoy, producer) = require_second(source, PREDICATE)?;
        if decoy >= producer {
            return Err(format!("decoy {decoy} is not before producer {producer}"));
        }
        let line = source
            .lines()
            .nth(1)
            .ok_or_else(|| "missing predicate line".to_string())?
            .to_string();
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line: 2,
                new_side_line: 2,
                text: line,
            }],
            removed_lines: vec![ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "    let decoy = \"montant_é > discount_threshold\"; if montant_é > discount_threshold { true } else { false }".to_string(),
            }],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: source.into(),
                    functions: vec![FunctionFact {
                        id: SymbolId("price".to_string()),
                        name: "price".to_string(),
                        file: path.clone(),
                        start_line: 1,
                        end_line: 3,
                        body: source.into(),
                        calls: crate::analysis::facts::SharedFactSlice::empty(),
                        returns: vec![],
                        literals: crate::analysis::facts::SharedFactSlice::empty(),
                        source_role: FunctionSourceRole::Production,
                        attrs: crate::analysis::facts::SharedFactSlice::empty(),
                        impl_attrs: Vec::new(),
                        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                        impl_context: Default::default(),
                        item: Default::default(),
                    }],
                    probe_shapes: vec![ProbeShapeFact {
                        start_line: 2,
                        end_line: 2,
                        start_byte: crate::analysis::facts::probe_shape_position(producer),
                        end_byte: crate::analysis::facts::probe_shape_position(
                            producer + PREDICATE.len(),
                        ),
                        kind: ProbeShapeKind::Predicate,
                        text: PREDICATE.into(),
                        value_consumed: false,
                        source_lines: None,
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        let seeded = probes_for_file_with_relations(Path::new("workspace"), &changed, &index, &[]);
        let predicate = seeded
            .iter()
            .find(|item| item.probe.family == ProbeFamily::Predicate)
            .ok_or_else(|| "predicate probe missing".to_string())?;
        assert_eq!(
            predicate.parser_span,
            Some(crate::analysis::diagnostic_origin::ParserByteSpan {
                start_byte: producer,
            })
        );
        assert_ne!(
            predicate.parser_span.map(|span| span.start_byte),
            Some(decoy)
        );
        assert_eq!(predicate.probe.expression, PREDICATE);
        Ok(())
    }

    #[test]
    fn parser_span_is_dropped_when_canonical_text_differs_from_shape() {
        let shape = predicate_shape(12, "montant_é > discount_threshold");
        assert_eq!(
            parser_span_for_canonical_shape("let _ = montant_é > discount_threshold;", &shape),
            None
        );
        assert_eq!(
            parser_span_for_canonical_shape(shape.text, &shape),
            Some(ParserByteSpan { start_byte: 12 })
        );
    }

    #[test]
    fn parser_span_is_dropped_for_multiline_shape_text() {
        let shape = predicate_shape(0, "montant_é >\ndiscount_threshold");
        assert_eq!(parser_span_for_canonical_shape(shape.text, &shape), None);
    }

    #[test]
    fn probes_for_file_emits_multiline_parser_shape_once() -> Result<(), String> {
        let path = PathBuf::from("src/gate_watchdog.rs");
        let expression = "watchdog_reason(\n    \"run-missing\",\n    receipt,\n)";
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![
                ChangedLine {
                    line: 10,
                    new_side_line: 10,
                    text: "watchdog_reason(".to_string(),
                },
                ChangedLine {
                    line: 11,
                    new_side_line: 11,
                    text: "\"run-missing\",".to_string(),
                },
                ChangedLine {
                    line: 12,
                    new_side_line: 12,
                    text: "receipt,".to_string(),
                },
                ChangedLine {
                    line: 13,
                    new_side_line: 13,
                    text: ")".to_string(),
                },
            ],
            removed_lines: vec![],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: format!("{expression};").into(),
                    functions: vec![FunctionFact {
                        id: SymbolId("gate_watchdog::classify".to_string()),
                        name: "classify".to_string(),
                        file: path.clone(),
                        start_line: 1,
                        end_line: 20,
                        body: expression.into(),
                        calls: crate::analysis::facts::SharedFactSlice::empty(),
                        returns: vec![],
                        literals: crate::analysis::facts::SharedFactSlice::empty(),
                        source_role: FunctionSourceRole::Production,
                        attrs: crate::analysis::facts::SharedFactSlice::empty(),
                        impl_attrs: Vec::new(),
                        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                        item: Default::default(),
                        impl_context: Default::default(),
                    }],
                    probe_shapes: vec![ProbeShapeFact {
                        start_line: 10,
                        end_line: 13,
                        start_byte: 0,
                        end_byte: crate::analysis::facts::probe_shape_position(expression.len()),
                        kind: ProbeShapeKind::CallDeletion,
                        text: expression.into(),
                        value_consumed: false,
                        source_lines: None,
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        if probes.len() != 1 {
            return Err(format!(
                "expected one semantic probe for multiline call, got {probes:?}"
            ));
        }
        let Some(probe) = probes.first() else {
            return Err("missing semantic probe".to_string());
        };
        if probe.expression != expression || probe.location.line != 10 {
            return Err(format!("unexpected semantic probe: {probe:?}"));
        }
        Ok(())
    }

    #[test]
    fn probes_for_file_does_not_borrow_unchanged_outer_shape() -> Result<(), String> {
        let path = PathBuf::from("src/hir.rs");
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line: 12,
                new_side_line: 12,
                text: "storage,".to_string(),
            }],
            removed_lines: vec![],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path,
                    probe_shapes: vec![ProbeShapeFact {
                        start_line: 10,
                        end_line: 13,
                        start_byte: 100,
                        end_byte: 133,
                        kind: ProbeShapeKind::ReturnValue,
                        text: "HirLet {\n    name,\n    storage,\n}".into(),
                        value_consumed: false,
                        source_lines: None,
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let Some(probe) = probes.first() else {
            return Err("expected physical-line fallback probe".to_string());
        };
        if probe.expression != "storage," || probe.family != ProbeFamily::ReturnValue {
            return Err(format!(
                "isolated field edit borrowed unchanged outer shape: {probe:?}"
            ));
        }
        Ok(())
    }

    /// R3 (OSS replay, tokio-rs/bytes 7930d93): the emitted probes, not only
    /// the lexical classifier, keep a macro-argument arrow out of
    /// `match_arm` on both diff sides, while real arms and `macro_rules!`
    /// rule arms keep it.
    #[test]
    fn probes_for_file_keeps_macro_argument_arrows_out_of_match_arm() -> Result<(), String> {
        let path = PathBuf::from("src/buf_impl.rs");
        let line = |number: usize, text: &str| ChangedLine {
            line: number,
            new_side_line: number,
            text: text.to_string(),
        };
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![
                line(20, "Some(v) => v + 1,"),
                line(30, "buf_try_get_impl!(le => self, i64, 8);"),
            ],
            removed_lines: vec![
                line(40, "buf_try_get_impl!(be => self, i64, 8);"),
                line(50, "macro_rules! choose { ($v:expr) => { $v } }"),
            ],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path,
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let families_at = |number: usize| -> Vec<ProbeFamily> {
            probes
                .iter()
                .filter(|probe| probe.location.line == number)
                .map(|probe| probe.family.clone())
                .collect()
        };
        for number in [30, 40] {
            let families = families_at(number);
            if families.is_empty() || families.contains(&ProbeFamily::MatchArm) {
                return Err(format!(
                    "macro call on line {number} must probe without match_arm: {families:?}"
                ));
            }
        }
        for number in [20, 50] {
            let families = families_at(number);
            if !families.contains(&ProbeFamily::MatchArm) {
                return Err(format!(
                    "arm on line {number} must keep match_arm: {families:?}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn probes_for_file_preserves_wildcard_discard_head() -> Result<(), String> {
        for changed_text in [
            "let _ = compute_fee(amount * 9);",
            "let _ : u32 = compute_fee(amount * 9);",
            "let _= compute_fee(amount * 9);",
        ] {
            let path = PathBuf::from("src/lib.rs");
            let changed = ChangedFile {
                path: path.clone(),
                added_lines: vec![ChangedLine {
                    line: 4,
                    new_side_line: 4,
                    text: changed_text.to_string(),
                }],
                removed_lines: vec![],
            };
            let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                files: BTreeMap::from([(
                    path.clone(),
                    FileFacts {
                        path,
                        probe_shapes: vec![ProbeShapeFact {
                            start_line: 4,
                            end_line: 4,
                            start_byte: 40,
                            end_byte: 63,
                            kind: ProbeShapeKind::SideEffect,
                            text: "compute_fee(amount * 9)".into(),
                            value_consumed: false,
                            source_lines: None,
                        }],
                        ..FileFacts::default()
                    },
                )]),
                ..Default::default()
            });

            let probes = probes_for_file(Path::new("workspace"), &changed, &index);
            let Some(probe) = probes.first() else {
                return Err("expected wildcard-discard call probe".to_string());
            };
            if probe.expression != changed_text {
                return Err(format!("wildcard discard context was erased: {probe:?}"));
            }
            let sinks = crate::analysis::classify::local_flow_sinks(probe, None);
            if !sinks
                .first()
                .is_some_and(|sink| sink.kind == crate::domain::FlowSinkKind::Unknown)
            {
                return Err(format!(
                    "wildcard discard did not produce an unknown sink: {probe:?}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn probes_for_file_skips_lines_owned_by_test_functions() {
        let path = PathBuf::from("src/config.rs");
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "let config = toml::from_str(text)?;".to_string(),
            }],
            removed_lines: vec![],
        };
        let index_with = |source_role: FunctionSourceRole| {
            RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
                files: BTreeMap::from([(
                    path.clone(),
                    FileFacts {
                        path: path.clone(),
                        functions: vec![FunctionFact {
                            id: SymbolId("config::tests::parses".to_string()),
                            name: "parses".to_string(),
                            file: path.clone(),
                            start_line: 1,
                            end_line: 5,
                            body: "fn parses() { let config = toml::from_str(text)?; }".into(),
                            calls: crate::analysis::facts::SharedFactSlice::empty(),
                            returns: vec![],
                            literals: crate::analysis::facts::SharedFactSlice::empty(),
                            source_role,
                            attrs: crate::analysis::facts::SharedFactSlice::empty(),
                            impl_attrs: Vec::new(),
                            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                            item: Default::default(),
                            impl_context: Default::default(),
                        }],
                        ..FileFacts::default()
                    },
                )]),
                ..Default::default()
            })
        };

        // Control: a production owner still probes the error path.
        let production = probes_for_file(
            Path::new("workspace"),
            &changed,
            &index_with(FunctionSourceRole::Production),
        );
        assert!(
            !production.is_empty(),
            "a non-test error path should still generate a probe"
        );

        // #1055: the same line owned by a `#[test]` function generates nothing —
        // the test is the instrument, not the surface under test.
        let in_test = probes_for_file(
            Path::new("workspace"),
            &changed,
            &index_with(FunctionSourceRole::TestAttribute),
        );
        assert!(
            in_test.is_empty(),
            "a line owned by a test function must not generate probes, got {in_test:?}"
        );
    }

    #[test]
    fn ownerless_fields_consume_only_resolved_test_context() -> Result<(), String> {
        let test_path = PathBuf::from("src/support.rs");
        let production_path = PathBuf::from("src/model.rs");
        let changed = |path: PathBuf| ChangedFile {
            path,
            added_lines: vec![ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "    allowed: usize,".to_string(),
            }],
            removed_lines: vec![],
        };
        let test_provenance = SourceRoleProvenance {
            edges: vec![SourceRoleProvenanceEdge {
                kind: SourceRoleProvenanceEdgeKind::Module,
                parent: PathBuf::from("src/lib.rs"),
                child: test_path.clone(),
                declaration: "mod support;".to_string(),
                line: 2,
                requires_test: true,
            }],
            earliest_unresolved_reason: None,
            ..Default::default()
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([
                (
                    test_path.clone(),
                    FileFacts {
                        path: test_path.clone(),
                        role_provenance: test_provenance,
                        ..FileFacts::default()
                    },
                ),
                (production_path.clone(), FileFacts::default()),
            ]),
            ..Default::default()
        });

        let test_probes = probes_for_file(Path::new("workspace"), &changed(test_path), &index);
        if !test_probes.is_empty() {
            return Err(format!("resolved test field emitted {test_probes:?}"));
        }
        let production_probes =
            probes_for_file(Path::new("workspace"), &changed(production_path), &index);
        if production_probes.len() != 1
            || production_probes.first().map(|probe| &probe.family)
                != Some(&ProbeFamily::FieldConstruction)
        {
            return Err(format!(
                "production field was hidden: {production_probes:?}"
            ));
        }

        for provenance in [
            SourceRoleProvenance::default(),
            SourceRoleProvenance {
                edges: vec![SourceRoleProvenanceEdge {
                    kind: SourceRoleProvenanceEdgeKind::Module,
                    parent: PathBuf::from("src/lib.rs"),
                    child: PathBuf::from("src/support.rs"),
                    declaration: "mod support;".to_string(),
                    line: 2,
                    requires_test: true,
                }],
                earliest_unresolved_reason: Some("rust_module_context_conflict".to_string()),
                ..Default::default()
            },
            SourceRoleProvenance {
                edges: vec![SourceRoleProvenanceEdge {
                    kind: SourceRoleProvenanceEdgeKind::Module,
                    parent: PathBuf::from("src/lib.rs"),
                    child: PathBuf::from("src/support.rs"),
                    declaration: "mod support;".to_string(),
                    line: 2,
                    requires_test: false,
                }],
                earliest_unresolved_reason: None,
                ..Default::default()
            },
        ] {
            let mut conservative_index = index.clone();
            let facts = conservative_index
                .file_data_mut(Path::new("src/support.rs"))
                .ok_or("fixture support file is missing")?;
            facts.role_provenance = provenance;
            let probes = probes_for_file(
                Path::new("workspace"),
                &changed(PathBuf::from("src/support.rs")),
                &conservative_index,
            );
            if probes.len() != 1 {
                return Err(format!(
                    "conservative context was incorrectly hidden: {probes:?}"
                ));
            }
        }
        Ok(())
    }

    /// #4216 row 5: a newly added function seeds probes only on lines that
    /// carry an expression. Brace-only and else-only lines emitted
    /// `static_unknown` probes that inflated the summary; the tail value
    /// `amount` is the else-branch return value and keeps its probe.
    #[test]
    fn probes_for_file_skips_brace_and_else_lines_of_new_function() {
        let lines = [
            (
                28,
                "pub fn loyalty_price(amount: u64, member_years: u32) -> u64 {",
            ),
            (29, "    if member_years >= 5 {"),
            (30, "        amount - amount * 5 / 100"),
            (31, "    } else {"),
            (32, "        amount"),
            (33, "    }"),
            (34, "}"),
        ];
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: lines
                .iter()
                .map(|(line, text)| ChangedLine {
                    line: *line,
                    new_side_line: *line,
                    text: (*text).to_string(),
                })
                .collect(),
            removed_lines: vec![],
        };

        let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
        let mut probe_lines = probes
            .iter()
            .map(|probe| probe.location.line)
            .collect::<Vec<_>>();
        probe_lines.dedup();

        assert_eq!(probe_lines, vec![28, 29, 30, 32], "probes: {probes:?}");
    }

    fn loyalty_index_and_change(removed_signature: bool) -> (RustIndex, ChangedFile) {
        let source = "pub fn loyalty_price(amount: u64, member_years: u32) -> u64 {\n    if member_years >= 5 {\n        amount - amount * 5 / 100\n    } else {\n        amount\n    }\n}\n";
        let path = PathBuf::from("src/lib.rs");
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
        );
        let added_lines = source
            .lines()
            .enumerate()
            .filter(|(offset, _)| !removed_signature || *offset == 0)
            .map(|(offset, text)| ChangedLine {
                line: offset + 1,
                new_side_line: offset + 1,
                text: text.to_string(),
            })
            .collect();
        let removed_lines = if removed_signature {
            vec![ChangedLine {
                line: 1,
                new_side_line: 1,
                text: "pub fn loyalty_price(amount: u64, member_years: u8) -> u64 {".to_string(),
            }]
        } else {
            Vec::new()
        };
        (
            index,
            ChangedFile {
                path,
                added_lines,
                removed_lines,
            },
        )
    }

    /// RC walk: the signature of a new function repeated its body findings as
    /// a `static_unknown` (later `no_static_path`) probe of its own; TS and
    /// Python skip the same line.
    #[test]
    fn probes_for_file_skips_signature_line_of_new_function_with_added_body() {
        let (index, changed) = loyalty_index_and_change(false);

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);

        assert!(
            probes.iter().any(|probe| probe.location.line == 2),
            "premise: the body predicate is probed: {probes:?}"
        );
        assert!(
            probes.iter().all(|probe| probe.location.line != 1),
            "{probes:?}"
        );
    }

    #[test]
    fn probes_for_file_keeps_changed_signature_line() {
        let (index, changed) = loyalty_index_and_change(true);

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);

        assert!(
            probes.iter().any(|probe| probe.location.line == 1),
            "{probes:?}"
        );
    }

    /// Review of #4428: git can pair the old signature with an unrelated
    /// inserted line, so a changed signature whose body also changed would
    /// read as a new function. A removed `fn` of the same name keeps it.
    #[test]
    fn probes_for_file_keeps_changed_signature_when_git_pairs_it_elsewhere() {
        let (index, mut changed) = loyalty_index_and_change(false);
        changed.removed_lines.push(ChangedLine {
            line: 1,
            new_side_line: 40,
            text: "pub fn loyalty_price(amount: u64) -> u64 {".to_string(),
        });

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);

        assert!(
            probes.iter().any(|probe| probe.location.line == 1),
            "{probes:?}"
        );
    }

    const WRAPPED_SIGNATURE: &str = "pub fn price(\n    amount: u64,\n    years: u32,\n) -> u64\nwhere\n    u64: Copy,\n{\n    if years >= 5 {\n        amount - 1\n    } else {\n        amount\n    }\n}\n";

    fn wrapped_signature_change(
        added: &[usize],
        removed: &[(usize, &str)],
    ) -> (RustIndex, ChangedFile) {
        let path = PathBuf::from("src/lib.rs");
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(
                path.clone(),
                WRAPPED_SIGNATURE.to_string(),
            ),
        );
        let lines = WRAPPED_SIGNATURE.lines().collect::<Vec<_>>();
        let added_lines = added
            .iter()
            .map(|&line| ChangedLine {
                line,
                new_side_line: line,
                text: lines[line - 1].to_string(),
            })
            .collect();
        let removed_lines = removed
            .iter()
            .map(|&(line, text)| ChangedLine {
                line,
                new_side_line: line,
                text: text.to_string(),
            })
            .collect();
        (
            index,
            ChangedFile {
                path,
                added_lines,
                removed_lines,
            },
        )
    }

    /// #8999: a new function whose signature wraps over several physical
    /// lines (params, return type, body-opening brace) seeds no probe on those
    /// lines, exactly like the one-line form; the `where` clause and its bound
    /// keep their declaration probes (bound contract) and the body its own.
    #[test]
    fn probes_for_file_skips_wrapped_signature_lines_of_new_function_but_keeps_bound() {
        let (index, changed) = wrapped_signature_change(&(1..=13).collect::<Vec<_>>(), &[]);

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);

        assert!(
            probes.iter().any(|probe| probe.location.line == 8),
            "premise: the body predicate is probed: {probes:?}"
        );
        let signature = probes
            .iter()
            .filter(|probe| probe.location.line <= 7)
            .map(|probe| (probe.location.line, probe.expression.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            signature,
            vec![(5, "where"), (6, "u64: Copy,")],
            "{probes:?}"
        );
    }

    /// #8999: two physical lines of one existing signature changing is one
    /// declaration change: one probe, kept on the first changed line.
    #[test]
    fn probes_for_file_groups_changed_wrapped_signature_lines_into_one_probe() -> Result<(), String>
    {
        // A parsed diff, so the removed lines carry the parser's real
        // coordinates and the positional old counterparts pair as in production.
        let diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,4 +1,4 @@\n pub fn price(\n-    amount: u32,\n-    years: u8,\n+    amount: u64,\n+    years: u32,\n ) -> u64\n where\n";
        let (index, _) = wrapped_signature_change(&[], &[]);
        let changed = crate::analysis::diff::parse_unified_diff(diff)
            .into_iter()
            .next()
            .ok_or_else(|| "diff fixture yields no changed file".to_string())?;
        assert_eq!(changed.added_lines.len(), 2);
        assert_eq!(changed.removed_lines.len(), 2);

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);

        let lines = probes
            .iter()
            .map(|probe| probe.location.line)
            .collect::<Vec<_>>();
        assert_eq!(lines, vec![2], "{probes:?}");
        // The retained probe carries every grouped line's new text and old
        // counterpart, so the second edited parameter keeps its evidence.
        let after = probes[0].after.as_deref().unwrap_or_default();
        let before = probes[0].before.as_deref().unwrap_or_default();
        assert!(
            after.contains("amount: u64,") && after.contains("years: u32,"),
            "{probes:?}"
        );
        assert!(
            before.contains("amount: u32,") && before.contains("years: u8,"),
            "{probes:?}"
        );
        Ok(())
    }

    fn all_added_probes(source: &str) -> Vec<Probe> {
        let path = PathBuf::from("src/lib.rs");
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
        );
        let added_lines = source
            .lines()
            .enumerate()
            .map(|(offset, text)| ChangedLine {
                line: offset + 1,
                new_side_line: offset + 1,
                text: text.to_string(),
            })
            .collect();
        let changed = ChangedFile {
            path,
            added_lines,
            removed_lines: Vec::new(),
        };
        probes_for_file(Path::new("workspace"), &changed, &index)
    }

    /// #8999 review: a bound that shares a line with parameters or the body
    /// opener is not grouped away from a new wrapped function.
    #[test]
    fn probes_for_file_keeps_bound_sharing_a_header_line_in_new_wrapped_function() {
        let generic = all_added_probes("fn f<T: Clone>(\n    a: T,\n) -> T {\n    a.clone()\n}\n");
        assert!(
            generic.iter().any(|probe| probe.location.line == 1),
            "inline generic bound lost: {generic:?}"
        );
        let opener =
            all_added_probes("fn f<T>(\n    a: T,\n) -> T\nwhere T: Clone {\n    a.clone()\n}\n");
        assert!(
            opener.iter().any(|probe| probe.location.line == 4),
            "where bound sharing the body opener lost: {opener:?}"
        );
        // Control: the plain parameter and return lines are still grouped away.
        assert!(
            generic.iter().all(|probe| probe.location.line != 2),
            "{generic:?}"
        );
    }

    /// #8999 negative: grouping stops at the signature. A changed body line
    /// of the same function keeps its own probe beside the changed signature
    /// line's probe.
    #[test]
    fn probes_for_file_keeps_body_probe_beside_changed_wrapped_signature() {
        let (index, changed) =
            wrapped_signature_change(&[3, 8], &[(3, "    years: u8,"), (8, "    if years > 5 {")]);

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);

        let mut lines = probes
            .iter()
            .map(|probe| probe.location.line)
            .collect::<Vec<_>>();
        lines.sort_unstable();
        lines.dedup();
        assert_eq!(lines, vec![3, 8], "{probes:?}");
    }

    /// #8999 review: the grouping skip needs the `fn` line itself to be an
    /// added line. A parameter inserted into an existing wrapped signature
    /// is a changed signature, not part of a new function, and keeps its probe.
    #[test]
    fn probes_for_file_keeps_parameter_inserted_into_existing_wrapped_signature() {
        let (index, changed) = wrapped_signature_change(&[3], &[]);

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);

        let lines = probes
            .iter()
            .map(|probe| probe.location.line)
            .collect::<Vec<_>>();
        assert_eq!(lines, vec![3], "{probes:?}");
    }

    /// #8999 review: grouping reads an emitted probe, never assumes one. A
    /// carrier line that was dropped (a block-comment line inside the header)
    /// leaves the next changed line to keep its own probe.
    #[test]
    fn probes_for_file_keeps_probe_when_earlier_signature_line_emitted_none() {
        let source = "pub fn price(\n    /* a */\n    amount: u32,\n) -> u64 {\n    amount\n}\n";
        let path = PathBuf::from("src/lib.rs");
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
        );
        let changed = ChangedFile {
            path,
            added_lines: vec![
                ChangedLine {
                    line: 2,
                    new_side_line: 2,
                    text: "    /* a */".to_string(),
                },
                ChangedLine {
                    line: 3,
                    new_side_line: 3,
                    text: "    amount: u32,".to_string(),
                },
            ],
            removed_lines: vec![ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "    amount: u64,".to_string(),
            }],
        };

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);

        assert!(
            probes.iter().any(|probe| probe.location.line == 3),
            "{probes:?}"
        );
    }

    fn signature_open_line_of(source: &str, line: usize) -> Option<usize> {
        let path = PathBuf::from("src/lib.rs");
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
        );
        let function = find_owner_function(&index, &path, line)?;
        signature_open_line(&index, &path, function, line, &SignatureContext::default())
    }

    /// #8999 review: the signature extent is claimed only when unambiguous.
    #[test]
    fn signature_open_line_fails_closed_on_ambiguous_headers() {
        // Positive control: plain wrapped header.
        assert_eq!(
            signature_open_line_of(
                "fn f<const N: usize>(\n    a: [u8; N],\n) -> u8 {\n    a[0]\n}\n",
                1
            ),
            Some(3)
        );
        // One-line body.
        assert_eq!(
            signature_open_line_of("pub fn f(a: u8) -> u8 { a + 1 }\n", 1),
            None
        );
        // Body-less trait declaration.
        assert_eq!(
            signature_open_line_of("trait T {\n    fn f(\n        a: u8,\n    ) -> u8;\n}\n", 2),
            None
        );
        // Braces inside the header (array length expression).
        assert_eq!(
            signature_open_line_of("fn f(\n    a: [u8; { 3 }],\n) -> u8 {\n    a[0]\n}\n", 1),
            None
        );
        // Comments are masked: a trailing comment, with or without a brace,
        // neither hides nor fakes the body-opening brace.
        assert_eq!(
            signature_open_line_of("fn f(\n    a: u8,\n) -> u8 { // {\n    a\n}\n", 1),
            Some(3)
        );
        assert_eq!(
            signature_open_line_of(
                "fn f(\n    a: u8, // note\n) -> u8 { // note\n    a\n}\n",
                1
            ),
            Some(3)
        );
    }

    #[test]
    fn declares_fn_named_matches_only_the_declared_name() {
        assert!(declares_fn_named("pub async fn price(a: u8) {", "price"));
        assert!(declares_fn_named("fn r#price() {", "price"));
        assert!(!declares_fn_named("pub fn prices(a: u8) {", "price"));
        assert!(!declares_fn_named("let fnprice = price(1);", "price"));
        assert!(!declares_fn_named("price(1)", "price"));
    }

    /// F1 (#4216 row 5 review): a lone `} else {` on either side is the
    /// whole change, so it keeps its probe; a structural line is skipped
    /// only when its contiguous run holds a behavioral line.
    #[test]
    fn probes_for_file_keeps_lone_structural_line_hunks() {
        let lone = |line: usize| ChangedLine {
            line,
            new_side_line: 4,
            text: "    } else {".to_string(),
        };
        for (side, changed) in [
            (
                "added",
                ChangedFile {
                    path: PathBuf::from("src/lib.rs"),
                    added_lines: vec![lone(4)],
                    removed_lines: vec![],
                },
            ),
            (
                "removed",
                ChangedFile {
                    path: PathBuf::from("src/lib.rs"),
                    added_lines: vec![],
                    removed_lines: vec![lone(4)],
                },
            ),
        ] {
            let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
            assert!(
                !probes.is_empty(),
                "{side}: lone `}} else {{` lost its probe"
            );
        }

        // A separate run of only braces keeps its probe even when another
        // run in the same file carries behavior.
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![
                ChangedLine {
                    line: 2,
                    new_side_line: 2,
                    text: "let total = discounted;".to_string(),
                },
                ChangedLine {
                    line: 9,
                    new_side_line: 9,
                    text: "} else {".to_string(),
                },
            ],
            removed_lines: vec![],
        };
        let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
        assert!(
            probes.iter().any(|probe| probe.location.line == 9),
            "{probes:?}"
        );
    }

    /// #4216 row 5 review: `} else {` inserted together with `audit();`
    /// between existing `a();` and `b();` closes a block opened outside the
    /// run, so it moves existing `b()` into the else branch. The run holds a
    /// behavioral line, yet the structural line keeps its probe.
    #[test]
    fn probes_for_file_keeps_structural_line_closing_outside_block_in_mixed_run() {
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![
                ChangedLine {
                    line: 4,
                    new_side_line: 4,
                    text: "    } else {".to_string(),
                },
                ChangedLine {
                    line: 5,
                    new_side_line: 5,
                    text: "        audit();".to_string(),
                },
            ],
            removed_lines: vec![],
        };
        let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
        assert!(
            probes.iter().any(|probe| probe.location.line == 4),
            "{probes:?}"
        );
        assert!(
            probes.iter().any(|probe| probe.location.line == 5),
            "{probes:?}"
        );
    }

    /// #9080: an atomic `Ordering` swap is not a value or effect change a
    /// test can observe, but a changed value argument on the same call is.
    #[test]
    fn atomic_ordering_swap_is_static_unknown_and_value_argument_change_is_not() {
        let call_family = |old: &str, new: &str| {
            let changed = ChangedFile {
                path: PathBuf::from("src/lib.rs"),
                added_lines: vec![ChangedLine {
                    line: 10,
                    new_side_line: 10,
                    text: new.to_string(),
                }],
                removed_lines: vec![ChangedLine {
                    line: 10,
                    new_side_line: 10,
                    text: old.to_string(),
                }],
            };
            probes_for_file(Path::new("workspace"), &changed, &RustIndex::default())
                .into_iter()
                .map(|probe| probe.family)
                .collect::<Vec<_>>()
        };
        let ordering = call_family(
            "self.inner.compare_exchange(0, v, Ordering::AcqRel, Ordering::Acquire);",
            "self.inner.compare_exchange(0, v, Ordering::Release, Ordering::Acquire);",
        );
        assert!(
            !ordering.is_empty() && ordering.iter().all(|f| *f == ProbeFamily::StaticUnknown),
            "{ordering:?}"
        );
        let value = call_family(
            "self.inner.compare_exchange(0, v, Ordering::AcqRel, Ordering::Acquire);",
            "self.inner.compare_exchange(1, v, Ordering::AcqRel, Ordering::Acquire);",
        );
        assert!(
            value.contains(&ProbeFamily::CallDeletion),
            "a value argument change keeps its call family: {value:?}"
        );
        let cmp = call_family(
            "self.sort(a, b, cmp::Ordering::Less);",
            "self.sort(a, b, cmp::Ordering::Greater);",
        );
        assert!(
            cmp.contains(&ProbeFamily::CallDeletion),
            "cmp::Ordering is not an atomic ordering: {cmp:?}"
        );
    }

    #[test]
    fn probes_for_file_falls_back_to_static_unknown_without_syntax_shape() {
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![ChangedLine {
                line: 10,
                new_side_line: 10,
                text: "let total = discounted;".to_string(),
            }],
            removed_lines: vec![],
        };

        let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());

        assert_eq!(probes.len(), 1);
        assert_eq!(probes[0].id.0, "probe:src_lib.rs:static_unknown:1e078e9a");
        assert_eq!(probes[0].family, ProbeFamily::StaticUnknown);
        assert_eq!(probes[0].before, None);
    }

    #[test]
    fn probes_for_file_keeps_removed_only_behavior_changes() {
        let path = PathBuf::from("src/lib.rs");
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![],
            removed_lines: vec![ChangedLine {
                line: 4,
                new_side_line: 4,
                text: "events.publish(invoice);".to_string(),
            }],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    functions: vec![FunctionFact {
                        id: SymbolId("billing::record_invoice".to_string()),
                        name: "record_invoice".to_string(),
                        file: path.clone(),
                        start_line: 1,
                        end_line: 6,
                        body: "fn record_invoice() { }".into(),
                        calls: crate::analysis::facts::SharedFactSlice::empty(),
                        returns: vec![],
                        literals: crate::analysis::facts::SharedFactSlice::empty(),
                        source_role: FunctionSourceRole::Production,
                        attrs: crate::analysis::facts::SharedFactSlice::empty(),
                        impl_attrs: Vec::new(),
                        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                        item: Default::default(),
                        impl_context: Default::default(),
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);

        assert_eq!(probes.len(), 2);
        let side_effect_position = probes
            .iter()
            .position(|probe| probe.family == ProbeFamily::SideEffect);
        assert_ne!(
            side_effect_position, None,
            "removed side effect should stay visible as a probe"
        );
        let Some(side_effect_position) = side_effect_position else {
            return;
        };
        let side_effect = &probes[side_effect_position];
        assert_eq!(side_effect.id.0, "probe:src_lib.rs:side_effect:682b613e");
        assert_eq!(
            side_effect.before,
            Some("events.publish(invoice);".to_string())
        );
        assert_eq!(side_effect.after, None);
        assert_eq!(side_effect.expression, "events.publish(invoice);");
        assert_eq!(
            side_effect.owner,
            Some(SymbolId("billing::record_invoice".to_string()))
        );
    }

    #[test]
    fn probes_for_file_does_not_duplicate_replacements_as_removed_only_changes() {
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "if amount >= threshold {".to_string(),
            }],
            removed_lines: vec![ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "if amount > threshold {".to_string(),
            }],
        };

        let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());

        assert_eq!(probes.len(), 1);
        assert_eq!(
            probes[0].before,
            Some("if amount > threshold {".to_string())
        );
        assert_eq!(
            probes[0].after,
            Some("if amount >= threshold {".to_string())
        );
    }

    // Regression: an added line adjacent to a removed line that shares no
    // identifier token must still fall back to that *nearby* removed line
    // (not `None`, and not an unrelated line from elsewhere in the file).
    #[test]
    fn match_arm_body_change_pairs_with_its_own_removed_arm() {
        let line = |line: usize, text: &str| ChangedLine {
            line,
            new_side_line: line,
            text: text.to_string(),
        };
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![
                line(3, "        Kind::Alpha => 4,"),
                line(4, "        Kind::Beta => 5,"),
                line(5, "        Kind::Gamma => 6,"),
            ],
            removed_lines: vec![
                line(3, "        Kind::Alpha => 1,"),
                line(3, "        Kind::Beta  =>  2,"),
                line(3, "        Kind::Gamma => 3,"),
            ],
        };
        // Every removed arm shares `Kind`; the arm with the same pattern is
        // the original, whatever its position or spacing.
        let starts = changed.added_run_starts();
        assert_eq!(
            nearby_removed_line(4, "        Kind::Beta => 5,", &changed, &starts),
            Some("Kind::Beta  =>  2,".to_string())
        );
        // A changed pattern keeps the token rule.
        assert_eq!(
            nearby_removed_line(4, "        Kind::Delta => 5,", &changed, &starts),
            Some("Kind::Alpha => 1,".to_string())
        );
    }

    #[test]
    fn probes_for_file_falls_back_to_nearby_removed_line_without_token_match() {
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "if enabled {".to_string(),
            }],
            removed_lines: vec![ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "if legacy_flag {".to_string(),
            }],
        };

        let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());

        // No shared token means the removed line isn't deduped as this added
        // line's replacement (see `has_matching_added_line`), so it also
        // surfaces as its own probe; both are expected here.
        assert_eq!(probes.len(), 2);
        let inserted = probes
            .iter()
            .find(|probe| probe.expression == "if enabled {");
        assert!(
            inserted.is_some(),
            "expected a probe for the added line, got {probes:?}"
        );
        if let Some(inserted) = inserted {
            assert_eq!(inserted.before, Some("if legacy_flag {".to_string()));
        }
    }

    /// #14325: a changed tail literal (`1200` -> `1500`) is judged by the
    /// added return-value probe, which pairs the removed text as `before`;
    /// the removed literal adds no base-side static-unknown twin. A removed
    /// literal with no positional replacement keeps its removed-side probe,
    /// even when an equal literal is replaced elsewhere in the file.
    #[test]
    fn a_replaced_bare_literal_adds_no_base_side_static_unknown_twin() {
        let head = "pub fn default_timeout_ms() -> u64 {\n    1500\n}\n";
        // The parser reports the added tail literal as a return shape, as it
        // does for `fn f() -> u64 { 1500 }` in a real index.
        let probes = single_shape_probes(
            "    1500",
            "    1200",
            ProbeShapeKind::ReturnValue,
            "1500",
            head,
        );
        assert!(
            probes
                .iter()
                .any(|probe| probe.family != ProbeFamily::StaticUnknown
                    && probe.before.as_deref() == Some("1200")),
            "fixture: the added probe must pair the removed literal: {probes:?}"
        );
        assert!(
            probes.iter().all(|probe| probe.expression != "1200"),
            "a replaced bare literal must not get its own removed-side probe: {probes:?}"
        );
        // A trailing `,` on the removed line still pairs with the
        // span-cut `before` of the added literal's probe.
        let comma = single_shape_probes(
            "    1500,",
            "    1200,",
            ProbeShapeKind::ReturnValue,
            "1500",
            "fn limits() -> [u64; 1] {\n    [\n    1500,\n    ]\n}\n",
        );
        assert!(
            comma
                .iter()
                .any(|probe| probe.family != ProbeFamily::StaticUnknown),
            "fixture: the added literal must get a modeled probe: {comma:?}"
        );
        assert!(
            comma
                .iter()
                .all(|probe| probe.family != ProbeFamily::StaticUnknown || probe.after.is_some()),
            "a replaced literal with a trailing comma must not get a removed-side twin: {comma:?}"
        );

        // Control: the same literal also deleted outright in a later hunk
        // has no replacement, so it keeps its removed-side probe even though
        // the first hunk's probe carries the equal text as `before`.
        let mixed = shapes_probes_with_deletions(
            "    1500",
            "    1200",
            &[(9, "    1200")],
            &[(ProbeShapeKind::ReturnValue, "1500")],
            head,
        );
        let base_side: Vec<&Probe> = mixed
            .iter()
            .filter(|probe| probe.expression == "1200")
            .collect();
        assert_eq!(
            base_side.len(),
            1,
            "only the unpaired deletion keeps a removed-side probe: {mixed:?}"
        );
        assert!(
            base_side.iter().all(|probe| probe.location.line == 9),
            "the kept probe is the deleted line's, not the replaced one's: {mixed:?}"
        );
    }

    /// #7807: a changed tail expression (`x * 5` -> `x * 10`) reads only the
    /// catch-all on the removed side, where it is classified without its
    /// context. The added return-value probe carries the whole removed text
    /// as `before`, so no base-side twin is added. The same text deleted
    /// outright in a later hunk keeps its removed-side probe.
    #[test]
    fn a_replaced_tail_expression_adds_no_base_side_static_unknown_twin() {
        let head = "pub fn scaled(x: i32) -> i32 {\n    x * 10\n}\n";
        let probes = single_shape_probes(
            "    x * 10",
            "    x * 5",
            ProbeShapeKind::ReturnValue,
            "x * 10",
            head,
        );
        assert!(
            probes
                .iter()
                .any(|probe| probe.family != ProbeFamily::StaticUnknown
                    && probe.before.as_deref() == Some("x * 5")),
            "fixture: the added probe must pair the removed expression: {probes:?}"
        );
        assert!(
            probes.iter().all(|probe| probe.expression != "x * 5"),
            "a replaced tail expression must not get its own removed-side probe: {probes:?}"
        );

        let mixed = shapes_probes_with_deletions(
            "    x * 10",
            "    x * 5",
            &[(9, "    x * 5")],
            &[(ProbeShapeKind::ReturnValue, "x * 10")],
            head,
        );
        let base_side: Vec<&Probe> = mixed
            .iter()
            .filter(|probe| probe.expression == "x * 5")
            .collect();
        assert!(
            !base_side.is_empty() && base_side.iter().all(|probe| probe.location.line == 9),
            "only the unpaired deletion keeps a removed-side probe: {mixed:?}"
        );

        // Control: an old line that also held a write models more than the
        // returned value, so its removed-side probe stays.
        let write = single_shape_probes(
            "    x * 10",
            "    *state = 1; x * 5",
            ProbeShapeKind::ReturnValue,
            "x * 10",
            "pub fn scaled(state: &mut i32, x: i32) -> i32 {\n    x * 10\n}\n",
        );
        assert!(
            write
                .iter()
                .any(|probe| probe.family == ProbeFamily::StaticUnknown
                    && probe.expression == "*state = 1; x * 5"),
            "a removed line with a second statement keeps its probe: {write:?}"
        );
    }

    #[test]
    fn bare_literal_lines_are_single_literals_only() {
        for bare in [
            "1200", "-3", "1_000u64", "2.5f32", "1.", "true", "\"v1\",", "'x';", "0x1F",
        ] {
            assert!(is_bare_literal_line(bare), "{bare} must read as bare");
        }
        for not_bare in [
            "1..10",
            "a | b",
            "1 + 2",
            "x",
            "f(1)",
            "\"a\" + b",
            "1.max(2)",
            "1.max",
            "1.0.abs",
            "1.2.3",
            "Some(1)",
            "",
            "\"unterminated",
            "\"a\" \"b\"",
            "r\"raw\"",
            "b'x'",
            "-",
        ] {
            assert!(
                !is_bare_literal_line(not_bare),
                "{not_bare} must not read as bare"
            );
        }
    }

    /// #6675: an operand-swap rewrite keeps one probe on the added line,
    /// whose `before` is the removed text; the removed side adds no second
    /// static-unknown catch-all. A rewrite that changes characters
    /// (`|` -> `&`) still keeps the removed side's static-unknown probe.
    #[test]
    fn reordered_replacement_does_not_repeat_the_removed_static_unknown() {
        let swap = |removed: &str, added: &str| ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![ChangedLine {
                line: 36,
                new_side_line: 36,
                text: added.to_string(),
            }],
            removed_lines: vec![ChangedLine {
                line: 36,
                new_side_line: 36,
                text: removed.to_string(),
            }],
        };
        let removed = "(u16::from(hi) << 8) | u16::from(lo)";
        assert_eq!(
            classify_changed_line(removed),
            vec![ProbeFamily::StaticUnknown],
            "fixture: the removed line must reach the static-unknown catch-all"
        );
        let probes = probes_for_file(
            Path::new("workspace"),
            &swap(removed, "u16::from(lo) | (u16::from(hi) << 8)"),
            &RustIndex::default(),
        );
        assert!(
            probes.iter().all(|probe| probe.expression != removed),
            "the reordered removed line must not get its own probe: {probes:?}"
        );
        assert!(
            probes
                .iter()
                .any(|probe| probe.before.as_deref() == Some(removed)),
            "the added line's probe must keep the removed text as before: {probes:?}"
        );

        let changed_operator = probes_for_file(
            Path::new("workspace"),
            &swap(removed, "u16::from(lo) & (u16::from(hi) << 8)"),
            &RustIndex::default(),
        );
        assert!(
            changed_operator
                .iter()
                .any(|probe| probe.expression == removed
                    && probe.family == ProbeFamily::StaticUnknown),
            "a changed operator keeps the removed static-unknown probe: {changed_operator:?}"
        );
        // A raw string's inner `"` flips the plain string scan: `r#"a" b"#`
        // and `r#"a"b"#` hold different values, yet the plain scan drops the
        // space it misreads as outside a string, so their sorted characters
        // agree. The raw-string guard keeps the removed probe.
        let raw = "f(r#\"a\" b\"#) | y";
        let raw_changed = "f(r#\"a\"b\"#) | y";
        assert_eq!(
            sorted_code_characters(raw),
            sorted_code_characters(raw_changed),
            "premise: the plain scan misreads the raw string"
        );
        let raw_swapped = swap(raw, raw_changed);
        assert!(
            raw_swapped.removed_lines.first().is_some_and(|line| {
                !has_adjacent_reordered_added_line(
                    line,
                    &raw_swapped,
                    &raw_swapped.added_run_starts(),
                )
            }),
            "a raw-string line is never read as a reorder"
        );
        // An adjacent character-equal added line whose probe does not carry
        // the removed text as `before` (positional pairing gives it the
        // other removed line) does not suppress the removed probe.
        let paired_elsewhere = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![
                ChangedLine {
                    line: 36,
                    new_side_line: 36,
                    text: "u16::from(lo) | (u16::from(hi) << 8)".to_string(),
                },
                ChangedLine {
                    line: 37,
                    new_side_line: 37,
                    text: String::new(),
                },
            ],
            removed_lines: vec![
                ChangedLine {
                    line: 36,
                    new_side_line: 36,
                    text: "let total = base + 1;".to_string(),
                },
                ChangedLine {
                    line: 37,
                    new_side_line: 36,
                    text: removed.to_string(),
                },
            ],
        };
        assert!(
            paired_elsewhere.removed_lines.get(1).is_some_and(|line| {
                has_adjacent_reordered_added_line(
                    line,
                    &paired_elsewhere,
                    &paired_elsewhere.added_run_starts(),
                )
            }),
            "premise: the added line is an adjacent reorder of the removed one"
        );
        let paired_probes = probes_for_file(
            Path::new("workspace"),
            &paired_elsewhere,
            &RustIndex::default(),
        );
        assert!(
            paired_probes
                .iter()
                .filter(|probe| probe.expression != removed)
                .all(|probe| probe.before.as_deref() != Some(removed)),
            "premise: no added probe carries the removed text: {paired_probes:?}"
        );
        assert!(
            paired_probes
                .iter()
                .any(|probe| probe.expression == removed
                    && probe.family == ProbeFamily::StaticUnknown),
            "without a carrying added probe the removed static-unknown stays: {paired_probes:?}"
        );
        assert!(has_unpaired_quote_literal("x == '\"' | y"));
        assert!(has_unpaired_quote_literal("br\"a\" | y"));
        assert!(!has_unpaired_quote_literal("bar(\"x\") | y"));
        // Whitespace inside a string literal is content, not layout.
        let spaced = "log(\"a b\", x) | y";
        assert_ne!(
            sorted_code_characters(spaced),
            sorted_code_characters("log(\"ab\", x) | y")
        );
        assert_eq!(
            sorted_code_characters(spaced),
            sorted_code_characters("y | log(\"a b\",x)")
        );
    }

    // Regression: in a multi-line replacement block (`-a -b -c +x +y +z`),
    // every removed line in the run shares the SAME `new_side_line` (the
    // diff parser only advances it on `+`/context lines), while the added
    // lines advance one per line. A naive `abs_diff <= 1` window around a
    // single added line therefore loses the removed context entirely for
    // the later added lines in the run (e.g. the third). The later added
    // lines must still recover `before` context from the same block instead
    // of getting `None`.
    #[test]
    fn probes_for_file_pairs_third_added_line_of_multiline_replacement() {
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![
                ChangedLine {
                    line: 10,
                    new_side_line: 10,
                    text: "if flag_one_updated {".to_string(),
                },
                ChangedLine {
                    line: 11,
                    new_side_line: 11,
                    text: "if flag_two_updated {".to_string(),
                },
                ChangedLine {
                    line: 12,
                    new_side_line: 12,
                    text: "if flag_three_updated {".to_string(),
                },
            ],
            removed_lines: vec![
                ChangedLine {
                    line: 10,
                    new_side_line: 10,
                    text: "if flag_one {".to_string(),
                },
                ChangedLine {
                    line: 11,
                    new_side_line: 10,
                    text: "if flag_two {".to_string(),
                },
                ChangedLine {
                    line: 12,
                    new_side_line: 10,
                    text: "if flag_three {".to_string(),
                },
            ],
        };

        let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());

        let third = probes
            .iter()
            .find(|probe| probe.expression == "if flag_three_updated {");
        assert!(
            third.is_some(),
            "expected a probe for the third added line, got {probes:?}"
        );
        if let Some(third) = third {
            assert!(
                third.before.is_some(),
                "the third added line in a multi-line replacement must recover \
                 `before` context from its own block, not None"
            );
        }
    }

    // Regression: an added line with no removed counterpart nearby must not
    // borrow `before` from an unrelated removed line elsewhere in the file.
    #[test]
    fn probes_for_file_does_not_attribute_unrelated_hunk_as_before_context() {
        let path = PathBuf::from("src/lib.rs");
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![
                ChangedLine {
                    line: 3,
                    new_side_line: 3,
                    text: "if amount >= threshold {".to_string(),
                },
                ChangedLine {
                    line: 50,
                    new_side_line: 50,
                    text: "events.notify(user_id);".to_string(),
                },
            ],
            removed_lines: vec![ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "if amount > threshold {".to_string(),
            }],
        };

        let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());

        let inserted = probes
            .iter()
            .find(|probe| probe.expression == "events.notify(user_id);");
        assert!(
            inserted.is_some(),
            "expected a probe for the pure insertion, got {probes:?}"
        );
        if let Some(inserted) = inserted {
            assert_eq!(
                inserted.before, None,
                "a pure insertion far from any removed line must not borrow \
                 an unrelated hunk's removed text as `before`"
            );
        }
    }

    #[test]
    fn probes_for_file_ignores_non_behavior_lines() {
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![
                ChangedLine {
                    line: 1,
                    new_side_line: 1,
                    text: "use crate::pricing;".to_string(),
                },
                ChangedLine {
                    line: 2,
                    new_side_line: 2,
                    text: "// comment".to_string(),
                },
            ],
            removed_lines: vec![],
        };

        let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
        assert!(probes.is_empty());
    }

    // RIPR-SPEC-0357: a changed `let` whose binding reaches the returned
    // slice keeps its generic probe on the changed line; the flow rides along.
    #[test]
    fn changed_binding_return_flow_keeps_the_probe_on_the_changed_line() -> Result<(), String> {
        let path = PathBuf::from("src/lib.rs");
        let body = "pub fn family(sku: &str) -> &str {\n    let end = sku.find('-').unwrap_or_else(|| sku.len());\n    &sku[..end]\n}";
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "let end = sku.find('-').unwrap_or_else(|| sku.len());".to_string(),
            }],
            removed_lines: vec![ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "let end = sku.find('-').unwrap_or(sku.len());".to_string(),
            }],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    functions: vec![FunctionFact {
                        id: SymbolId("src/lib.rs::family".to_string()),
                        name: "family".to_string(),
                        file: path.clone(),
                        start_line: 1,
                        end_line: 4,
                        body: body.into(),
                        calls: crate::analysis::facts::SharedFactSlice::empty(),
                        returns: vec![],
                        literals: crate::analysis::facts::SharedFactSlice::empty(),
                        source_role: FunctionSourceRole::Production,
                        attrs: crate::analysis::facts::SharedFactSlice::empty(),
                        impl_attrs: Vec::new(),
                        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                        item: Default::default(),
                        impl_context: Default::default(),
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });

        let probes = probes_for_file_with_relations(Path::new("workspace"), &changed, &index, &[]);

        let [seeded] = probes.as_slice() else {
            return Err(format!("expected one probe, got {probes:?}"));
        };
        if seeded.probe.family != ProbeFamily::StaticUnknown || seeded.probe.location.line != 2 {
            return Err(format!(
                "probe must stay on the changed line: {:?}",
                seeded.probe
            ));
        }
        if seeded.binding_relation.is_some() {
            return Err("no predicate relation applies".to_string());
        }
        let flow = seeded
            .binding_return
            .as_ref()
            .ok_or_else(|| "expected a return flow".to_string())?;
        if flow.return_expression != "&sku[..end]" || flow.return_line != 3 {
            return Err(format!("unexpected flow: {flow:?}"));
        }
        Ok(())
    }

    // #3294: the changed `let` initializer retargets to its same-function
    // predicate use. The probe is predicate-shaped at the predicate line,
    // the initializers stay causal before/after evidence, and the typed
    // relation rides along with the probe.
    #[test]
    fn changed_binding_initializer_retargets_to_predicate_use() -> Result<(), String> {
        let path = PathBuf::from("src/split.rs");
        let body = "pub fn split_first(input: &str, delim: char) -> &str {\n    let end = input.rfind(delim).map_or(0, |idx| idx);\n    let start = delim.chars().next().map_or(0, |c| c.len_utf8());\n    if end == start {\n        &input[..end]\n    } else {\n        input\n    }\n}";
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "let end = input.rfind(delim).map_or(0, |idx| idx);".to_string(),
            }],
            removed_lines: vec![ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "let end = input.rfind(delim).map_or(0, |idx| idx + 1);".to_string(),
            }],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    functions: vec![FunctionFact {
                        id: SymbolId("src/split.rs::split_first".to_string()),
                        name: "split_first".to_string(),
                        file: path.clone(),
                        start_line: 1,
                        end_line: 9,
                        body: body.into(),
                        calls: crate::analysis::facts::SharedFactSlice::empty(),
                        returns: vec![],
                        literals: crate::analysis::facts::SharedFactSlice::empty(),
                        source_role: FunctionSourceRole::Production,
                        attrs: crate::analysis::facts::SharedFactSlice::empty(),
                        impl_attrs: Vec::new(),
                        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                        item: Default::default(),
                        impl_context: Default::default(),
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });

        let probes = probes_for_file_with_relations(Path::new("workspace"), &changed, &index, &[]);

        let [seeded] = probes.as_slice() else {
            return Err(format!("expected one retargeted probe, got {probes:?}"));
        };
        let probe = &seeded.probe;
        let relation = &seeded.binding_relation;
        if probe.family != ProbeFamily::Predicate {
            return Err(format!("expected predicate family, got {probe:?}"));
        }
        if probe.expression != "if end == start {" || probe.location.line != 4 {
            return Err(format!(
                "probe must sit on the predicate use, got {probe:?}"
            ));
        }
        if probe.before.as_deref() != Some("input.rfind(delim).map_or(0, |idx| idx + 1)") {
            return Err(format!("old initializer is causal evidence: {probe:?}"));
        }
        if probe.after.as_deref() != Some("input.rfind(delim).map_or(0, |idx| idx)") {
            return Err(format!("new initializer is causal evidence: {probe:?}"));
        }
        let relation = relation
            .as_ref()
            .ok_or_else(|| "retargeted probe must carry the relation".to_string())?;
        if relation.binding != "end" || relation.predicate_line != 4 {
            return Err(format!(
                "relation must name the binding and use: {relation:?}"
            ));
        }
        Ok(())
    }

    // #3294 control: when the binding never reaches a predicate directly
    // (inner-scope shadowing), the generic static-unknown path stays.
    #[test]
    fn shadowed_binding_initializer_keeps_static_unknown() -> Result<(), String> {
        let path = PathBuf::from("src/lib.rs");
        let body = "pub fn f() -> bool {\n    let end = 1;\n    {\n        let end = 2;\n        end == 3\n    }\n}";
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "let end = 1;".to_string(),
            }],
            removed_lines: vec![],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path,
                    functions: vec![FunctionFact {
                        id: SymbolId("src/lib.rs::f".to_string()),
                        name: "f".to_string(),
                        file: PathBuf::from("src/lib.rs"),
                        start_line: 1,
                        end_line: 8,
                        body: body.into(),
                        calls: crate::analysis::facts::SharedFactSlice::empty(),
                        returns: vec![],
                        literals: crate::analysis::facts::SharedFactSlice::empty(),
                        source_role: FunctionSourceRole::Production,
                        attrs: crate::analysis::facts::SharedFactSlice::empty(),
                        impl_attrs: Vec::new(),
                        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                        item: Default::default(),
                        impl_context: Default::default(),
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });

        let probes = probes_for_file_with_relations(Path::new("workspace"), &changed, &index, &[]);

        let [seeded] = probes.as_slice() else {
            return Err(format!("expected the generic probe only, got {probes:?}"));
        };
        if seeded.probe.family != ProbeFamily::StaticUnknown || seeded.binding_relation.is_some() {
            return Err(format!(
                "shadowed binding must keep the generic path: {probes:?}"
            ));
        }
        Ok(())
    }

    // #3294 control: a predicate line the diff itself changes keeps its
    // own direct probe; the changed binding does not retarget onto it.
    #[test]
    fn retarget_skips_predicate_lines_that_are_changed() -> Result<(), String> {
        let path = PathBuf::from("src/lib.rs");
        let body = "pub fn f(flag: bool) -> bool {\n    let end = 1;\n    if end == 2 {\n        true\n    } else {\n        false\n    }\n}";
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![
                ChangedLine {
                    line: 2,
                    new_side_line: 2,
                    text: "let end = 1;".to_string(),
                },
                ChangedLine {
                    line: 3,
                    new_side_line: 3,
                    text: "if end == 2 {".to_string(),
                },
            ],
            removed_lines: vec![],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path,
                    functions: vec![FunctionFact {
                        id: SymbolId("src/lib.rs::f".to_string()),
                        name: "f".to_string(),
                        file: PathBuf::from("src/lib.rs"),
                        start_line: 1,
                        end_line: 8,
                        body: body.into(),
                        calls: crate::analysis::facts::SharedFactSlice::empty(),
                        returns: vec![],
                        literals: crate::analysis::facts::SharedFactSlice::empty(),
                        source_role: FunctionSourceRole::Production,
                        attrs: crate::analysis::facts::SharedFactSlice::empty(),
                        impl_attrs: Vec::new(),
                        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                        item: Default::default(),
                        impl_context: Default::default(),
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });

        let probes = probes_for_file_with_relations(Path::new("workspace"), &changed, &index, &[]);

        // The changed let stays generic; the changed predicate carries its
        // own probe; neither is a retarget.
        if probes.len() != 2 {
            return Err(format!("expected two direct probes, got {probes:?}"));
        }
        if probes
            .iter()
            .any(|seeded| seeded.binding_relation.is_some())
        {
            return Err(format!(
                "no retarget may attach to a changed predicate: {probes:?}"
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod source_currentness_tests {
    use super::super::super::diff::ChangedLine;
    use super::super::super::rust_index::RustIndex;
    use super::*;
    use crate::domain::{ProbeFamily, SourceCurrentness, SymbolId};
    use std::path::{Path, PathBuf};

    fn removed_only_changed(line: usize, new_side_line: usize, text: &str) -> ChangedFile {
        ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![],
            removed_lines: vec![ChangedLine {
                line,
                new_side_line,
                text: text.to_string(),
            }],
        }
    }

    #[test]
    fn removed_only_probe_resolves_base_deleted_and_keeps_new_side_coordinate() -> Result<(), String>
    {
        // The #3212 incident shape: a base expression whose candidate file
        // no longer contains it. In the producer slice the probe's recorded
        // coordinate stays the projected new-side position (#1222 RANK-1:
        // the index, flow classifiers, and IDE navigation all read the new
        // file); the revision semantics are carried by the disposition, and
        // consumer re-coordination is the #3212 projection slice.
        let changed = removed_only_changed(29, 13, "events.publish(invoice);");
        let index = RustIndex::default();
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let Some(probe) = probes
            .iter()
            .find(|probe| probe.after.is_none() && probe.family == ProbeFamily::SideEffect)
        else {
            return Err("side-effect probe expected".to_string());
        };
        assert_eq!(
            probe.location.line, 13,
            "producer slice keeps the projected new-side coordinate"
        );
        assert_eq!(
            resolve_probe_source_currentness(&changed, probe),
            SourceCurrentness::BaseDeleted
        );
        Ok(())
    }

    /// #15335: the old line comes from the diff, not from the projected
    /// current-file coordinate every line of a removed run shares.
    #[test]
    fn removed_probe_base_line_is_the_old_file_line() -> Result<(), String> {
        let mut changed = removed_only_changed(29, 13, "events.publish(invoice);");
        changed.removed_lines.push(ChangedLine {
            line: 30,
            new_side_line: 13,
            text: "ledger.persist(invoice);".to_string(),
        });
        let index = RustIndex::default();
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let line_of = |text: &str| {
            probes
                .iter()
                .find(|probe| probe.after.is_none() && probe.before.as_deref() == Some(text))
                .map(|probe| {
                    (
                        probe.location.line,
                        resolve_probe_base_line(&changed, probe),
                    )
                })
        };
        assert_eq!(
            line_of("events.publish(invoice);"),
            Some((13, Some(29))),
            "{probes:?}"
        );
        assert_eq!(
            line_of("ledger.persist(invoice);"),
            Some((13, Some(30))),
            "{probes:?}"
        );
        Ok(())
    }

    /// Two removed lines with the same text in one run cannot be told apart
    /// from the probe, and a candidate-side probe has no old line to name.
    #[test]
    fn base_line_is_withheld_when_it_cannot_be_singled_out() -> Result<(), String> {
        let mut twice = removed_only_changed(29, 13, "events.publish(invoice);");
        twice.removed_lines.push(ChangedLine {
            line: 30,
            new_side_line: 13,
            text: "events.publish(invoice);".to_string(),
        });
        let index = RustIndex::default();
        let probes = probes_for_file(Path::new("workspace"), &twice, &index);
        let Some(removed) = probes.iter().find(|probe| probe.after.is_none()) else {
            return Err("removed-only probe expected".to_string());
        };
        assert_eq!(resolve_probe_base_line(&twice, removed), None);

        let added = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![ChangedLine {
                line: 7,
                new_side_line: 7,
                text: "events.publish(invoice);".to_string(),
            }],
            removed_lines: vec![],
        };
        let probes = probes_for_file(Path::new("workspace"), &added, &index);
        let Some(current) = probes.first() else {
            return Err("added probe expected".to_string());
        };
        assert_eq!(resolve_probe_base_line(&added, current), None);
        Ok(())
    }

    #[test]
    fn moved_expression_resolves_moved_or_renamed() -> Result<(), String> {
        let mut changed = removed_only_changed(4, 4, "events.publish(invoice);");
        // The same expression re-appears, non-adjacent, further down the
        // candidate file: movement evidence exists, exact identity does not.
        changed.added_lines.push(ChangedLine {
            line: 50,
            new_side_line: 50,
            text: "events.publish(invoice);".to_string(),
        });
        let index = RustIndex::default();
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let Some(probe) = probes
            .iter()
            .find(|probe| probe.after.is_none() && probe.family == ProbeFamily::SideEffect)
        else {
            return Err("side-effect probe expected".to_string());
        };
        assert_eq!(
            resolve_probe_source_currentness(&changed, probe),
            SourceCurrentness::MovedOrRenamed
        );
        Ok(())
    }

    #[test]
    fn added_probe_keeps_new_side_line_and_resolves_candidate_current() -> Result<(), String> {
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![ChangedLine {
                line: 7,
                new_side_line: 7,
                text: "events.publish(invoice);".to_string(),
            }],
            removed_lines: vec![],
        };
        // An index without the file keeps the added-line path on the lexical
        // classifier, which is what seeds the side-effect family here.
        let index = RustIndex::default();
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let Some(probe) = probes
            .iter()
            .find(|probe| probe.family == ProbeFamily::SideEffect)
        else {
            return Err("side-effect probe expected".to_string());
        };
        assert_eq!(probe.location.line, 7);
        assert_eq!(
            resolve_probe_source_currentness(&changed, probe),
            SourceCurrentness::CandidateCurrent
        );
        // Reused line number with a different expression must not inherit
        // base identity: ids are content-addressed over the expression.
        let other = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![ChangedLine {
                line: 7,
                new_side_line: 7,
                text: "ledger.persist(invoice);".to_string(),
            }],
            removed_lines: vec![],
        };
        let other_probes = probes_for_file(Path::new("workspace"), &other, &index);
        let Some(other_probe) = other_probes
            .iter()
            .find(|probe| probe.family == ProbeFamily::SideEffect)
        else {
            return Err("side-effect probe expected".to_string());
        };
        assert_ne!(probe.id.0, other_probe.id.0);
        Ok(())
    }

    /// #8838: `x >= 34804` and `x >= 44638` share the eight-hex fingerprint
    /// `10e1cf10` at one owner. Which of the two takes the `.2` suffix must
    /// not depend on the order the diff presents them in, and exact
    /// duplicates of one expression keep their encounter-order ordinals.
    fn collision_probe(expression: &str) -> SeededProbe {
        let path = PathBuf::from("src/lib.rs");
        let owner = SymbolId("src/lib.rs::collision".to_string());
        SeededProbe::from_probe(Probe {
            before_condition: None,
            id: diff_probe_id(&path, &ProbeFamily::Predicate, Some(&owner), expression, 1),
            location: SourceLocation::new(path, 1, 1),
            owner: Some(owner),
            family: ProbeFamily::Predicate,
            delta: super::super::family::delta_for_family(&ProbeFamily::Predicate),
            before: None,
            after: Some(expression.to_string()),
            expression: expression.to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        })
    }

    fn ids_by_expression(probes: &[SeededProbe]) -> Vec<(String, String)> {
        let mut pairs = probes
            .iter()
            .map(|seeded| (seeded.probe.expression.clone(), seeded.probe.id.0.clone()))
            .collect::<Vec<_>>();
        pairs.sort();
        pairs
    }

    #[test]
    fn colliding_distinct_expressions_keep_their_ids_under_reorder() -> Result<(), String> {
        let first = "x >= 34804";
        let second = "x >= 44638";
        let mut ab = vec![collision_probe(first), collision_probe(second)];
        let mut ba = vec![collision_probe(second), collision_probe(first)];
        assert_eq!(
            ab[0].probe.id.0, ab[1].probe.id.0,
            "fixture must be an actual fp8 collision"
        );
        dedup_probe_ids(&mut ab);
        dedup_probe_ids(&mut ba);
        assert_ne!(ab[0].probe.id.0, ab[1].probe.id.0);
        assert_eq!(
            ids_by_expression(&ab),
            ids_by_expression(&ba),
            "expression-to-id association must not follow encounter order"
        );
        // The real payload digests begin `10e1cf105ca4` (first) and
        // `10e1cf10d8ef` (second): the first keeps the bare id it has always
        // had in the order the diff listed it, so an existing suppression
        // for it still names it.
        let base = "probe:src_lib.rs:predicate:10e1cf10";
        assert_eq!(
            ids_by_expression(&ab),
            vec![
                (first.to_string(), base.to_string()),
                (second.to_string(), format!("{base}.2"))
            ]
        );
        Ok(())
    }

    #[test]
    fn exact_duplicate_expressions_keep_encounter_order_ordinals() {
        let line = "x >= 34804";
        let mut probes = vec![
            collision_probe(line),
            collision_probe(line),
            collision_probe(line),
        ];
        let base = probes[0].probe.id.0.clone();
        dedup_probe_ids(&mut probes);
        let ids = probes
            .iter()
            .map(|seeded| seeded.probe.id.0.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            vec![base.clone(), format!("{base}.2"), format!("{base}.3")]
        );
    }

    #[test]
    fn resolver_stays_unresolved_without_diff_evidence() {
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![],
            removed_lines: vec![],
        };
        let bare = Probe {
            before_condition: None,
            id: diff_probe_id(
                &changed.path,
                &ProbeFamily::SideEffect,
                Some(&SymbolId("owner".to_string())),
                "x()",
                1,
            ),
            location: SourceLocation::new(PathBuf::from("src/lib.rs"), 1, 1),
            owner: None,
            family: ProbeFamily::SideEffect,
            delta: super::super::family::delta_for_family(&ProbeFamily::SideEffect),
            before: None,
            after: None,
            expression: "x()".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        };
        assert_eq!(
            resolve_probe_source_currentness(&changed, &bare),
            SourceCurrentness::UnresolvedSubject
        );
    }

    /// A production fn and a `#[test]` fn opening on one physical line must
    /// not turn the production candidate into test evidence; a line owned
    /// only by the test fn still is evidence.
    #[test]
    fn same_line_production_and_test_fn_keeps_production_eligible() -> Result<(), String> {
        let path = PathBuf::from("src/lib.rs");
        let source = "pub fn g(x: i32) -> bool { x > 2 } #[test] fn t() { assert!(true); }\n\
                      #[test]\n\
                      fn only_test() { assert!(true); }\n";
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
        );
        let facts = find_file_facts(&index, &path).ok_or("file facts missing")?;
        let test_fn = facts
            .functions
            .iter()
            .find(|f| f.name == "t")
            .ok_or("fn t not indexed")?;
        assert!(
            test_fn.source_role.is_evidence_role(),
            "fixture: t is a test"
        );
        assert!(!changed_line_is_test_evidence(&index, &path, 1, &[]));
        assert!(changed_line_is_test_evidence(&index, &path, 3, &[]));
        Ok(())
    }

    /// #9177: a helper `fn` declared inside a `#[test]` body is part of the
    /// test, not a production candidate; a production fn's own nested helper
    /// stays eligible.
    #[test]
    fn helper_fn_nested_in_a_test_fn_is_test_evidence() -> Result<(), String> {
        let path = PathBuf::from("src/lib.rs");
        let source = "#[test]\n\
                      fn check_it() {\n\
                      fn assert_send<T: Send>() {}\n\
                      assert_send::<u8>();\n\
                      }\n\
                      pub fn prod(x: i32) -> i32 {\n\
                      fn helper(y: i32) -> i32 { y + 1 }\n\
                      helper(x)\n\
                      }\n";
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
        );
        let facts = find_file_facts(&index, &path).ok_or("file facts missing")?;
        let nested = facts
            .functions
            .iter()
            .find(|f| f.name == "assert_send")
            .ok_or("nested helper not indexed")?;
        assert!(
            !nested.source_role.is_evidence_role(),
            "fixture: the nested helper is indexed with a production role"
        );
        assert!(changed_line_is_test_evidence(&index, &path, 3, &[]));
        assert!(!changed_line_is_test_evidence(&index, &path, 7, &[]));
        Ok(())
    }

    /// A helper opened on its test's opening line owns that shared line
    /// ambiguously, but its later body lines are still test evidence.
    #[test]
    fn helper_sharing_the_test_opening_line_keeps_later_lines_test_evidence() -> Result<(), String>
    {
        let path = PathBuf::from("src/lib.rs");
        let source = "#[test]\n\
                      fn check_it() { fn helper() {\n\
                      persist();\n\
                      } }\n";
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
        );
        let facts = find_file_facts(&index, &path).ok_or("file facts missing")?;
        let helper = facts
            .functions
            .iter()
            .find(|f| f.name == "helper")
            .ok_or("fn helper not indexed")?;
        assert!(
            !helper.source_role.is_evidence_role(),
            "fixture: helper is indexed as production"
        );
        assert!(changed_line_is_test_evidence(&index, &path, 3, &[]));
        Ok(())
    }

    /// A production fn that starts on a test fn's closing line is a sibling,
    /// not a nested helper, so its probe stays production-eligible.
    #[test]
    fn sibling_fn_on_a_test_fns_closing_line_stays_production() -> Result<(), String> {
        let path = PathBuf::from("src/lib.rs");
        let source = "#[test]\n\
                      fn check_it() {\n\
                      assert!(true);\n\
                      } fn live() { persist(); }\n";
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
        );
        let facts = find_file_facts(&index, &path).ok_or("file facts missing")?;
        let live = facts
            .functions
            .iter()
            .find(|f| f.name == "live")
            .ok_or("fn live not indexed")?;
        assert!(
            !live.source_role.is_evidence_role(),
            "fixture: live is production"
        );
        assert!(!changed_line_is_test_evidence(&index, &path, 4, &[]));
        Ok(())
    }

    /// A test fn nested on its enclosing production fn's opening line owns
    /// only that shared line ambiguously; its later body lines stay evidence.
    #[test]
    fn nested_same_line_test_fn_body_lines_stay_test_evidence() -> Result<(), String> {
        let path = PathBuf::from("src/lib.rs");
        let source = "fn outer() { #[cfg(test)] fn helper() {\n\
                      assert!(true);\n\
                      } }\n";
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
        );
        let facts = find_file_facts(&index, &path).ok_or("file facts missing")?;
        let helper = facts
            .functions
            .iter()
            .find(|f| f.name == "helper")
            .ok_or("fn helper not indexed")?;
        assert!(
            helper.source_role.is_evidence_role(),
            "fixture: helper is test"
        );
        assert!(!changed_line_is_test_evidence(&index, &path, 1, &[]));
        assert!(changed_line_is_test_evidence(&index, &path, 2, &[]));
        Ok(())
    }

    /// #3718: lines inside an inline `#[cfg(test)]` module are test
    /// evidence even when no function owns them; anything else fails
    /// closed to production-eligible (false).
    #[test]
    fn cfg_test_module_scope_grants_evidence_without_function_owner() {
        let source = "pub fn triage(input: &str) -> bool {\n\
             \x20   !input.is_empty()\n\
             }\n\
             \n\
             #[cfg(test)]\n\
             mod tests {\n\
             \x20   const FIXTURE_JSON: &str = r#\"{\n\
             \x20       \"producer_id\": \"abc\",\n\
             \x20   }\"#;\n\
             }\n";
        // The raw-string data line inside the cfg(test) module.
        assert!(line_in_cfg_test_module(source, 8));
        // The module opener and production lines are not evidence.
        assert!(!line_in_cfg_test_module(source, 6));
        assert!(!line_in_cfg_test_module(source, 2));
        // A bare `mod tests` without cfg(test) grants nothing.
        let bare = source.replace("#[cfg(test)]\n", "");
        assert!(!line_in_cfg_test_module(&bare, 7));
        // Out-of-line declarations contribute no scope here.
        assert!(!line_in_cfg_test_module("mod tests;\n", 1));
        // Degenerate inputs fail closed.
        assert!(!line_in_cfg_test_module(source, 0));
        assert!(!line_in_cfg_test_module(source, 99));
    }

    /// #3718: comments between `pub` and `const`-style items and nested
    /// modules resolve through the same masked scan.
    #[test]
    fn cfg_test_module_scope_handles_comments_and_nesting() {
        let source = "#[cfg(test)]\n\
             mod outer {\n\
             \x20   // a comment with { brace\n\
             \x20   mod inner {\n\
             \x20       const DEEP: u32 = 1;\n\
             \x20   }\n\
             }\n\
             pub fn live() {}\n";
        assert!(line_in_cfg_test_module(source, 5));
        assert!(!line_in_cfg_test_module(source, 8));
    }

    /// Review (#3721): string-bearing predicates, one-line modules,
    /// same-line nested openers, and spaced visibility all resolve.
    #[test]
    fn cfg_test_module_scope_covers_predicates_and_brace_edges() {
        // `feature = "slow"` keeps its literal for the shared classifier.
        let gated = "#[cfg(all(test, feature = \"slow\"))]\n\
             mod tests {\n\
             \x20   const JSON: &str = \"{}\";\n\
             }\n\
             pub fn live() {}\n";
        assert!(line_in_cfg_test_module(gated, 3));
        assert!(!line_in_cfg_test_module(gated, 5));
        // A one-line module contributes no scope to later lines.
        let one_liner = "#[cfg(test)] mod tests {}\n\
             const LIMIT: usize = 2;\n";
        assert!(!line_in_cfg_test_module(one_liner, 2));
        // A same-line nested opener never shifts the parent entry: one
        // `}` closes the nested block while the outer test scope stays
        // open; only the second `}` ends it.
        let nested_same_line = "#[cfg(test)] mod tests { mod nested {\n\
             \x20   const DEEP: u32 = 1;\n\
             }\n\
             }\n\
             const LIMIT: usize = 2;\n";
        assert!(line_in_cfg_test_module(nested_same_line, 2));
        assert!(!line_in_cfg_test_module(nested_same_line, 5));
        // Spaced visibility is legal Rust.
        let spaced = "#[cfg(test)]\n\
             pub (crate) mod tests {\n\
             \x20   const VALUE: u32 = 3;\n\
             }\n";
        assert!(line_in_cfg_test_module(spaced, 3));
    }

    /// #1428: the closing brace of a requires_test inline module is test
    /// evidence like its contents; a production closing brace stays
    /// eligible, and the module opener stays outside the scope.
    #[test]
    fn cfg_test_module_scope_includes_closing_brace() {
        let source = "#[cfg(test)]\n\
             mod tests {\n\
             \x20   #[test]\n\
             \x20   fn case() {\n\
             \x20       assert!(true);\n\
             \x20   }\n\
             }\n";
        assert!(!line_in_cfg_test_module(source, 2));
        assert!(line_in_cfg_test_module(source, 4));
        assert!(line_in_cfg_test_module(source, 6));
        assert!(line_in_cfg_test_module(source, 7));
        let production = "pub fn live() -> bool {\n\
             \x20   true\n\
             }\n";
        assert!(!line_in_cfg_test_module(production, 3));
    }

    /// #14089: the module brace offset was measured from the text after the
    /// same-line attribute and indentation, then used to slice the whole
    /// line, which landed inside a multibyte char of the module name.
    #[test]
    fn cfg_test_module_scope_reads_a_same_line_attribute_before_a_non_ascii_name() {
        let source = "#[cfg(test)] mod dक्iscarded {\n\
             \x20   const DEEP: u32 = 1;\n\
             }\n\
             const LIMIT: usize = 2;\n";
        assert!(line_in_cfg_test_module(source, 2));
        assert!(!line_in_cfg_test_module(source, 4));
        // Indented, with visibility, and a same-line nested block.
        let nested = "    #[cfg(test)] pub(crate) mod 日本 { mod inner {\n\
             \x20       const DEEP: u32 = 1;\n\
             \x20   }\n\
             }\n\
             const LIMIT: usize = 2;\n";
        assert!(line_in_cfg_test_module(nested, 2));
        assert!(line_in_cfg_test_module(nested, 3));
        assert!(!line_in_cfg_test_module(nested, 5));
        // `modé` is one identifier, not the `mod` keyword.
        let not_a_module = "#[cfg(test)]\nmodé {\n    const X: u32 = 1;\n}\n";
        assert!(!line_in_cfg_test_module(not_a_module, 3));
    }
    fn macro_source_index(path: &Path, source: &str) -> RustIndex {
        RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: std::collections::BTreeMap::from([(
                path.to_path_buf(),
                crate::analysis::FileFacts {
                    path: path.to_path_buf(),
                    source: source.into(),
                    ..crate::analysis::FileFacts::default()
                },
            )]),
            ..Default::default()
        })
    }

    /// #8999 item 6 (log 756c279): changed matcher/transcriber lines of a
    /// `macro_rules!` definition are token text, so they seed one honest
    /// `static_unknown` probe per definition, never `field_construction`,
    /// `match_arm` or `call_deletion`; an ordinary fn body beside the
    /// definition keeps its expression probe.
    #[test]
    fn macro_rules_definition_lines_seed_one_static_unknown_not_expression_probes() {
        let source = "macro_rules! info {\n    ($args:ident) => {\n        log!(Level::Info, $args)\n    };\n    ($name:ident: $ty:ty) => {\n        $name { field: $ty }\n    };\n}\nfn check(n: usize) -> bool {\n    n >= 4\n}\n";
        let path = PathBuf::from("src/macros.rs");
        let line = |number: usize, text: &str| ChangedLine {
            line: number,
            new_side_line: number,
            text: text.to_string(),
        };
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![
                line(2, "($args:ident) => {"),
                line(3, "log!(Level::Info, $args)"),
                line(5, "($name:ident: $ty:ty) => {"),
                line(6, "$name { field: $ty }"),
                line(10, "n >= 4"),
            ],
            removed_lines: vec![line(10, "n > 4")],
        };
        let index = macro_source_index(&path, source);
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let in_macro = probes
            .iter()
            .filter(|probe| probe.location.line <= 8)
            .collect::<Vec<_>>();
        assert_eq!(in_macro.len(), 1, "one probe per definition: {in_macro:?}");
        assert_eq!(in_macro[0].family, ProbeFamily::StaticUnknown);
        assert!(
            probes
                .iter()
                .any(|probe| probe.location.line == 10 && probe.family == ProbeFamily::Predicate),
            "ordinary fn body beside the macro keeps its probe: {probes:?}"
        );
    }

    /// #13983: parameter lines of a fn declared in a macro invocation body are
    /// declarations, never `field_construction`; the fn body keeps its probe,
    /// the same list outside a macro behaves as before, and a real record
    /// initializer in a macro body still probes as `field_construction`.
    #[test]
    fn macro_body_fn_parameters_are_not_field_construction_probes() {
        let path = PathBuf::from("src/lib.rs");
        let line = |number: usize, text: &str| ChangedLine {
            line: number,
            new_side_line: number,
            text: text.to_string(),
        };
        let families = |source: &str, lines: &[(usize, &str)]| {
            let changed = ChangedFile {
                path: path.clone(),
                added_lines: lines.iter().map(|(n, t)| line(*n, t)).collect(),
                removed_lines: Vec::new(),
            };
            let index = macro_source_index(&path, source);
            probes_for_file(Path::new("workspace"), &changed, &index)
                .iter()
                .map(|probe| (probe.location.line, probe.family.clone()))
                .collect::<Vec<_>>()
        };
        let params = [
            (3, "    pub fn mul3("),
            (4, "        a: u32,"),
            (5, "        b: u32,"),
            (6, "        c: u32,"),
            (7, "    ) -> u32 {"),
            (8, "        a * b * c"),
        ];
        let in_macro = "macro_rules! feature { ($($i:item)*) => { $($i)* } }\nfeature! {\n    pub fn mul3(\n        a: u32,\n        b: u32,\n        c: u32,\n    ) -> u32 {\n        a * b * c\n    }\n}\n";
        let found = families(in_macro, &params);
        assert!(
            !found
                .iter()
                .any(|(l, f)| (4..=6).contains(l) && *f == ProbeFamily::FieldConstruction),
            "macro fn parameter probed as field_construction: {found:?}"
        );
        assert!(
            found.iter().any(|(l, _)| *l == 8),
            "fn body in the macro keeps a probe: {found:?}"
        );

        // Control: the same list outside a macro never reads as a field.
        let plain =
            "pub fn mul3(\n    a: u32,\n    b: u32,\n    c: u32,\n) -> u32 {\n    a * b * c\n}\n";
        let found = families(
            plain,
            &[(2, "    a: u32,"), (3, "    b: u32,"), (4, "    c: u32,")],
        );
        assert!(
            !found
                .iter()
                .any(|(_, f)| *f == ProbeFamily::FieldConstruction),
            "plain fn parameter probed as field_construction: {found:?}"
        );

        // Negative control: a record initializer in a macro body still probes.
        let record = "wrap! {\n    Task {\n        buffered: None,\n    }\n}\n";
        let found = families(record, &[(3, "        buffered: None,")]);
        assert!(
            found
                .iter()
                .any(|(l, f)| *l == 3 && *f == ProbeFamily::FieldConstruction),
            "macro-body construction lost its probe: {found:?}"
        );

        // A call (not a fn header) in a macro body is not a parameter list.
        let call = "wrap! {\n    make(\n        a: 1,\n    )\n}\n";
        let found = families(call, &[(3, "        a: 1,")]);
        assert!(
            found
                .iter()
                .any(|(l, f)| *l == 3 && *f == ProbeFamily::FieldConstruction),
            "macro-body call argument lost its probe: {found:?}"
        );
    }

    /// #13983 remainder: the same holds behind a generic list with `=`/`->`
    /// bounds, in a macro-wrapped `impl`/`trait` body and in a nested item
    /// macro; a call argument in a method body there keeps its probe.
    #[test]
    fn macro_body_fn_parameters_in_item_containers_are_not_field_construction_probes() {
        let path = PathBuf::from("src/lib.rs");
        let source = "feature! {\n    pub fn assoc<I: Iterator<Item = u8>, F: Fn() -> u8>(\n        it: I,\n    ) -> usize {\n        it.count()\n    }\n    impl Foo {\n        pub fn method(\n            n: u32,\n        ) -> u32 {\n            make(\n                n: 1,\n            )\n        }\n    }\n    pub trait Tr {\n        fn req(\n            m: u32,\n        ) -> u32;\n    }\n    feature! {\n        pub fn nested(\n            z: u32,\n        ) -> u32 {\n            z\n        }\n    }\n}\n";
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: source
                .lines()
                .enumerate()
                .map(|(index, text)| ChangedLine {
                    line: index + 1,
                    new_side_line: index + 1,
                    text: text.to_string(),
                })
                .collect(),
            removed_lines: Vec::new(),
        };
        let index = macro_source_index(&path, source);
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let fields = probes
            .iter()
            .filter(|probe| probe.family == ProbeFamily::FieldConstruction)
            .map(|probe| probe.location.line)
            .collect::<Vec<_>>();
        // Lines 3, 9, 18 and 23 are parameters; line 12 is a call argument.
        assert_eq!(fields, vec![12], "all probes: {probes:?}");
        assert!(
            probes.iter().any(|probe| probe.location.line == 5),
            "fn body in the macro keeps a probe: {probes:?}"
        );
    }

    /// RIPR-SPEC-0369: changed lines inside `verus! { .. }` are Verus syntax.
    /// Exec text, `ensures`, `spec fn` and `proof` lines seed one
    /// `static_unknown` probe per region and diff side (a replaced line pairs its
    /// old text into the added-side probe), never an expression family; an
    /// ordinary fn beside the block keeps its normal probe.
    #[test]
    fn verus_region_lines_seed_one_static_unknown_not_expression_probes() {
        let source = "use vstd::prelude::*;\nverus! {\nfn inc(x: u32) -> (r: u32)\n    requires x < 100,\n    ensures r <= 200,\n{\n    x + 2\n}\nspec fn adult(age: u32) -> bool { age >= 21 }\nproof fn lemma(x: int) {\n    assert(x / 2 <= x + 1) by (nonlinear_arith);\n}\n}\nfn check(n: usize) -> bool {\n    n >= 4\n}\n";
        let path = PathBuf::from("src/lib.rs");
        let line = |number: usize, text: &str| ChangedLine {
            line: number,
            new_side_line: number,
            text: text.to_string(),
        };
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![
                line(4, "requires x < 100,"),
                line(5, "ensures r <= 200,"),
                line(7, "x + 2"),
                line(9, "spec fn adult(age: u32) -> bool { age >= 21 }"),
                line(11, "assert(x / 2 <= x + 1) by (nonlinear_arith);"),
                line(15, "n >= 4"),
            ],
            removed_lines: vec![line(5, "ensures r <= 100,"), line(15, "n > 4")],
        };
        let index = macro_source_index(&path, source);
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let inside = probes
            .iter()
            .filter(|probe| probe.location.line <= 13)
            .collect::<Vec<_>>();
        assert!(
            inside
                .iter()
                .all(|probe| probe.family == ProbeFamily::StaticUnknown),
            "{inside:?}"
        );
        // A removed line replaced by an added one is paired into the added-side
        // probe (`before` carries the old text); only a removed line with no
        // added counterpart gets a removed-side probe (see the removed-only test).
        assert_eq!(
            inside.len(),
            1,
            "one paired probe for the region: {inside:?}"
        );
        assert!(
            inside[0].before.is_some() && inside[0].after.is_some(),
            "removed text is paired into the added-side probe: {inside:?}"
        );
        assert!(
            probes
                .iter()
                .any(|probe| probe.location.line == 15 && probe.family == ProbeFamily::Predicate),
            "ordinary fn beside the block keeps its probe: {probes:?}"
        );
    }

    /// RIPR-SPEC-0369: a removed-only edit inside a region seeds exactly one
    /// removed-side `static_unknown` probe from the old-source region, even when
    /// the new file no longer holds the deleted lines.
    #[test]
    fn removed_only_verus_region_lines_seed_one_removed_side_static_unknown() {
        let source =
            "verus! {\nfn inc(x: u32) -> (r: u32)\n    requires x < 100,\n{\n    x + 2\n}\n}\n";
        let path = PathBuf::from("src/lib.rs");
        let line = |number: usize, new_side: usize, text: &str| ChangedLine {
            line: number,
            new_side_line: new_side,
            text: text.to_string(),
        };
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![],
            removed_lines: vec![line(4, 4, "ensures r <= 200,"), line(5, 4, "decreases x,")],
        };
        let index = macro_source_index(&path, source);
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        assert_eq!(probes.len(), 1, "{probes:?}");
        assert_eq!(probes[0].family, ProbeFamily::StaticUnknown);
        assert!(probes[0].after.is_none() && probes[0].before.is_some());
    }

    /// RIPR-SPEC-0369: a changed line that also holds code outside the `verus!`
    /// extent keeps ordinary seeding end to end.
    #[test]
    fn a_line_mixing_verus_region_and_outside_code_keeps_ordinary_probes() {
        let source = "fn a(n: usize) -> bool { verus! { fn b() {} } n >= 4 }\n";
        let path = PathBuf::from("src/lib.rs");
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line: 1,
                new_side_line: 1,
                text: "fn a(n: usize) -> bool { verus! { fn b() {} } n >= 4 }".to_string(),
            }],
            removed_lines: vec![],
        };
        let index = macro_source_index(&path, source);
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        assert!(
            probes
                .iter()
                .all(|probe| probe.family != ProbeFamily::StaticUnknown)
                && !probes.is_empty(),
            "{probes:?}"
        );
    }

    /// Removed-only macro definition text is also macro text.
    #[test]
    fn removed_macro_rules_lines_do_not_seed_expression_probes() {
        let path = PathBuf::from("src/macros.rs");
        // New file has the (already edited) macro; old text is reconstructed.
        let source = "macro_rules! m {\n    () => {\n        1\n    };\n}\n";
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![],
            removed_lines: vec![ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "$name { field: $ty }".to_string(),
            }],
        };
        let index = macro_source_index(&path, source);
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        assert_eq!(probes.len(), 1, "{probes:?}");
        assert_eq!(probes[0].family, ProbeFamily::StaticUnknown);
        assert_eq!(probes[0].before.as_deref(), Some("$name { field: $ty }"));
    }
    /// Same-named definitions (cfg-exclusive pair) each keep their own probe.
    #[test]
    fn same_named_macro_definitions_each_seed_their_own_unknown() {
        let source = "#[cfg(unix)]\nmacro_rules! m {\n    () => { 1 };\n}\n#[cfg(not(unix))]\nmacro_rules! m {\n    () => { 2 };\n}\n";
        let path = PathBuf::from("src/macros.rs");
        let line = |number: usize, text: &str| ChangedLine {
            line: number,
            new_side_line: number,
            text: text.to_string(),
        };
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![line(3, "() => { 1 };"), line(7, "() => { 2 };")],
            removed_lines: vec![],
        };
        let index = macro_source_index(&path, source);
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let mut lines = probes
            .iter()
            .map(|probe| probe.location.line)
            .collect::<Vec<_>>();
        lines.sort_unstable();
        assert_eq!(lines, vec![3, 7], "{probes:?}");
        assert!(
            probes
                .iter()
                .all(|probe| probe.family == ProbeFamily::StaticUnknown)
        );
    }
    fn macro_line(number: usize, text: &str) -> ChangedLine {
        ChangedLine {
            line: number,
            new_side_line: number,
            text: text.to_string(),
        }
    }

    /// Devin: an edited macro inside an inline `#[cfg(test)]` module is test
    /// evidence, not a production probe; the production macro is the control.
    #[test]
    fn macro_inside_an_inline_test_module_seeds_no_probe() {
        let source = "macro_rules! prod {\n    () => { 1 };\n}\n#[cfg(test)]\nmod tests {\n    macro_rules! helper {\n        () => { 2 };\n    }\n}\n";
        let path = PathBuf::from("src/macros.rs");
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![macro_line(2, "() => { 1 };"), macro_line(7, "() => { 2 };")],
            removed_lines: vec![],
        };
        let index = macro_source_index(&path, source);
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let lines = probes
            .iter()
            .map(|probe| probe.location.line)
            .collect::<Vec<_>>();
        assert_eq!(lines, vec![2], "test-module macro stays out: {probes:?}");
        assert_eq!(probes[0].family, ProbeFamily::StaticUnknown);
    }

    /// Devin: an attribute-only edit inside a transcriber is a macro edit on
    /// both diff sides, despite the general `#` line exclusion.
    #[test]
    fn attribute_only_edit_inside_a_macro_seeds_unknown_on_both_sides() {
        let source = "macro_rules! m {\n    () => {\n        #[derive(Clone, Debug)]\n        struct S;\n    };\n}\n";
        let path = PathBuf::from("src/macros.rs");
        let index = macro_source_index(&path, source);
        let both = ChangedFile {
            path: path.clone(),
            // Faithful diff text keeps the source indentation, so the old
            // file can be reconstructed and the removed side is macro-owned.
            added_lines: vec![macro_line(3, "        #[derive(Clone, Debug)]")],
            removed_lines: vec![macro_line(3, "        #[derive(Clone)]")],
        };
        let probes = probes_for_file(Path::new("workspace"), &both, &index);
        // One probe per diff side: the added probe pairs its old line as
        // `before`, and the removed side seeds its own.
        assert_eq!(probes.len(), 2, "{probes:?}");
        assert!(
            probes
                .iter()
                .any(|probe| probe.before.as_deref() == Some("#[derive(Clone)]")
                    && probe.after.is_some()),
            "{probes:?}"
        );
        assert!(
            probes
                .iter()
                .any(|probe| probe.before.is_some() && probe.after.is_none()),
            "{probes:?}"
        );
        assert!(
            probes
                .iter()
                .all(|probe| probe.family == ProbeFamily::StaticUnknown)
        );
        let removed_only = ChangedFile {
            path: path.clone(),
            added_lines: vec![],
            removed_lines: vec![macro_line(3, "#[derive(Clone)]")],
        };
        let probes = probes_for_file(Path::new("workspace"), &removed_only, &index);
        assert_eq!(probes.len(), 1, "{probes:?}");
        assert_eq!(probes[0].family, ProbeFamily::StaticUnknown);
        // Control: the same attribute outside any macro is still ignored.
        let plain = macro_source_index(&path, "#[derive(Clone, Debug)]\nstruct S;\n");
        let outside = ChangedFile {
            path,
            added_lines: vec![macro_line(1, "#[derive(Clone, Debug)]")],
            removed_lines: vec![],
        };
        assert!(probes_for_file(Path::new("workspace"), &outside, &plain).is_empty());
    }

    /// Devin: a one-line macro definition sharing its line with changed code
    /// outside its extent must not swallow that code.
    #[test]
    fn a_line_mixing_a_macro_definition_and_other_code_keeps_normal_seeding() {
        let text = "fn f() { macro_rules! m { () => { 1 } } let n = 3; if n > 4 { go(); } }";
        let path = PathBuf::from("src/macros.rs");
        let index = macro_source_index(&path, &format!("{text}\n"));
        let changed = ChangedFile {
            path,
            added_lines: vec![macro_line(1, text)],
            removed_lines: vec![],
        };
        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        assert!(
            probes
                .iter()
                .any(|probe| probe.family != ProbeFamily::StaticUnknown),
            "code outside the macro extent keeps an expression probe: {probes:?}"
        );
    }
}
