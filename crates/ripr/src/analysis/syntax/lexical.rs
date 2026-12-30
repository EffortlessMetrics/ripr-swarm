use crate::analysis::facts::{
    FileFacts, FunctionFact, FunctionSourceRole, SharedFactSlice, SourceText, TestFact,
};
use crate::analysis::rust_index::{
    extract_assertions_in, extract_call_facts, extract_literal_facts, extract_return_facts,
};
use crate::domain::SymbolId;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{LexicalRustSyntaxAdapter, RustSyntaxAdapter, SyntaxNodeFact, TextRange};

impl RustSyntaxAdapter for LexicalRustSyntaxAdapter {
    fn summarize_file(&self, path: &Path, text: &str) -> Result<FileFacts, String> {
        Ok(summarize_file_lexically(
            path.to_path_buf(),
            text.to_string(),
        ))
    }

    fn changed_nodes(
        &self,
        functions: crate::analysis::facts::FactSlice<'_, crate::analysis::facts::FunctionFact>,
        ranges: &[TextRange],
    ) -> Vec<SyntaxNodeFact> {
        owner_changed_nodes(functions, ranges)
    }
}

pub(crate) fn summarize_file_lexically(path: PathBuf, text: String) -> FileFacts {
    let source: Arc<str> = Arc::from(text.as_str());
    // Built on the first assertion that needs it, then shared by the file.
    let file_decls = crate::analysis::extract::LazyDecls::new(&text);
    let opaque = crate::analysis::extract::property_macros::opaque_property_macros(&text);
    let mut unresolved_property_macros = Vec::new();
    let mut previous_offset = 0;
    let mut macro_line = 1;
    for item in &opaque {
        macro_line += text[previous_offset..item.range.start]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        previous_offset = item.range.start;
        unresolved_property_macros.push(crate::analysis::facts::UnresolvedPropertyMacroFact {
            name: item.name.to_string(),
            line: macro_line,
            mentioned_identifiers: crate::analysis::extract::property_macros::mentioned_identifiers(
                &text[item.body_start..item.range.end],
            ),
            binding_only_identifiers: Vec::new(),
        });
    }
    // Only macro-bearing fallback files need offsets; ordinary fallback keeps
    // its previous allocation path. The source itself is never overlaid.
    let line_starts = if opaque.is_empty() {
        Vec::new()
    } else {
        let mut offset = 0;
        text.split_inclusive('\n')
            .map(|line| {
                let start = offset;
                offset += line.len();
                start
            })
            .collect::<Vec<_>>()
    };
    let lines: Vec<&str> = text.lines().collect();
    // Braces inside string literals and comments must not move a body's end:
    // `"hello {"` opened a body that ran to the end of the file, which then
    // was re-parsed for every seam and oracle (#11895). The mask preserves
    // length and newlines, so its lines align with `lines`.
    let masked = crate::analysis::extract::mask_comments_and_strings(&text);
    let masked_lines: Vec<&str> = masked.lines().collect();
    let brace_lines: &[&str] = if masked_lines.len() == lines.len() {
        &masked_lines
    } else {
        &lines
    };
    let mut functions = Vec::new();
    let mut tests = Vec::new();
    let mut file_returns = Vec::new();
    let mut file_literals = Vec::new();
    let mut pending_test = false;
    let mut i = 0usize;

    while i < lines.len() {
        // Attributes and function starts are read from the masked line, so a
        // `fn decoy() {` or `#[test]` inside a string literal or comment is
        // not a declaration whose masked braces would then swallow the next
        // real function.
        let trimmed = brace_lines[i].trim();
        let first_token = line_starts
            .get(i)
            .map(|start| start + lines[i].len() - lines[i].trim_start().len());
        if first_token.is_some_and(|offset| opaque.iter().any(|item| item.range.contains(&offset)))
        {
            pending_test = false;
            i += 1;
            continue;
        }
        if trimmed_declares_test_attribute(trimmed, "test")
            || trimmed_declares_test_attribute(trimmed, "tokio::test")
            || trimmed_declares_test_attribute(trimmed, "async_std::test")
            || trimmed_declares_test_attribute(trimmed, "actix_rt::test")
            || trimmed_declares_test_attribute(trimmed, "actix_web::test")
            || trimmed_declares_test_attribute(trimmed, "test_log::test")
            || trimmed.starts_with("#[rstest")
        {
            pending_test = true;
            i += 1;
            continue;
        }
        if pending_test && trimmed.starts_with("#[") {
            i += 1;
            continue;
        }
        if pending_test && trimmed.is_empty() {
            i += 1;
            continue;
        }

        if let Some(name) = function_name(trimmed) {
            let start_line = i + 1;
            let (end_line, body) = collect_function_body(&lines, brace_lines, i);
            let calls = extract_call_facts(&body, start_line);
            let returns = extract_return_facts(&body, start_line);
            let literals = extract_literal_facts(&body, start_line);
            // Lexical bodies rejoin line slices with `\n`, so they are not
            // verbatim substrings (line endings); both facts share one
            // owned copy instead of the file allocation.
            let linked_body = SourceText::owned(body.as_str());
            file_returns.extend(returns.clone());
            file_literals.extend(literals.clone());
            let shared_calls = SharedFactSlice::from_vec(calls.clone());
            let shared_literals = SharedFactSlice::from_vec(literals.clone());
            let function = FunctionFact {
                // Same stable projection as the parser producer: lossy
                // display would merge distinct raw-byte filenames in the
                // shared FunctionFact.id namespace (#3609).
                id: SymbolId(format!(
                    "{}::{name}",
                    crate::analysis::stable_path_text(path.as_path())
                )),
                name: name.clone(),
                file: path.clone(),
                start_line,
                end_line,
                body: linked_body.clone(),
                calls: shared_calls.clone(),
                returns: returns.clone(),
                literals: shared_literals.clone(),
                // Lexical fallback: the scanner only sees exact test-defining
                // attribute prefixes, so it grants the executable-test role
                // and never a cfg-test-module membership. The parser-fallback
                // provenance stays on `FileFacts::used_lexical_fallback`.
                source_role: if pending_test {
                    FunctionSourceRole::TestAttribute
                } else {
                    FunctionSourceRole::Production
                },
                // Lexical fallback path: no parser, no AST attrs
                // iterator, so attrs stay empty. Value-extraction-v2's
                // rstest support is parser-only.
                attrs: crate::analysis::facts::SharedFactSlice::empty(),
                impl_attrs: Vec::new(),
                // #3727 Slice A: shadow facts are parser-only, mirroring
                // probe_shapes. Consumers route this file's shadow decisions
                // through the lexical scanners because
                // `used_lexical_fallback` is true — the flag, not the
                // emptiness, is the discriminator.
                nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                // #4478: the item container is parser-only; `Unknown` makes
                // every consumer that needs it fail closed.
                item: crate::analysis::facts::FunctionItemFact::default(),
                // No parser: where the `fn` sits is not established (#4558).
                impl_context: crate::analysis::facts::FunctionImplContext::Unknown,
            };
            if pending_test {
                tests.push(TestFact {
                    name: name.clone(),
                    file: path.clone(),
                    start_line,
                    end_line,
                    body: linked_body,
                    calls: shared_calls,
                    assertions: property_safe_lexical_assertions(&body, start_line, &file_decls),
                    literals: shared_literals,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    // Parser-only shadow facts (#3727 Slice A): empty under
                    // the lexical fallback, like `FunctionFact` above.
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    generated: None,
                });
            }
            functions.push(function);
            pending_test = false;
            i = end_line;
            continue;
        }

        if !trimmed.is_empty() {
            pending_test = false;
        }
        i += 1;
    }

    file_returns.sort_by(|a, b| a.line.cmp(&b.line).then(a.text.cmp(&b.text)));
    file_returns.dedup_by(|a, b| a.line == b.line && a.text == b.text);
    file_literals.sort_by(|a, b| a.line.cmp(&b.line).then(a.value.cmp(&b.value)));
    file_literals.dedup_by(|a, b| a.line == b.line && a.value == b.value);

    FileFacts {
        path,
        functions,
        tests,
        returns: file_returns,
        literals: file_literals,
        // probe_shapes is intentionally empty: shape extraction is parser-only.
        // Files summarized by the lexical adapter will not produce
        // parser-derived probe families (ErrorPath, MatchArm, etc.), so the
        // downstream classifier under-credits them (#2698).
        probe_shapes: Vec::new(),
        // This function IS the lexical fallback; the flag is honest regardless
        // of whether the caller is the adapter dispatcher or a direct test.
        used_lexical_fallback: true,
        // The lexical fallback cannot see module declarations without a
        // parse; out-of-line test modules under fallback files keep the
        // fail-closed standalone roles (#3533).
        module_declarations: Vec::new(),
        unresolved_property_macros,
        verus_guard_facts: crate::analysis::verus::verus_guard_facts(source.as_ref()),
        role_provenance: super::super::facts::SourceRoleProvenance::default(),
        source,
        item_scopes: None,
        macro_candidates: None,
        external_docs: None,
        constant_syntax: None,
    }
}

/// Opaque property bodies cannot manufacture lexical assertion oracles.
fn property_safe_lexical_assertions(
    body: &str,
    start_line: usize,
    decls: &crate::analysis::extract::LazyDecls,
) -> Vec<crate::analysis::facts::OracleFact> {
    let macros = crate::analysis::extract::property_macros::opaque_property_macros(body);
    if macros.is_empty() {
        return extract_assertions_in(body, start_line, decls);
    }
    let mut previous_offset = 0;
    let mut line = start_line;
    let mut assertions = Vec::new();
    for (offset, part) in
        crate::analysis::extract::property_macros::outside_property_macros(body, &macros)
    {
        line += body[previous_offset..offset]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        previous_offset = offset;
        assertions.extend(extract_assertions_in(part, line, decls));
    }
    assertions
}

fn owner_changed_nodes(
    functions: crate::analysis::facts::FactSlice<'_, crate::analysis::facts::FunctionFact>,
    ranges: &[TextRange],
) -> Vec<SyntaxNodeFact> {
    let mut nodes = Vec::new();
    for range in ranges {
        let mut owners = functions
            .iter()
            .filter(|function| {
                ranges_overlap(
                    range.start_line,
                    range.end_line,
                    function.start_line,
                    function.end_line,
                )
            })
            .collect::<Vec<_>>();
        owners.sort_by(|left, right| {
            function_span(left)
                .cmp(&function_span(right))
                .then(right.start_line.cmp(&left.start_line))
                .then(left.id.0.cmp(&right.id.0))
        });
        if let Some(function) = owners.first() {
            nodes.push(SyntaxNodeFact {
                file: function.file.clone(),
                kind: if function.source_role.is_evidence_role() {
                    "test_function".to_string()
                } else {
                    "function".to_string()
                },
                start_line: function.start_line,
                end_line: function.end_line,
                text: function.body.to_string(),
                owner: Some(function.id.clone()),
            });
        }
    }
    nodes.sort_by(|left, right| {
        left.file
            .cmp(&right.file)
            .then(left.start_line.cmp(&right.start_line))
            .then(left.end_line.cmp(&right.end_line))
            .then(left.kind.cmp(&right.kind))
            .then(left.owner.cmp(&right.owner))
    });
    nodes.dedup_by(|left, right| {
        left.file == right.file
            && left.start_line == right.start_line
            && left.end_line == right.end_line
            && left.kind == right.kind
            && left.owner == right.owner
    });
    nodes
}

fn function_span(function: &FunctionFact) -> usize {
    function.end_line.saturating_sub(function.start_line)
}

fn ranges_overlap(
    left_start: usize,
    left_end: usize,
    right_start: usize,
    right_end: usize,
) -> bool {
    left_start <= right_end && right_start <= left_end
}

fn trimmed_declares_test_attribute(trimmed: &str, path: &str) -> bool {
    let compact = attribute_source_compact(trimmed.trim());
    ["#[", "#[::"].into_iter().any(|prefix| {
        let head = format!("{prefix}{path}]");
        compact == head || compact.starts_with(&format!("{prefix}{path}("))
    })
}

fn attribute_source_compact(source: &str) -> String {
    let mut compact = String::new();
    let mut chars = source.chars().peekable();
    let mut in_block = false;
    while let Some(ch) = chars.next() {
        if in_block {
            if ch == '*' && chars.peek() == Some(&'/') {
                chars.next();
                in_block = false;
            }
            continue;
        }
        if ch.is_whitespace() {
            continue;
        }
        if ch == '/' && chars.peek() == Some(&'*') {
            chars.next();
            in_block = true;
            continue;
        }
        if ch == '/' && chars.peek() == Some(&'/') {
            break;
        }
        compact.push(ch);
    }
    compact
}

fn function_name(trimmed: &str) -> Option<String> {
    let mut cleaned = trimmed;
    if let Some(rest) = cleaned.strip_prefix("pub(crate) ") {
        cleaned = rest;
    } else if let Some(rest) = cleaned.strip_prefix("pub ") {
        cleaned = rest;
    }
    if let Some(rest) = cleaned.strip_prefix("async ") {
        cleaned = rest;
    }
    let cleaned = cleaned.strip_prefix("fn ")?;
    let mut name = String::new();
    for ch in cleaned.chars() {
        if crate::analysis::is_name_letter(ch) || ch == '_' {
            name.push(ch);
        } else {
            break;
        }
    }
    if name.is_empty() { None } else { Some(name) }
}

/// The body of the function opening at `lines[start]`, ending where its
/// braces balance. `brace_lines` is the same text with comments and string
/// contents blanked; only it is counted for braces.
fn collect_function_body(lines: &[&str], brace_lines: &[&str], start: usize) -> (usize, String) {
    let mut body = String::new();
    let mut depth = 0isize;
    let mut saw_open = false;
    let mut end = start + 1;

    for (idx, line) in lines.iter().enumerate().skip(start) {
        body.push_str(line);
        body.push('\n');
        for ch in brace_lines[idx].chars() {
            if ch == '{' {
                depth += 1;
                saw_open = true;
            } else if ch == '}' {
                depth -= 1;
            }
        }
        end = idx + 1;
        if saw_open && depth <= 0 {
            break;
        }
    }

    (end, body)
}

#[cfg(test)]
mod tests;
