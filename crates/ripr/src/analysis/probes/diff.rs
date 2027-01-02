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
use crate::analysis::diagnostic_origin::ParserByteSpan;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::cfg_predicates::{attributes_require_test, split_leading_attribute};
use crate::analysis::language::changed_let_binding;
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
    // Reading the old file costs as much as reading the new one, so every
    // reader below shares this one index.
    let reconstructed_old_index =
        super::classify::reconstructed_old_index(root, registrations, old_source, changed);
    let entirely_removed_function_old_lines =
        entirely_removed_function_old_lines(reconstructed_old_index.as_ref(), changed);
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
    let added_token_macros = find_file_facts(index, &changed.path)
        .map(|facts| token_macro_lines(&facts.source))
        .unwrap_or_default();
    let removed_token_macros = old_source.map(token_macro_lines).unwrap_or_default();
    let added_custom_macros = find_file_facts(index, &changed.path)
        .map(|facts| custom_macro_lines(&facts.source))
        .unwrap_or_default();
    let removed_custom_macros = old_source.map(custom_macro_lines).unwrap_or_default();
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
        let respelling = !added_custom_macros.contains(&new_side_line)
            && !removed_custom_macros.contains(&removed.line)
            && !added_prose.contains(&new_side_line)
            && !removed_prose.contains(&removed.line)
            && is_behavior_neutral_respelling(added_text, removed_text);
        // #9166: trailing `//` and char literals sit in `prose_lines`, but
        // rustfmt spacing there is still behavior-neutral when normalization
        // agrees.
        let whitespace_only =
            is_whitespace_or_comment_spacing_only_change(added_text, removed_text)
                && !added_position.contains(&new_side_line)
                && !removed_position.contains(&removed.line)
                && !added_token_macros.contains(&new_side_line)
                && !removed_token_macros.contains(&removed.line)
                && !added_custom_macros.contains(&new_side_line)
                && !removed_custom_macros.contains(&removed.line)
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
    // #21212: a line that only gains or loses the comma after an element runs
    // as before. A project's own macro can read its commas.
    if let Some(facts) = find_file_facts(index, &changed.path) {
        let separators = crate::analysis::diff::separator_only_lines(
            changed,
            &facts.source,
            crate::domain::LanguageId::Rust,
        );
        for (new_side_line, old_line) in &separators {
            if let (Some(&added_index), Some(&removed_index)) =
                (added_at.get(new_side_line), removed_at.get(old_line))
                && !added_custom_macros.contains(new_side_line)
                && !removed_custom_macros.contains(old_line)
            {
                skip_added[added_index] = true;
                skip_removed[removed_index] = true;
            }
        }
    }
    // #14760: a line that only applies an identifier rename this file's diff
    // proves at the declaration (`HEADER_NAME_MAP[b]` -> `TOKEN_MAP[b]`)
    // reads the same item, and the declaration line only renames it.
    if let (Some(facts), Some(old_source)) = (find_file_facts(index, &changed.path), old_source) {
        let spelled_elsewhere = |name: &str| {
            index.files().values().any(|other| {
                other.path != facts.path
                    && super::identifier_rename::spells_identifier(&other.source, name)
            })
        };
        let rename_only = super::identifier_rename::rename_only_lines(
            changed,
            &facts.source,
            old_source,
            &spelled_elsewhere,
        );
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
            || new_side_lines
                .iter()
                .any(|line| added_custom_macros.contains(line))
            || removed
                .iter()
                .any(|line| removed_custom_macros.contains(&line.line))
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
    // #20250: a statement the edit also re-wrapped seeds probes only on the
    // lines that hold a changed token.
    if let (Some(facts), Some(old_source)) = (find_file_facts(index, &changed.path), old_source) {
        let unchanged = super::rewrapped_statement::unchanged_statement_lines(
            changed,
            &facts.source,
            old_source,
            &|line| {
                added_position.contains(&line)
                    || added_token_macros.contains(&line)
                    || added_custom_macros.contains(&line)
            },
            &|line| {
                removed_position.contains(&line)
                    || removed_token_macros.contains(&line)
                    || removed_custom_macros.contains(&line)
            },
        );
        for (flag, line) in skip_added.iter_mut().zip(&changed.added_lines) {
            *flag |= unchanged.added.contains(&line.new_side_line);
        }
        for (flag, line) in skip_removed.iter_mut().zip(&changed.removed_lines) {
            *flag |= unchanged.removed.contains(&line.line);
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
    let removed_bounds = removed_type_bounds(reconstructed_old_index.as_ref(), old_source, changed);
    // Whether a removed line was test code is a question about the old file
    // (#22044). A file only the lexical fallback could read answers nothing.
    let old_roles = reconstructed_old_index.as_ref().filter(|old| {
        find_file_facts(old, &changed.path).is_some_and(|facts| !facts.used_lexical_fallback)
    });
    let old_test_module_ranges = old_roles
        .map(|old| test_module_ranges_for(old, &changed.path))
        .unwrap_or_default();
    // A line added in a test replaces no production line (#22044).
    let added_test_lines = if changed.removed_lines.is_empty() {
        BTreeSet::new()
    } else {
        changed
            .added_lines
            .iter()
            .map(|added| added.new_side_line)
            .filter(|line| {
                changed_line_is_test_evidence(index, &changed.path, *line, &test_module_ranges)
            })
            .collect::<BTreeSet<_>>()
    };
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
    // #17366/#17432: function headers judged against base source (new file
    // versus base or reconstructed old), built once per changed file.
    let file_function_headers = find_file_facts(index, &changed.path)
        .filter(|facts| !facts.used_lexical_fallback)
        .map(|facts| {
            let reconstructed = match old_source {
                None => crate::analysis::diff::reconstruct_old_source(&facts.source, changed),
                Some(_) => None,
            };
            super::function_header::FunctionHeaders::of(
                Some(&facts.source),
                old_source.or(reconstructed.as_deref()),
            )
        })
        .unwrap_or_default();
    // #21212: trait method declarations, empty traits and marker impls in
    // the new source, which declare but do no work of their own.
    let declaration_only_lines = {
        let facts =
            find_file_facts(index, &changed.path).filter(|facts| !facts.used_lexical_fallback);
        super::declaration_only::DeclarationOnlyLines::of(
            facts.as_ref().map(|facts| facts.source.as_ref()),
        )
    };
    // #21375 review: another file that spells a function's name may see a
    // different item once that function's visibility changes (a glob import
    // shadows the prelude only with the items it can see).
    let spelled_elsewhere = |name: &str| {
        index.files().iter().any(|(path, facts)| {
            path.as_path() != changed.path.as_path()
                && super::function_header::spells_word(&facts.source, name)
        })
    };
    let function_headers_for = |line: usize| {
        let function = find_owner_function(index, &changed.path, line)?;
        let open_line = signature_open_line(index, &changed.path, function, line, &signature_cx)?;
        (function.start_line..=open_line)
            .contains(&line)
            .then_some(&file_function_headers)
    };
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
                let before = removed_before(
                    added.new_side_line,
                    text,
                    changed,
                    &counterparts,
                    &added_run_starts,
                );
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
            || added_line_is_new_function_closer(
                index,
                &changed.path,
                added.new_side_line,
                text,
                &file_function_headers,
            )
        {
            continue;
        }
        let headers = function_headers_for(added.new_side_line);
        // #17366: a header git re-aligned but whose tokens match base (its
        // `where` clause included) is not a changed declaration.
        if headers.is_some_and(|headers| headers.is_unchanged_header_line(added.new_side_line)) {
            continue;
        }
        // #21212: a header that changed only in visibility or lifetimes, or a
        // line of a declaration-only item, gives a test nothing to observe.
        if headers.is_some_and(|headers| {
            headers.is_signature_only_header_line(added.new_side_line)
                || headers
                    .visibility_only_header_name(added.new_side_line)
                    .is_some_and(|name| !spelled_elsewhere(name))
        }) || declaration_only_lines.contains(added.new_side_line)
        {
            continue;
        }
        if opens_new_function_with_added_body(index, changed, added_index, &signature_cx, headers) {
            continue;
        }
        if let Some(carrier) =
            signature_carrier_probe(index, changed, added_index, &probes, &signature_cx)
        {
            // Same logical declaration change: the retained probe carries this
            // line's new text and its old counterpart so no edited parameter
            // loses its evidence.
            let counterpart = replaced_line_counterpart(added.new_side_line, &counterparts);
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
                            .then(|| replaced_line_counterpart(subject.line, &counterparts))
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
            if let Some(removed) = counterparts.get(&added.new_side_line).copied()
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
            if let Some(removed) = counterparts.get(&added.new_side_line).copied()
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
                    &counterparts,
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
                        return removed_arm.text.clone();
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
                // #17463: the changed arm's column, so the classifier can
                // place the arm when its new text repeats on the line.
                if let Some(removed_arm) = &shape.removed_arm {
                    probe.location.column = removed_arm.column;
                }
                let mut seeded = SeededProbe::maybe_with_span(probe, parser_span);
                seeded.whole_function_arm = shape.removed_arm.and_then(|arm| arm.whole_function);
                probes.push(seeded);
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
                    &counterparts,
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
                &counterparts,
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

    // Read before the #21212 fold below: a removed line whose replacement is
    // a folded `let` is still represented by it, so the old line does not
    // come back as a removed-code finding of its own.
    let represented_short_lines = represented_short_replacements(changed, &probes);
    let represented_value_lines = represented_value_replacements(changed, &probes);
    // #21212: a changed `let` read only on changed lines that carry their own
    // classified probes is covered by those findings; its generic
    // `static_unknown` probe would only lead with an analyzer limit.
    // A binding read only on another covered binding's line is covered too,
    // so the set grows until no further binding qualifies.
    // A classified probe covers every line its expression spans (a returned
    // tuple written over several lines).
    let mut covered_lines: BTreeSet<usize> = probes
        .iter()
        .filter(|seeded| seeded.probe.family != ProbeFamily::StaticUnknown)
        .flat_map(|seeded| {
            let line = seeded.probe.location.line;
            line..=line + seeded.probe.expression.matches('\n').count()
        })
        .collect();
    let mut folded = vec![false; probes.len()];
    let mut trees = BTreeMap::new();
    while !covered_lines.is_empty() {
        let mut grew = false;
        // From the last line up: a binding is read below itself, so a chain
        // (`let b = a * 2; let c = b * 2;`) settles in one round.
        for (at, seeded) in probes.iter().enumerate().rev() {
            let line = seeded.probe.location.line;
            if folded[at]
                || seeded.probe.family != ProbeFamily::StaticUnknown
                || !find_owner_function(index, &changed.path, line).is_some_and(|owner| {
                    trees
                        .entry(std::ptr::from_ref(owner))
                        .or_insert_with(|| super::folded_binding::owner_tree(owner))
                        .as_ref()
                        .is_some_and(|tree| {
                            super::folded_binding::binding_read_only_on_classified_lines(
                                index,
                                owner,
                                tree,
                                line,
                                &covered_lines,
                            )
                        })
                })
            {
                continue;
            }
            folded[at] = true;
            grew |= covered_lines.insert(line);
        }
        if !grew {
            break;
        }
    }
    if folded.contains(&true) {
        probes = probes
            .into_iter()
            .zip(folded)
            .filter_map(|(probe, folded)| (!folded).then_some(probe))
            .collect();
    }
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
        // Git places a deletion at a line of the new file, which can lie in a
        // test added below it (#22044). External file context retains the
        // index composer authority used by the test-evidence exclusion.
        let is_test_evidence = match old_roles {
            Some(old) => {
                file_is_composed_test_evidence(index, &changed.path)
                    || changed_line_is_test_evidence(
                        old,
                        &changed.path,
                        removed.line,
                        &old_test_module_ranges,
                    )
            }
            // Without the old file, a bound or a field stays production code.
            None => {
                let declaration = removed_bounds.lines[removed_index]
                    || removed_bounds.field_declarations[removed_index];
                if declaration {
                    file_is_composed_test_evidence(index, &changed.path)
                } else {
                    changed_line_is_test_evidence(
                        index,
                        &changed.path,
                        removed.new_side_line,
                        &test_module_ranges,
                    )
                }
            }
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
        if file_function_headers.removed_line_is_moved_header(
            text,
            changed
                .added_lines
                .iter()
                .any(|added| added.text.trim() == text.trim()),
        ) {
            continue;
        }
        if file_function_headers.removed_line_is_signature_only_header(text, spelled_elsewhere) {
            continue;
        }
        if removed_line_is_preserved_function_closer(
            removed,
            text,
            index,
            changed,
            &file_function_headers,
            reconstructed_old_index.as_ref(),
        ) {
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
        // #21997: the last line of the function this line was deleted from,
        // when that line is unchanged. An added line below it is other code,
        // however close: a value deleted at the end of one function is not
        // replaced by the header of a function appended after it.
        let kept_end = find_owner_function(index, &changed.path, removed.new_side_line)
            .filter(|owner| owner.start_line < removed.new_side_line)
            .map(|owner| owner.end_line)
            .filter(|end| !added_at.contains_key(end));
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
                &added_test_lines,
                &added_run_starts,
                kept_end,
            ) || represented_short_lines.contains(&(removed.line, family.as_str())))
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
                && has_adjacent_reordered_added_line(
                    removed,
                    changed,
                    &added_test_lines,
                    &added_run_starts,
                    kept_end,
                )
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
                && replaced_literal_is_paired(
                    removed,
                    text,
                    literal,
                    changed,
                    &counterparts,
                    &probes,
                )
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
            if family == ProbeFamily::StaticUnknown
                && removed_expression_relocated_to_new_helper_call(
                    removed,
                    text,
                    changed,
                    index,
                    &file_function_headers,
                    reconstructed_old_index.as_ref(),
                    &probes,
                )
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

    // #21334: a line the diff only re-indented into or out of a block that
    // carries its own probe is not an edit of its own.
    if let (Some(facts), Some(old_source)) = (find_file_facts(index, &changed.path), old_source) {
        let guards = super::reindented_lines::Guards {
            new: &[&added_position, &added_token_macros, &added_custom_macros],
            old: &[
                &removed_position,
                &removed_token_macros,
                &removed_custom_macros,
            ],
            new_strings: &added_string_continuations,
            old_strings: &removed_string_continuations,
        };
        super::reindented_lines::drop_reindented_line_probes(
            changed,
            &facts.source,
            old_source,
            &guards,
            &mut probes,
        );
    }

    // Post-hoc collision de-dup: if two probes got the same id, append .2, .3, …
    // to the 2nd+ occurrences (the first keeps its id as-is, i.e. ordinal 1).
    // Opening lines whose contents are all probed (#22053, #22051) go before
    // that, so they take no ordinal.
    if let Some(facts) = find_file_facts(index, &changed.path) {
        super::opening_lines::drop_opening_line_probes(changed, &facts.source, &mut probes);
    }
    dedup_probe_ids(&mut probes);

    probes
}

/// Whether an added line that `counterparts` pairs with `removed` carries a
/// non-static-unknown probe whose `before` is the removed text, or its
/// literal body when the parser cut `before` to the literal's span (a
/// trailing `,`/`;`). The `nearby_removed_line` fallback is not a pairing, so
/// an unpaired deletion fails closed.
///
/// `counterparts` is the file's [`ChangedFile::replacement_counterparts`]
/// map, built once by the caller: asking the file for one line's counterpart
/// rebuilds the whole map, and doing that per added line per removed literal
/// made a file of N replaced literals cost N^3 (#17226).
fn replaced_literal_is_paired(
    removed: &ChangedLine,
    text: &str,
    literal: &str,
    changed: &ChangedFile,
    counterparts: &BTreeMap<usize, &ChangedLine>,
    probes: &[SeededProbe],
) -> bool {
    changed.added_lines.iter().any(|added| {
        counterparts
            .get(&added.new_side_line)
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
            crate::analysis::name_letter::is_settled_name_letter(character)
                || character == '_'
                || character == '.'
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
    if changed_head.starts_with("let _ =") {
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
        && (neutral_spelling(after) == neutral_spelling(before)
            || same_rust_tokens_ignoring_whitespace(after, before))
}

/// Whether `after` differs from `before` only in runs of formatting whitespace,
/// token-preserving spacing (for example `&mut*self.value` -> `&mut *self.value`),
/// or spacing before a trailing line comment, so the active tokens are
/// unchanged (#9166, #16960). Uses the same Rust expression normalization as finding
/// ids plus token-stream comparison. Fails closed when indentation changes, the texts
/// are identical, or either side sits on a position- or token-observing macro line or
/// a multi-line string literal continuation (the caller's guards).
fn is_whitespace_or_comment_spacing_only_change(after: &str, before: &str) -> bool {
    if after == before {
        return false;
    }
    let indent = |text: &str| text.len() - text.trim_start().len();
    if after.get(..indent(after)) != before.get(..indent(before)) {
        return false;
    }
    normalize_rust_expression(after) == normalize_rust_expression(before)
        || same_rust_tokens_ignoring_whitespace(after, before)
}

/// Whether `after` and `before` lex to the exact same sequence of non-whitespace
/// Rust tokens, preserving literal contents, comment text, and adjacent
/// punctuation that could merge into a multi-character Rust token (#16960).
/// Fails closed on nesting-limit refusal, lexer `ERROR` tokens, or token-observing
/// macros (`stringify!`, `concat!`, etc.).
fn same_rust_tokens_ignoring_whitespace(after: &str, before: &str) -> bool {
    if after == before
        || observes_tokens(after)
        || observes_tokens(before)
        || crate::analysis::syntax::rust_nesting_refusal(after).is_some()
        || crate::analysis::syntax::rust_nesting_refusal(before).is_some()
    {
        return false;
    }
    fn lex(text: &str) -> Option<Vec<(ra_ap_syntax::SyntaxKind, String, bool)>> {
        const JOINING_PUNCTS: [&str; 26] = [
            "&&", "||", "<<", ">>", "==", "!=", "<=", ">=", "->", "=>", "::", "..", "+=", "-=",
            "*=", "/=", "%=", "^=", "&=", "|=", "<-", "//", "/*", "*/", ".=", "#!",
        ];
        let is_non_delim_punct = |ch: char| {
            ch.is_ascii_punctuation()
                && !matches!(ch, '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'')
        };
        let has_macro_bang = text.contains('!');
        let parse = ra_ap_syntax::SourceFile::parse(text, ra_ap_syntax::Edition::CURRENT);
        let mut tokens = Vec::new();
        let mut prev_end: Option<ra_ap_syntax::TextSize> = None;
        let mut prev_last_char: Option<char> = None;
        for element in parse.syntax_node().descendants_with_tokens() {
            let Some(token) = element.into_token() else {
                continue;
            };
            let kind = token.kind();
            if kind == ra_ap_syntax::SyntaxKind::WHITESPACE {
                continue;
            }
            if kind == ra_ap_syntax::SyntaxKind::ERROR {
                return None;
            }
            let tok_text = token.text();
            let first_char = tok_text.chars().next();
            let joined_punct = match (prev_end, prev_last_char, first_char) {
                (Some(end), Some(prev), Some(curr)) if end == token.text_range().start() => {
                    let pair: String = [prev, curr].into_iter().collect();
                    JOINING_PUNCTS.contains(&pair.as_str())
                        || (has_macro_bang && is_non_delim_punct(prev) && is_non_delim_punct(curr))
                }
                _ => false,
            };
            prev_end = Some(token.text_range().end());
            prev_last_char = tok_text.chars().next_back();
            tokens.push((kind, tok_text.to_string(), joined_punct));
        }
        (!tokens.is_empty()).then_some(tokens)
    }
    match (lex(after), lex(before)) {
        (Some(after_tokens), Some(before_tokens)) => after_tokens == before_tokens,
        _ => false,
    }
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
        let free_start = text[..at].chars().next_back().is_none_or(|prev| {
            !(crate::analysis::is_name_letter(prev) || matches!(prev, '_' | '.'))
        });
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
        let boundary = after.is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'))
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
            && (neutral_spelling(&squeeze_bracket_spaces(&after))
                == neutral_spelling(&squeeze_bracket_spaces(&before))
                || same_rust_tokens_ignoring_whitespace(&after, &before)))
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
                    ch if crate::analysis::is_name_letter(ch) || ch.is_whitespace() => {}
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

/// Macros whose expansion does not observe the spacing or jointness of the
/// tokens inside the invocation (collection/format/output/assertion
/// plumbing). Spacing inside any other macro invocation can be observed by
/// the macro's own token-tree matching, so it fails closed (#16960).
const SPACING_NEUTRAL_MACROS: [&str; 16] = [
    "vec",
    "format",
    "println",
    "eprintln",
    "print",
    "eprint",
    "write",
    "writeln",
    "panic",
    "todo",
    "unimplemented",
    "matches",
    "assert_eq",
    "assert_ne",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// 1-based lines of `source` inside an invocation of a macro that is neither
/// token-observing, position-observing, nor known spacing-neutral — in
/// practice a custom or procedural macro. Such a macro receives its input
/// as a token tree whose punctuation jointness spacing can change (for
/// example `a + +b` versus `a ++b` on a continuation line that carries no
/// `!` itself), so a whitespace-only reading there would silently drop a
/// real behavior change (#16960).
fn custom_macro_lines(source: &str) -> std::collections::BTreeSet<usize> {
    let masked = mask_comments_and_strings(source);
    // A locally defined macro shadows any familiar name: `macro_rules! vec`
    // in this file makes `vec!` a custom macro whose token trees the
    // spacing-neutral list must not bless.
    let defined: Vec<String> = {
        let mut found = Vec::new();
        let bytes = masked.as_bytes();
        let mut at = 0usize;
        while let Some(hit) = masked[at..].find("macro_rules") {
            let name_at = at + hit + "macro_rules".len();
            let after = skip_rust_whitespace(&masked, name_at);
            if bytes.get(after) == Some(&b'!') {
                let start = skip_rust_whitespace(&masked, after + 1);
                let mut end = start;
                while end < bytes.len()
                    && ((bytes[end].is_ascii_alphanumeric() || !bytes[end].is_ascii())
                        || bytes[end] == b'_')
                {
                    end += 1;
                }
                if end > start {
                    found.push(masked[start..end].to_string());
                }
            }
            at = name_at;
        }
        found
    };
    let mut names: Vec<&str> = Vec::new();
    let mut judged = std::collections::BTreeSet::<&str>::new();
    let bytes = masked.as_bytes();
    let mut at = 0usize;
    while at < bytes.len() {
        let byte = bytes[at];
        if !((byte.is_ascii_alphabetic() || !byte.is_ascii()) || byte == b'_') {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len()
            && ((bytes[at].is_ascii_alphanumeric() || !bytes[at].is_ascii()) || bytes[at] == b'_')
        {
            at += 1;
        }
        let name = &masked[start..at];
        let bang = skip_rust_whitespace(&masked, at);
        if bytes.get(bang) == Some(&b'!')
            && bytes.get(bang + 1) != Some(&b'=')
            && matches!(
                bytes.get(skip_rust_whitespace(&masked, bang + 1)),
                Some(b'(' | b'[' | b'{')
            )
            && !KEYWORDS_BEFORE_NOT.contains(&name)
            // The answer is the same for every invocation of one name, and
            // asking about a familiar macro reads the whole file, so a test
            // file with thousands of `vec!` calls asks once (#11613).
            && judged.insert(name)
            && (!TOKEN_MACROS.contains(&name)
                && !POSITION_MACROS.contains(&name)
                && !SPACING_NEUTRAL_MACROS.contains(&name)
                || defined.iter().any(|local| local == name)
                || (SPACING_NEUTRAL_MACROS.contains(&name)
                    && may_rebind_standard_macro(&masked, name)))
        {
            names.push(name);
        }
    }
    if names.is_empty() {
        return std::collections::BTreeSet::new();
    }
    macro_invocation_lines(source, &names)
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
        .flat_map(|(at, end)| line_of(macro_path_start(&masked, at))..=line_of(end))
        .collect()
}

/// Byte offset where the path of the macro invocation whose final name starts
/// at `at` begins: `std::` / `crate::log::` qualifiers, possibly on earlier
/// lines, belong to the invocation. Rust reports `column!()`'s position from
/// the start of the full path, so a respaced qualifier line moves its value,
/// and a qualifier also names which macro the bang invokes (#16960 review).
fn macro_path_start(masked: &str, at: usize) -> usize {
    let mut start = at;
    loop {
        let before = masked[..start].trim_end_matches(is_rust_whitespace);
        let Some(qualified) = before.strip_suffix("::") else {
            return start;
        };
        let qualified = qualified.trim_end_matches(is_rust_whitespace);
        let segment = qualified.trim_end_matches(|ch: char| continues_identifier(ch) || ch == '$');
        if segment.len() == qualified.len() {
            // A leading `::` (global path) with no identifier before it.
            return before.len() - 2;
        }
        start = segment.len();
    }
}

/// Rust keywords that can sit directly before a unary `!` (`if !(x)`,
/// `return !(x)`); a keyword is never a macro name, so `if !(` is not an
/// invocation (#16960 review).
const KEYWORDS_BEFORE_NOT: [&str; 13] = [
    "if", "while", "return", "match", "in", "else", "break", "yield", "move", "let", "mut", "as",
    "await",
];

// Whole-file reads `may_rebind_standard_macro` did on this thread.
#[cfg(test)]
thread_local! {
    static REBIND_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether `name` (a spacing-neutral standard macro name) may be bound to a
/// different macro in this file, which fails closed to a custom macro:
/// a qualified invocation whose root is not `std`/`core`/`alloc`
/// (`logging::format!`), or any non-invocation mention of the name such as an
/// import or alias (`use logging::format;`, `use std::stringify as format;`).
/// A name read as a variable or function also fails closed, which only keeps
/// probes (#16960 review).
fn may_rebind_standard_macro(masked: &str, name: &str) -> bool {
    #[cfg(test)]
    REBIND_SCANS.with(|scans| scans.set(scans.get() + 1));
    let bytes = masked.as_bytes();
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
        let invoked = bytes.get(cursor) == Some(&b'!') && bytes.get(cursor + 1) != Some(&b'=');
        if !invoked {
            return true;
        }
        let path_start = macro_path_start(masked, at);
        if path_start < at {
            let root: String = masked[path_start..at]
                .trim_start_matches(':')
                .chars()
                .take_while(|ch| continues_identifier(*ch) || *ch == '$')
                .collect();
            if !matches!(root.as_str(), "std" | "core" | "alloc") {
                return true;
            }
        }
    }
    false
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
                    let free = rest[..at].chars().next_back().is_none_or(|ch| {
                        !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':')
                    });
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
/// owner's first line, no line of its span was removed (or, for a function
/// base source does not hold at all, no line beside its header; #17366) and
/// no removed line declared a function of the same name (so the signature did
/// not change, even
/// when git pairs the old signature with an unrelated inserted line), and
/// another added body line carries the behavior. A signature has no runtime
/// behavior of its own (Rust has no default arguments), so probing it, once
/// per physical line for a wrapped one, only repeats the body findings. One-line
/// bodies keep their probes. Type-bound lines keep theirs (#8999) unless base
/// source holds no function of that name at all (#17431).
fn opens_new_function_with_added_body(
    index: &RustIndex,
    changed: &ChangedFile,
    added_index: usize,
    cx: &SignatureContext,
    headers: Option<&super::function_header::FunctionHeaders>,
) -> bool {
    let line = changed.added_lines[added_index].new_side_line;
    let Some(function) = find_owner_function(index, &changed.path, line) else {
        return false;
    };
    // #17366: a function base source does not hold at all may own removed
    // body lines (git paired the old body with the new helper); its header is
    // still new. A removed line beside the header keeps the probe.
    let absent_at_base =
        headers.is_some_and(|headers| headers.is_header_of_function_absent_at_base(line));
    let Some(open_line) = signature_open_line(index, &changed.path, function, line, cx) else {
        return false;
    };
    line <= open_line
        && function.end_line > open_line
        // #17431: a bound keeps its probe so a changed bound is disclosed
        // (#8999). A function base source does not hold has no bound to
        // change; its behavior is carried by its body probes.
        && (absent_at_base || !is_signature_type_bound(index, changed, added_index, cx))
        && changed
            .added_lines
            .iter()
            .any(|added| added.new_side_line == function.start_line)
        && !changed.removed_lines.iter().any(|removed| {
            // #17432: git can pair a removed header of a function that still
            // exists unchanged; that is a move, not a rename beside this header.
            if headers.is_some_and(|headers| {
                headers.removed_line_is_moved_header(
                    &removed.text,
                    changed.added_lines.iter().any(|added| {
                        added.text.trim() == removed.text.trim()
                    }),
                )
            }) {
                return false;
            }
            let in_span = if absent_at_base {
                (function.start_line.saturating_sub(1)..=open_line + 1)
                    .contains(&removed.new_side_line)
            } else {
                (function.start_line..=function.end_line).contains(&removed.new_side_line)
            };
            in_span || declares_fn_named(&removed.text, &function.name)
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

/// #17432: the closing `}` of a function base source did not hold carries no
/// behavior once the function body is probed elsewhere.
fn added_line_is_new_function_closer(
    index: &RustIndex,
    path: &Path,
    line: usize,
    text: &str,
    headers: &super::function_header::FunctionHeaders,
) -> bool {
    if !is_closers_only(text) {
        return false;
    }
    find_owner_function(index, path, line)
        .is_some_and(|owner| owner.end_line == line && headers.is_absent_at_base_named(&owner.name))
}

/// #17432: a removed closing brace of a new helper whose body still ends on
/// this line in the new file is diff alignment only, not deleted behavior.
fn removed_line_is_preserved_function_closer(
    removed: &ChangedLine,
    text: &str,
    index: &RustIndex,
    changed: &ChangedFile,
    headers: &super::function_header::FunctionHeaders,
    old_index: Option<&RustIndex>,
) -> bool {
    if !is_closers_only(text) {
        return false;
    }
    if let Some(unchanged_owner) = old_index
        .and_then(|old| find_owner_function(old, &changed.path, removed.line))
        .filter(|owner| {
            owner.end_line == removed.line && headers.has_unchanged_header_named(&owner.name)
        })
    {
        return find_file_facts(index, &changed.path)
            .and_then(|facts| {
                facts
                    .functions
                    .iter()
                    .find(|function| function.name == unchanged_owner.name)
            })
            .is_some_and(|function| {
                find_file_facts(index, &changed.path).is_some_and(|facts| {
                    facts
                        .source
                        .lines()
                        .nth(function.end_line - 1)
                        .is_some_and(|line| line.trim() == text.trim())
                })
            });
    }
    // A new helper's closer may read as removed on a new-file line that still
    // closes that helper after alignment.
    let Some(owner) = find_owner_function(index, &changed.path, removed.new_side_line) else {
        return false;
    };
    if !headers.is_absent_at_base_named(&owner.name) || owner.end_line != removed.new_side_line {
        return false;
    }
    find_file_facts(index, &changed.path).is_some_and(|facts| {
        facts
            .source
            .lines()
            .nth(owner.end_line - 1)
            .is_some_and(|line| line.trim() == text.trim())
    })
}

/// #17432: a tail expression extracted into a call on a function that still
/// has its unchanged header, when the call targets a new helper and still
/// carries a modeled probe. Literals from the removed expression must appear
/// among the call's arguments (fail closed when none match).
fn removed_expression_relocated_to_new_helper_call(
    removed: &ChangedLine,
    text: &str,
    changed: &ChangedFile,
    index: &RustIndex,
    headers: &super::function_header::FunctionHeaders,
    old_index: Option<&RustIndex>,
    probes: &[SeededProbe],
) -> bool {
    if !super::binding_return::is_single_statement(text) {
        return false;
    }
    let caller_name = old_index
        .and_then(|old| find_owner_function(old, &changed.path, removed.line))
        .filter(|owner| headers.has_unchanged_header_named(&owner.name))
        .map(|owner| owner.name.clone());
    let Some(caller_name) = caller_name else {
        return false;
    };
    let removed_body = text.trim().strip_suffix(';').unwrap_or(text).trim();
    let literals = expression_significant_literals(removed_body);
    if literals.is_empty() {
        return false;
    }
    changed.added_lines.iter().any(|added| {
        let line = added.new_side_line;
        let Some(caller) = find_owner_function(index, &changed.path, line) else {
            return false;
        };
        if caller.name != caller_name {
            return false;
        }
        let call_text = added.text.trim();
        headers.absent_at_base_names_iter().any(|helper| {
            helper_call_argument_literals_include_all(call_text, helper, &literals)
                && probes.iter().any(|seeded| {
                    seeded.probe.location.line == line
                        && seeded.probe.family != ProbeFamily::StaticUnknown
                })
        })
    })
}

/// Every significant literal from the removed expression must match a whole
/// literal token parsed from the helper call's balanced argument list.
fn helper_call_argument_literals_include_all(
    call: &str,
    helper: &str,
    required: &[String],
) -> bool {
    let Some(arg_literals) = significant_literals_in_helper_call_arguments(call, helper) else {
        return false;
    };
    required
        .iter()
        .all(|literal| arg_literals.iter().any(|parsed| parsed == literal))
}

fn significant_literals_in_helper_call_arguments(call: &str, helper: &str) -> Option<Vec<String>> {
    let open_paren = helper_call_open_paren_index(call, helper)?;
    let paren_slice = call.get(open_paren..)?;
    let close = balanced_close_paren_index(paren_slice)?;
    let args = paren_slice.get(1..close)?;
    Some(expression_significant_literals(args))
}

/// Byte index of `(` starting a call to `helper`, or `None` when no invocation
/// has a non-identifier boundary before the callee name.
fn helper_call_open_paren_index(call: &str, helper: &str) -> Option<usize> {
    if helper.is_empty() {
        return None;
    }
    let suffix = format!("{helper}(");
    let mut search_from = 0;
    while let Some(rel) = call[search_from..].find(&suffix) {
        let start = search_from + rel;
        let valid_callee = start == 0
            || (call.as_bytes()[start - 1].is_ascii()
                && !call.as_bytes()[start - 1].is_ascii_alphanumeric()
                && call.as_bytes()[start - 1] != b'_');
        if valid_callee {
            return Some(start + helper.len());
        }
        search_from = start.saturating_add(1);
    }
    None
}

/// Index within `paren_slice` (which must start with `(`) of the closing `)`
/// that balances the opening parenthesis.
fn balanced_close_paren_index(paren_slice: &str) -> Option<usize> {
    if !paren_slice.starts_with('(') {
        return None;
    }
    let masked = mask_comments_and_strings(paren_slice);
    let mut depth = 0usize;
    for (index, character) in masked.char_indices() {
        match character {
            '(' => depth = depth.saturating_add(1),
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Bare literals and numeric tokens in an expression (not identifiers).
fn expression_significant_literals(expression: &str) -> Vec<String> {
    let masked = mask_comments_and_strings(expression);
    let mut out = Vec::new();
    let mut token = String::new();
    for character in masked.chars() {
        if crate::analysis::is_name_letter(character) || character == '_' || character == '.' {
            token.push(character);
        } else {
            push_literal_token(&token, &mut out);
            token.clear();
        }
    }
    push_literal_token(&token, &mut out);
    out
}

fn push_literal_token(token: &str, out: &mut Vec<String>) {
    if token.is_empty() {
        return;
    }
    if token == "true" || token == "false" {
        out.push(token.to_string());
        return;
    }
    if token.chars().next().is_some_and(|ch| ch.is_ascii_digit())
        || (token.starts_with("0x") || token.starts_with("0b") || token.starts_with("0o"))
    {
        out.push(token.to_string());
    }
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
            && !declared[name.len()..].bytes().next().is_some_and(|byte| {
                (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_'
            })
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

/// #18055: the number of changed lines in a production-role file when every
/// changed line that could seed a probe sits in test code: inside a `#[test]`
/// (or other evidence-role) function, or inside an inline `#[cfg(test)]`
/// module, counting that module's own opening, closing and attribute lines.
/// `None` when any such line is outside test code or no line was read, so the
/// caller can say "only inline test code changed" without guessing. It reads
/// the same per-line authority the probe loop uses to skip test lines.
pub(crate) fn changed_lines_only_in_test_code(
    index: &RustIndex,
    changed: &ChangedFile,
) -> Option<usize> {
    let facts = find_file_facts(index, &changed.path)?;
    if facts.used_lexical_fallback {
        return None;
    }
    let ranges = inline_test_module_ranges(&facts.source);
    let source_lines: Vec<&str> = facts.source.lines().collect();
    // Lines that frame a test module the diff added whole: `mod tests {`,
    // its closing brace, and the attribute lines directly above the `mod`
    // line. A gate or `mod` line edited on a module that already existed is
    // not framing: adding `#[cfg(test)]` to a production module removes it
    // from non-test builds, which is a production change.
    let added: BTreeSet<usize> = changed
        .added_lines
        .iter()
        .map(|line| line.new_side_line)
        .collect();
    let mut framing = BTreeSet::new();
    for range in ranges
        .iter()
        .filter(|range| range.requires_test && range.close_line != usize::MAX)
    {
        let mut first = range.open_line;
        for _ in 0..MAX_ATTRIBUTE_LOOKBEHIND_LINES {
            let above = first.saturating_sub(1);
            let Some(text) = above.checked_sub(1).and_then(|at| source_lines.get(at)) else {
                break;
            };
            if !text.trim_start().starts_with("#[") {
                break;
            }
            first = above;
        }
        if (first..=range.close_line).all(|line| added.contains(&line)) {
            framing.extend(first..range.open_line);
            framing.insert(range.open_line);
            framing.insert(range.close_line);
        }
    }
    let in_test = |line: usize| changed_line_is_test_evidence(index, &changed.path, line, &ranges);
    // An unclosed module (unbalanced braces) runs to the end of the file in
    // `line_in_module_ranges`; a removed line is never vouched for by one.
    let in_test_module = |line: usize| {
        ranges.iter().any(|range| {
            range.requires_test
                && range.close_line != usize::MAX
                && range.open_line < line
                && line < range.close_line
        })
    };
    let same_evidence_owner = |line: usize, before: usize| match (
        find_owner_function(index, &changed.path, line),
        find_owner_function(index, &changed.path, before),
    ) {
        (Some(owner), Some(other)) => {
            owner.start_line == other.start_line && owner.end_line == other.end_line
        }
        _ => false,
    };
    let opens_test_module = |line: usize| {
        ranges
            .iter()
            .any(|range| range.requires_test && range.open_line == line)
    };
    let mut counted = 0usize;
    for added in &changed.added_lines {
        let text = added.text.trim();
        if text.is_empty() || text.starts_with("//") {
            continue;
        }
        let line = added.new_side_line;
        if !framing.contains(&line) && !in_test(line) {
            return None;
        }
        counted += 1;
    }
    // A removed line has no new-side home of its own: it sat between new
    // lines `line - 1` and `line`. It was test code only when both neighbours
    // sit inside one inline test module (or open and close it), or inside one
    // test function, so a production item deleted just above a test module,
    // or between two flat `#[test]` fns, is never read as test code.
    for removed in &changed.removed_lines {
        let text = removed.text.trim();
        if text.is_empty() || text.starts_with("//") {
            continue;
        }
        let line = removed.new_side_line;
        let before = line.saturating_sub(1);
        let closes_test_module = ranges
            .iter()
            .any(|range| range.requires_test && range.close_line == line);
        if before == 0 {
            return None;
        }
        let inside_module = (in_test_module(line) || closes_test_module)
            && (in_test_module(before) || opens_test_module(before));
        let inside_test_fn = in_test(line) && in_test(before) && same_evidence_owner(line, before);
        if !(inside_module || inside_test_fn) {
            return None;
        }
        counted += 1;
    }
    (counted > 0).then_some(counted)
}

pub(crate) fn file_is_composed_test_evidence(index: &RustIndex, path: &Path) -> bool {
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
/// block never closes. The opening and closing lines themselves are
/// never members (fail-closed: bare syntax lines stay eligible).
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
/// range (#3718).
fn line_in_module_ranges(ranges: &[InlineModuleRange], line: usize) -> bool {
    ranges
        .iter()
        .any(|range| range.requires_test && range.open_line < line && line < range.close_line)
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
    old_index: Option<&RustIndex>,
    changed: &ChangedFile,
) -> BTreeSet<usize> {
    let mut ownerless = BTreeSet::new();
    let Some(file_facts) = old_index.and_then(|old| find_file_facts(old, &changed.path)) else {
        return ownerless;
    };
    let removed_old_lines: BTreeSet<usize> =
        changed.removed_lines.iter().map(|line| line.line).collect();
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
    // A value family (a returned `x.compare_exchange(..).is_ok()`) is demoted
    // only when each changed variant is an argument of an atomic operation:
    // an `Ordering` that is itself the value can be asserted exactly.
    let ordering_only = |rule: fn(&str, &str) -> bool| {
        before
            .as_deref()
            .zip(after.as_deref())
            .is_some_and(|(before, after)| rule(before, after))
    };
    let family = if (matches!(family, ProbeFamily::CallDeletion | ProbeFamily::SideEffect)
        && ordering_only(super::path_only_argument::only_atomic_ordering_differs))
        || (family != ProbeFamily::StaticUnknown
            && ordering_only(super::path_only_argument::only_atomic_operation_ordering_differs))
    {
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
/// with the same text in one run cannot be told apart from the probe alone,
/// so a probe with no twins, a candidate-side probe and a probe with no match
/// return `None` instead of guessing.
///
/// #18014: a probe that has `twins` removed-only probes of the same file,
/// family, coordinate and text, `rank` of them (zero-based) before it in
/// production order, names its identical removed line by position.
///
/// Probes are produced in removed-line order, so the `rank`th twin belongs to
/// the `rank`th identical removed line, but only when the count of identical
/// removed lines equals the count of twins. A family that skipped one of the
/// identical lines leaves the pairing undetermined and the answer `None`.
pub(crate) fn resolve_probe_base_line(
    changed: &ChangedFile,
    probe: &Probe,
    rank: usize,
    twins: usize,
) -> Option<usize> {
    if probe.after.is_some() {
        return None;
    }
    let before = probe.before.as_deref()?.trim();
    let matches: Vec<usize> = changed
        .removed_lines
        .iter()
        .filter(|removed| {
            removed.new_side_line == probe.location.line && removed.text.trim() == before
        })
        .map(|removed| removed.line)
        .collect();
    match matches.as_slice() {
        [only] => Some(*only),
        many if many.len() == twins => many.get(rank).copied(),
        _ => None,
    }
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
        term.split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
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
    added_test_lines: &BTreeSet<usize>,
    added_run_starts: &std::collections::BTreeMap<usize, usize>,
    kept_end: Option<usize>,
) -> bool {
    let removed_tokens = extract_identifier_tokens(&removed_line.text);
    !removed_tokens.is_empty()
        && changed.added_lines.iter().enumerate().any(|(index, line)| {
            if kept_end.is_some_and(|end| line.new_side_line > end)
                || added_test_lines.contains(&line.new_side_line)
            {
                return false;
            }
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
            if *removed_family == ProbeFamily::CallDeletion
                && !super::lexical::wildcard_discard_call_may_cover_removed_call(
                    line.text.trim(),
                    removed_line.text.trim(),
                )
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
/// Admit an exact old line/family only when an emitted probe at its positional
/// counterpart faithfully carries the edit. A whole old `before` beside a
/// smaller `after` is insufficient: one selected constructor may not own all
/// edits on that line. Uneven blocks and unrepresented families stay historical.
fn represented_short_replacements(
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
        if holds_long_name(&removed.text) {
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

/// Whether [`has_matching_added_line`] could pair `text` by a name. A number of
/// three or more digits is no name: `n >= 100` moved to `n >= 200` shares no
/// token, and would otherwise count as one removed and one added condition
/// (#23132).
fn holds_long_name(text: &str) -> bool {
    extract_identifier_tokens(text)
        .iter()
        .any(|token| !token.starts_with(|first: char| first.is_ascii_digit()))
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
    added_test_lines: &BTreeSet<usize>,
    added_run_starts: &std::collections::BTreeMap<usize, usize>,
    kept_end: Option<usize>,
) -> bool {
    if has_unpaired_quote_literal(&removed_line.text) {
        return false;
    }
    let removed = sorted_code_characters(&removed_line.text);
    !removed.is_empty()
        && changed.added_lines.iter().any(|line| {
            let run_start = added_run_start(line.new_side_line, added_run_starts);
            kept_end.is_none_or(|end| line.new_side_line <= end)
                && !added_test_lines.contains(&line.new_side_line)
                && (lines_are_adjacent(removed_line.new_side_line, line.new_side_line)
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
///
/// `counterparts` is the file's [`ChangedFile::replacement_counterparts`]
/// map, built once per file by the seeding pass (#17226).
fn replaced_line_counterpart(
    added_new_side_line: usize,
    counterparts: &BTreeMap<usize, &ChangedLine>,
) -> Option<String> {
    counterparts
        .get(&added_new_side_line)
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
                    !head.chars().next_back().is_some_and(|ch| {
                        crate::analysis::is_name_letter(ch) || ch == '_' || ch == '#'
                    })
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
    counterparts: &BTreeMap<usize, &ChangedLine>,
    added_run_starts: &std::collections::BTreeMap<usize, usize>,
) -> Option<String> {
    replaced_line_counterpart(added_new_side_line, counterparts)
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
    counterparts: &BTreeMap<usize, &ChangedLine>,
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
    removed_before(
        added_new_side_line,
        added,
        changed,
        counterparts,
        added_run_starts,
    )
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
mod tests;

#[cfg(test)]
mod removed_beside_test_tests;

#[cfg(test)]
mod source_currentness_tests;
