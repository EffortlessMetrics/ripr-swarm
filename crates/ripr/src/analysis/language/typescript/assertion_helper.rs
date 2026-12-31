//! RIPR-SPEC-0243 decision 19: a same-file assertion helper called with plain
//! arguments.
//!
//! `function checkWrites(stats, want) { assert.equal(stats.writes, want); }`
//! holds the assertion, so the test that calls `checkWrites(stats, 2)` has none
//! the extractor can see. Rather than model parameter binding, each eligible
//! call is replaced, on its own line, by the helper's one assertion with each
//! parameter renamed to its argument, and the unchanged extractor runs on that
//! source, keeping every binding, oracle and admission gate in force. The
//! conditions below keep the replacement a plain renaming; anything else
//! leaves the call as written.

use super::named_helper::{NamedHelper, named_helper};
use super::suite_factory::code_bytes;
use super::tests_extract::{identifier_occurrences, word_occurrences};
use oxc_ast::ast::{BindingIdentifier, Expression, Statement};
use oxc_ast_visit::Visit;
use std::collections::BTreeMap;

/// Calls replaced per file.
const MAX_REPLACEMENTS: usize = 16;

struct Helper<'a> {
    name: String,
    params: Vec<String>,
    /// The one assertion, without its `;`, on a single line.
    body: &'a str,
    declaration: std::ops::Range<usize>,
}

/// The source with each eligible helper call replaced, or `None` when nothing
/// is. Line numbers are unchanged: a call and its replacement are one line.
pub(crate) fn expand_assertion_helpers(program: &[Statement<'_>], source: &str) -> Option<String> {
    expand(program, source).map(|(expanded, _)| expanded)
}

/// [`expand_assertion_helpers`] with the declaration of every replaced helper
/// blanked: no call of it remains, so it is dead text. `None` when nothing is
/// replaced or a declaration is not found exactly once.
pub(crate) fn expanded_source_without_helpers(
    program: &[Statement<'_>],
    source: &str,
) -> Option<String> {
    let (mut expanded, declarations) = expand(program, source)?;
    for declaration in declarations {
        let text = source.get(declaration)?;
        let mut found = expanded.match_indices(text);
        let (Some((start, _)), None) = (found.next(), found.next()) else {
            return None;
        };
        let blank: String = text
            .bytes()
            .map(|byte| if byte == b'\n' { '\n' } else { ' ' })
            .collect();
        expanded.replace_range(start..start + text.len(), &blank);
    }
    Some(expanded)
}

/// The expanded source and the declaration of each helper it replaced.
fn expand(
    program: &[Statement<'_>],
    source: &str,
) -> Option<(String, Vec<std::ops::Range<usize>>)> {
    if source.contains("\\u") {
        return None;
    }
    let mut declarations = Vec::new();
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut bindings = Bindings::default();
    for stmt in program {
        let Some(helper) = named_helper(stmt).and_then(|helper| helper_of(&helper, source)) else {
            continue;
        };
        let mentions: Vec<usize> = word_occurrences(source, &helper.name)
            .filter(|at| !helper.declaration.contains(at))
            .collect();
        if bindings.0.is_empty() {
            for stmt in program {
                bindings.visit_statement(stmt);
            }
        }
        let replacements: Vec<(usize, usize, String)> = mentions
            .iter()
            .filter_map(|at| replacement(&helper, source, *at, &bindings))
            .collect();
        // Every mention is a call this module replaces: no alias, export or
        // call from another position.
        if mentions.is_empty() || replacements.len() != mentions.len() {
            continue;
        }
        if edits.len() + replacements.len() > MAX_REPLACEMENTS {
            break;
        }
        edits.extend(replacements);
        declarations.push(helper.declaration);
    }
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|(at, _, _)| std::cmp::Reverse(*at));
    let mut expanded = source.to_string();
    for (start, end, text) in edits {
        expanded.replace_range(start..end, &text);
    }
    Some((expanded, declarations))
}

fn helper_of<'a>(helper: &NamedHelper<'_, '_>, source: &'a str) -> Option<Helper<'a>> {
    let body = helper.body;
    if helper.params.rest.is_some() || !body.directives.is_empty() || body.statements.len() != 1 {
        return None;
    }
    let params = helper
        .params
        .items
        .iter()
        .map(|param| {
            if param.initializer.is_some() {
                return None;
            }
            super::owners::binding_identifier_name(&param.pattern).map(str::to_string)
        })
        .collect::<Option<Vec<_>>>()?;
    if params
        .iter()
        .enumerate()
        .any(|(at, param)| params[..at].contains(param))
    {
        return None;
    }
    let Statement::ExpressionStatement(statement) = &body.statements[0] else {
        return None;
    };
    if !matches!(statement.expression, Expression::CallExpression(_)) {
        return None;
    }
    let text = source
        .get(statement.span.start as usize..statement.span.end as usize)?
        .trim_end_matches(';')
        .trim();
    (!text.contains('\n')).then_some(Helper {
        name: helper.name.to_string(),
        params,
        body: text,
        declaration: helper.declaration.clone(),
    })
}

/// `(start, end, text)` replacing the call at `at` with the renamed assertion.
fn replacement(
    helper: &Helper<'_>,
    source: &str,
    at: usize,
    bindings: &Bindings,
) -> Option<(usize, usize, String)> {
    let before = source[..at].trim_end();
    if !(before.is_empty() || before.ends_with([';', '{', '}'])) {
        return None;
    }
    let args_start = at + helper.name.len();
    let rest = source[args_start..].strip_prefix('(')?;
    let close = rest.find(')')?;
    let arguments = &rest[..close];
    if arguments.contains(['\n', '"', '\'', '`', '(', '[', '{']) {
        return None;
    }
    let end = args_start + 1 + close + 1;
    if !source[end..].trim_start().starts_with(';') {
        return None;
    }
    let arguments: Vec<&str> = if arguments.trim().is_empty() {
        Vec::new()
    } else {
        arguments.split(',').map(str::trim).collect()
    };
    if arguments.len() != helper.params.len() {
        return None;
    }
    let body = helper.body;
    let code = code_bytes(body)?;
    // The renamed assertion runs at the call site, so a free name (a module
    // constant) must not be bound a second time where a local could shadow it.
    if free_identifiers(body, &code, &helper.params)
        .iter()
        .any(|name| bindings.0.get(name).is_some_and(|times| *times > 1))
    {
        return None;
    }
    let mut edits: Vec<(usize, usize, &str)> = Vec::new();
    for (param, argument) in helper.params.iter().zip(&arguments) {
        let identifier = argument
            .chars()
            .all(|c| c == '_' || c == '$' || crate::analysis::is_name_letter(c))
            && !argument.starts_with(|c: char| c.is_ascii_digit());
        let number = !argument.is_empty()
            && argument.chars().all(|c| c.is_ascii_digit())
            && !(argument.len() > 1 && argument.starts_with('0'));
        if !identifier && !number {
            return None;
        }
        if argument != param && word_occurrences(body, argument).next().is_some() {
            return None;
        }
        let hits: Vec<usize> = word_occurrences(body, param).collect();
        if hits.len() != identifier_occurrences(body, param).count()
            || hits.iter().any(|hit| !code[*hit])
        {
            return None;
        }
        for hit in hits {
            let lead = body[..hit].trim_end();
            let after = body[hit + param.len()..].trim_start();
            let member_base = after.starts_with('.') && !after.starts_with("..");
            let plain = lead.ends_with(['(', ','])
                && (member_base && identifier || after.starts_with([',', ')']));
            if !plain {
                return None;
            }
            edits.push((hit, hit + param.len(), argument));
        }
    }
    edits.sort_by_key(|(at, _, _)| std::cmp::Reverse(*at));
    let mut text = body.to_string();
    for (start, end, replacement) in edits {
        text.replace_range(start..end, replacement);
    }
    Some((at, end, text))
}

/// Identifiers in `body` that are neither parameters, member names, nor the
/// call's own callee chain root. `code` marks the bytes outside text.
fn free_identifiers(body: &str, code: &[bool], params: &[String]) -> Vec<String> {
    // A word of a string names nothing, unless a template can read it.
    let interpolates = body.contains("${");
    let mut names = Vec::new();
    let mut word = String::new();
    let flush = |word: &mut String, end: usize, names: &mut Vec<String>| {
        if word.is_empty() {
            return;
        }
        let start = end - word.len();
        let before = body[..start].trim_end();
        let member = before.ends_with('.') && !before.ends_with("...");
        let text = !interpolates && code.get(start) == Some(&false);
        let numeric = word.starts_with(|c: char| c.is_ascii_digit());
        if !member && !numeric && !text && !params.contains(word) && !names.contains(word) {
            names.push(word.clone());
        }
        word.clear();
    };
    for (at, c) in body.char_indices() {
        if c == '_' || c == '$' || crate::analysis::is_name_letter(c) {
            word.push(c);
        } else {
            flush(&mut word, at, &mut names);
        }
    }
    flush(&mut word, body.len(), &mut names);
    names
}

/// How often the file binds each name: by a declaration, an import, a
/// parameter or a destructuring pattern.
#[derive(Default)]
struct Bindings(BTreeMap<String, usize>);

impl<'a> Visit<'a> for Bindings {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        *self.0.entry(id.name.to_string()).or_default() += 1;
    }
}

#[cfg(test)]
mod tests;
