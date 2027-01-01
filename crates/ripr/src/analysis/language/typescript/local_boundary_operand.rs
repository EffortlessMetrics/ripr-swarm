//! A changed comparison that reads a local of the owner (#20482).
//!
//! `if (word.length === 0)` where `let word = ""` is filled by a loop has no
//! call argument that equals the boundary, so asking for one sends the reader
//! after a test ripr can never read. The advice then names the local and says
//! what ripr does not follow. Wording only: no class or stage changes. A
//! parameter of a function inside the owner reads the same way (#23009).

mod inner_parameter;

use super::mock_payload_guard::owner_body_from_mask;
use super::probe_shape::{
    TsBoundaryComparison, typescript_boundary_comparison_parts, typescript_boundary_discriminator,
};
use super::related_tests::{
    BodyWalkEvent, declaration_line_declarators, declaration_scope_binds, has_call_boundary,
    header_declares_identifier, is_javascript_identifier_char, walk_body_lexical,
};
use super::{TypeScriptOwner, ts_mask_literals_and_comments};

/// A changed comparison that reads `local`, with the boundary value when the
/// edit has one (`word.length == 1`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LocalComparison {
    local: String,
    boundary: Option<String>,
    /// `local` is a parameter of a function inside the owner.
    inner_parameter: bool,
}

/// The changed line's number and text, and the old line that may hold the
/// comparison instead.
type ComparisonSite<'a> = (usize, &'a str, Option<(usize, &'a str)>);

impl LocalComparison {
    /// The comparison the selected `boundary_text` names, or, when the edit
    /// changes both the operator and the constant (`at !== -1` to `at > 0`)
    /// and so names no boundary, the one comparison of the changed line.
    pub(crate) fn read(
        boundary_text: &str,
        old_line: Option<&str>,
        line: &str,
        owner: &TypeScriptOwner,
        comparison_line: usize,
    ) -> Option<Self> {
        let alternate = comparison_alternate_site(owner, comparison_line, old_line);
        let at = (comparison_line, line, alternate);
        if let Some(boundary) = typescript_boundary_discriminator(boundary_text) {
            return Self::of(boundary.clone(), Some(boundary), owner, at);
        }
        let compared = sole_compared_operand(old_line?, line)?;
        Self::of(format!("{compared} == 0"), None, owner, at)
    }

    fn of(
        operands: String,
        boundary: Option<String>,
        owner: &TypeScriptOwner,
        (line, text, alternate): ComparisonSite<'_>,
    ) -> Option<Self> {
        let computed = boundary_local(&operands, owner, line, text, alternate);
        let inner_parameter = computed.is_none();
        let local = match computed {
            Some(local) => local,
            None => boundary_inner_parameter(&operands, owner, line, text, alternate)?,
        }
        .to_string();
        Some(Self {
            local,
            boundary,
            inner_parameter,
        })
    }

    /// Whether the owner computes the value itself, so that an input of the
    /// owner may lead to it.
    pub(crate) fn is_computed_local(&self) -> bool {
        !self.inner_parameter
    }

    /// The fact the repair-packet projection reads.
    pub(crate) fn evidence_line(&self) -> String {
        let fact = if self.inner_parameter {
            "typescript_boundary_inner_parameter"
        } else {
            "typescript_boundary_local"
        };
        format!("{fact}: {}", self.local)
    }

    /// The missing line.
    pub(crate) fn limitation(&self, owner_name: &str) -> String {
        let local = &self.local;
        let origin = if self.inner_parameter {
            format!("a parameter of a function inside `{owner_name}`")
        } else {
            format!("which `{owner_name}` sets itself")
        };
        match &self.boundary {
            Some(boundary) => format!(
                "Related tests reach `{owner_name}` with a strong oracle, but the changed predicate boundary `{boundary}` reads `{local}`, {origin}; ripr does not follow it back to a call argument, so it cannot say whether a test reaches that boundary."
            ),
            None => format!(
                "Related tests reach `{owner_name}` with a strong oracle, but the changed comparison reads `{local}`, {origin}; ripr does not follow it back to a call argument, so it cannot say whether a test takes a different branch."
            ),
        }
    }

    /// The next step.
    pub(crate) fn next_step(&self, owner_name: &str) -> String {
        let local = &self.local;
        let input = match &self.boundary {
            Some(boundary) => format!("makes `{boundary}` true at the changed line"),
            None => {
                format!("gives `{local}` a value the old and the new comparison treat differently")
            }
        };
        let origin = if self.inner_parameter {
            format!("`{local}` is a parameter of a function inside `{owner_name}`")
        } else {
            format!("`{owner_name}` sets `{local}` itself")
        };
        format!(
            "TypeScript preview advisory: {origin}, so ripr cannot tell which input {input}. Check whether an existing test already uses such an input; if none does, add one with an exact assertion on the result. Confirm it by running the test against the old and the new code: ripr may keep reporting this change after that test is added. No repair packet is emitted."
        )
    }
}

/// Whether an argument is written out: no spread, and no name that ripr would
/// have to follow. A word inside a string is no name, and neither is the key
/// of an object literal (`{ size: 2 }`).
pub(crate) fn spells_its_value(argument: &str) -> bool {
    let code = ts_mask_literals_and_comments(argument);
    if code.contains("...") || code.contains("=>") || code.contains('?') || code.contains('`') {
        return false;
    }
    let mut rest = code.as_str();
    while let Some(start) = rest.find(is_javascript_identifier_char) {
        let from = &rest[start..];
        let end = from
            .find(|ch| !is_javascript_identifier_char(ch))
            .unwrap_or(from.len());
        let (word, after) = from.split_at(end);
        let written = word.starts_with(|ch: char| ch.is_ascii_digit())
            || matches!(word, "true" | "false" | "null" | "undefined")
            || after.trim_start().starts_with(':');
        if !written {
            return false;
        }
        rest = after;
    }
    true
}

/// How many readable checks the fact spells out.
const NAMED_CHECKS: usize = 3;

/// The fact that counts the lines `sites` holding readable checks and gives the
/// first few: `sites` comes closest test file first, and a file's last lines go
/// first, since a follow-up test is usually added at the end. Any of them may
/// be the one that notices the change.
pub(crate) fn readable_checks_line(sites: &[String]) -> Option<String> {
    if sites.is_empty() {
        return None;
    }
    let file = |site: &str| site.rsplit_once(':').map(|(file, _)| file.to_string());
    let mut files = Vec::new();
    for site in sites {
        let file = file(site);
        if !files.contains(&file) {
            files.push(file);
        }
    }
    let named: Vec<&str> = files
        .iter()
        .flat_map(|named| sites.iter().rev().filter(move |site| file(site) == *named))
        .take(NAMED_CHECKS)
        .map(String::as_str)
        .collect();
    Some(format!(
        "typescript_boundary_local_checks: {} at {}",
        sites.len(),
        named.join(", ")
    ))
}

/// The left operand both lines compare, when each holds one comparison and no
/// other condition, and nothing before that operand changed.
fn sole_compared_operand(old: &str, new: &str) -> Option<String> {
    let left = |line: &str| {
        if ["&&", "||", "?"].iter().any(|joiner| line.contains(joiner)) {
            return None;
        }
        match typescript_boundary_comparison_parts(line)? {
            TsBoundaryComparison::Operands { left, .. } => {
                let before = line.split_once(left.as_str())?.0.trim().to_string();
                Some((before, left))
            }
            TsBoundaryComparison::Kind(_) => None,
        }
    };
    let old_pair = left(old)?;
    match left(new) {
        Some(new_pair) => (old_pair == new_pair).then_some(new_pair.1),
        None if !line_has_comparison(new) => Some(old_pair.1),
        None => None,
    }
}

fn line_has_comparison(line: &str) -> bool {
    if ["&&", "||", "?"].iter().any(|joiner| line.contains(joiner)) {
        return true;
    }
    typescript_boundary_comparison_parts(line).is_some()
}

/// The local of `owner` that an operand of `boundary` (`word.length == 1`)
/// reads. `None` for a `typeof` test, a parameter, an owner whose signature
/// cannot be read, a name the owner does not declare with `const`, `let`
/// or `var`, and a `const` that only renames a parameter or holds a
/// number, which the boundary witness may follow.
/// When the candidate line no longer contains the comparison (for example a
/// removed `if`), `alternate_comparison` is the old changed line that still
/// holds the operand use for scope.
pub(crate) fn boundary_local<'a>(
    boundary: &'a str,
    owner: &TypeScriptOwner,
    comparison_line: usize,
    comparison_line_text: &str,
    alternate_comparison: Option<(usize, &str)>,
) -> Option<&'a str> {
    if boundary.starts_with("typeof ") {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let (left, right) = boundary.split_once(" == ")?;
    let code = ts_mask_literals_and_comments(source);
    let params = match owner.arity {
        Some(_) => owner.params.clone(),
        None => signature_names(&code)?,
    };
    [left, right]
        .into_iter()
        .filter_map(leading_identifier)
        .find(|name| {
            !params.iter().any(|param| param == name)
                && comparison_local_use_offset(
                    owner,
                    comparison_line,
                    comparison_line_text,
                    alternate_comparison,
                    name,
                )
                .is_some_and(|use_offset| {
                    declared_as_computed_local(source, name, &params, use_offset)
                })
        })
}

/// The parameter of a function inside `owner` that an operand of `boundary`
/// reads (`kind` in `function make() { function match(kind) { ... } }`). No
/// call argument of the owner is that parameter (#23009).
fn boundary_inner_parameter<'a>(
    boundary: &'a str,
    owner: &TypeScriptOwner,
    comparison_line: usize,
    comparison_line_text: &str,
    alternate_comparison: Option<(usize, &str)>,
) -> Option<&'a str> {
    if boundary.starts_with("typeof ") {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let body = owner_body_from_mask(source)?;
    let body_start = source.len().saturating_sub(body.len());
    let (left, right) = boundary.split_once(" == ")?;
    [left, right]
        .into_iter()
        .filter_map(leading_identifier)
        .find(|name| {
            comparison_local_use_offset(
                owner,
                comparison_line,
                comparison_line_text,
                alternate_comparison,
                name,
            )
            .is_some_and(|offset| {
                inner_parameter::reads_inner_parameter(
                    &owner.file,
                    source,
                    name,
                    body_start + offset,
                )
            })
        })
}

fn comparison_alternate_site<'a>(
    owner: &TypeScriptOwner,
    comparison_line: usize,
    old_line: Option<&'a str>,
) -> Option<(usize, &'a str)> {
    let old = old_line?;
    let line = owner
        .source_text
        .as_deref()
        .map_or(comparison_line, |source| {
            if matching_owner_lines(source, old) != 1 {
                return comparison_line;
            }
            comparison_line_for_owner_text(owner, source, old)
                .filter(|&found| found == comparison_line)
                .unwrap_or(comparison_line)
        });
    Some((line, old))
}

fn matching_owner_lines(source: &str, line_text: &str) -> usize {
    let needle = line_text.trim_end_matches('\r');
    source
        .lines()
        .filter(|line| line.trim_end_matches('\r') == needle)
        .count()
}

fn comparison_line_for_owner_text(
    owner: &TypeScriptOwner,
    source: &str,
    line_text: &str,
) -> Option<usize> {
    let needle = line_text.trim_end_matches('\r');
    source.lines().enumerate().find_map(|(index, line)| {
        (line.trim_end_matches('\r') == needle).then_some(owner.source_start_line() + index)
    })
}

fn owner_line_text_at(owner: &TypeScriptOwner, comparison_line: usize) -> Option<String> {
    let source = owner.source_text.as_deref()?;
    let line_index = comparison_line.checked_sub(owner.source_start_line())?;
    let line_byte = source_line_byte_offset(source, line_index)?;
    source
        .get(line_byte..)
        .and_then(|tail| tail.split('\n').next())
        .map(|line| line.trim_end_matches('\r').to_string())
}

/// Every name in the parameter list of masked `code`, for an owner whose
/// parameters are not a plain list: `(...parts: string[])`, `({ a, b = 1 })`
/// (#22023). Type names come along, which only keeps the old reading. `None`
/// when the first parenthesis may not open the list: a computed key, a
/// decorator or an unclosed type parameter list stands before it.
fn signature_names(code: &str) -> Option<Vec<String>> {
    let (before, after) = code.split_once('(')?;
    let name = match before.split_once('<') {
        Some((name, types)) => {
            let open = 1 + types.matches('<').count();
            if !types.trim_end().ends_with('>') || types.matches('>').count() != open {
                return None;
            }
            name
        }
        None => before,
    };
    if !name.chars().all(|ch| {
        is_javascript_identifier_char(ch) || ch.is_whitespace() || matches!(ch, '*' | '#')
    }) {
        return None;
    }
    let mut depth = 1usize;
    let end = after.find(|ch: char| {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        depth == 0
    })?;
    Some(
        after[..end]
            .split(|ch: char| !is_javascript_identifier_char(ch))
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// The identifier `operand` starts with: `word` in `word.length`.
fn leading_identifier(operand: &str) -> Option<&str> {
    let operand = operand.trim_start_matches(['(', '!', ' ']);
    let end = operand
        .find(|ch| !is_javascript_identifier_char(ch))
        .unwrap_or(operand.len());
    let name = &operand[..end];
    (!name.is_empty() && !name.starts_with(|ch: char| ch.is_ascii_digit())).then_some(name)
}

/// Byte offset within the owner's body of a use of `identifier` on the changed
/// comparison line.
fn comparison_local_use_offset(
    owner: &TypeScriptOwner,
    comparison_line: usize,
    comparison_line_text: &str,
    alternate_comparison: Option<(usize, &str)>,
    identifier: &str,
) -> Option<usize> {
    if let Some(offset) = use_offset_on_comparison_line(
        owner,
        comparison_line,
        comparison_line_text,
        identifier,
        false,
    ) {
        return Some(offset);
    }
    let candidate = owner_line_text_at(owner, comparison_line)?;
    if line_has_comparison(&candidate) {
        if candidate.trim_end() != comparison_line_text.trim_end()
            && let Some(offset) =
                use_offset_on_comparison_line(owner, comparison_line, &candidate, identifier, false)
        {
            return Some(offset);
        }
        return None;
    }
    if line_has_comparison(comparison_line_text)
        && let Some(offset) = use_offset_on_comparison_line(
            owner,
            comparison_line,
            comparison_line_text,
            identifier,
            true,
        )
    {
        return Some(offset);
    }
    let (line, text) = alternate_comparison?;
    if line != comparison_line {
        let candidate = owner_line_text_at(owner, line)?;
        if line_has_comparison(&candidate) {
            return None;
        }
    }
    use_offset_on_comparison_line(owner, line, text, identifier, true)
}

fn use_offset_on_comparison_line(
    owner: &TypeScriptOwner,
    comparison_line: usize,
    comparison_line_text: &str,
    identifier: &str,
    removed_comparison: bool,
) -> Option<usize> {
    let source = owner.source_text.as_deref()?;
    let body = owner_body_from_mask(source)?;
    let body_start = source.len().saturating_sub(body.len());
    let line_index = comparison_line.checked_sub(owner.source_start_line())?;
    let line_byte = source_line_byte_offset(source, line_index)?;
    let line_text = source
        .get(line_byte..)
        .and_then(|tail| tail.split('\n').next())?;
    let matches = line_text.trim_end_matches('\r') == comparison_line_text.trim_end_matches('\r');
    let scan_text = if matches {
        line_text
    } else if removed_comparison {
        comparison_line_text
    } else {
        return None;
    };
    identifier_use_offset_on_line(scan_text, line_byte, body_start, identifier)
}

fn identifier_use_offset_on_line(
    line_text: &str,
    line_byte: usize,
    body_start: usize,
    identifier: &str,
) -> Option<usize> {
    let mut from = 0usize;
    while let Some(rel) = line_text[from..].find(identifier) {
        let at = from + rel;
        let global = line_byte + at;
        if global >= body_start {
            let in_body = global - body_start;
            if has_call_boundary(line_text, at)
                && line_text[at + identifier.len()..]
                    .chars()
                    .next()
                    .is_none_or(|ch| !is_javascript_identifier_char(ch))
            {
                return Some(in_body);
            }
        }
        from = at + identifier.len();
    }
    None
}

fn source_line_byte_offset(source: &str, line_index_0based: usize) -> Option<usize> {
    if line_index_0based == 0 {
        return Some(0);
    }
    source
        .match_indices('\n')
        .nth(line_index_0based - 1)
        .map(|(offset, _)| offset + 1)
}

/// Whether the owner body declares `name` with `const`, `let` or `var`, gives it
/// a value other than a renamed parameter or a number, and that declaration is
/// in lexical scope at `use_offset` in the masked body.
fn declared_as_computed_local(
    owner_source: &str,
    name: &str,
    params: &[String],
    use_offset: usize,
) -> bool {
    let Some(body) = owner_body_from_mask(owner_source) else {
        return false;
    };
    let mut binding_declarations = Vec::new();
    let scopes = walk_body_lexical(&body, |event| {
        let BodyWalkEvent::DeclarationLine {
            line,
            line_start,
            scope,
        } = event
        else {
            return;
        };
        let Some(keyword) = declaration_line_keyword(line) else {
            return;
        };
        if !matches!(keyword, "const" | "let" | "var") {
            return;
        }
        for (decl_name, name_offset) in declaration_line_declarators(line) {
            if decl_name != name {
                continue;
            }
            let rest = rest_after_declaration_name(line, keyword, decl_name);
            if keyword == "const" && followed_initializer(rest, params) {
                continue;
            }
            binding_declarations.push((keyword, scope, line_start + name_offset));
        }
    });
    binding_declarations.iter().any(|(keyword, scope_idx, _)| {
        let declaration_scope = match *keyword {
            "var" => None,
            _ => scope_idx.and_then(|frame| scopes.get(frame).copied()),
        };
        declaration_scope_binds(declaration_scope, use_offset)
    }) || loop_header_computed_local_binds(&body, name, use_offset)
}

/// A `for (let|const name ...)` header binds `name` throughout its loop statement.
fn loop_header_computed_local_binds(body: &str, name: &str, use_offset: usize) -> bool {
    let masked = ts_mask_literals_and_comments(body);
    let mut from = 0usize;
    while let Some(rel) = masked[from..].find("for") {
        let at = from + rel;
        let before_ok = masked[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_javascript_identifier_char(ch));
        let after_ok = masked[at + "for".len()..]
            .chars()
            .next()
            .is_none_or(|ch| !is_javascript_identifier_char(ch));
        if !before_ok || !after_ok {
            from = at + "for".len();
            continue;
        }
        let mut rest = masked[at + "for".len()..].trim_start();
        if rest.starts_with("await") {
            let after_await = &rest["await".len()..];
            if after_await
                .chars()
                .next()
                .is_none_or(|ch| !is_javascript_identifier_char(ch))
            {
                rest = after_await.trim_start();
            } else {
                from = at + "for".len();
                continue;
            }
        }
        if !rest.starts_with('(') {
            from = at + "for".len();
            continue;
        }
        let Some(header) = for_paren_content(&rest[1..]) else {
            from = at + "for".len();
            continue;
        };
        if !(header.contains("let ") || header.contains("const "))
            || !header_declares_identifier(header, name)
        {
            from = at + "for".len();
            continue;
        }
        let after_paren = at + (masked[at..].len() - rest.len()) + 1 + header.len() + 1;
        let Some(statement_end) = for_body_statement_end(&masked, after_paren) else {
            from = at + "for".len();
            continue;
        };
        if at <= use_offset && use_offset < statement_end {
            return true;
        }
        from = statement_end;
    }
    false
}

fn for_paren_content(paren: &str) -> Option<&str> {
    let mut depth = 1usize;
    for (offset, ch) in paren.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&paren[..offset]);
                }
            }
            _ => {}
        }
    }
    None
}

fn for_body_statement_end(text: &str, after_paren: usize) -> Option<usize> {
    let suffix = text.get(after_paren..)?;
    let tail = suffix.trim_start();
    let body_start = after_paren + suffix.len() - tail.len();
    if tail.starts_with('{') {
        return closing_brace_offset(text, body_start).map(|close| close + 1);
    }
    braceless_statement_end(text, body_start)
}

/// End offset of a braceless single-statement body: through `;` or newline.
fn braceless_statement_end(text: &str, start: usize) -> Option<usize> {
    let rest = text.get(start..)?;
    let semicolon = rest.find(';').map(|rel| start + rel + 1);
    let newline = rest.find('\n').map(|rel| start + rel + 1);
    match (semicolon, newline) {
        (Some(semi), Some(line)) => Some(semi.min(line)),
        (Some(semi), None) => Some(semi),
        (None, Some(line)) => Some(line),
        (None, None) => Some(text.len()),
    }
}

fn closing_brace_offset(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, ch) in text[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn declaration_line_keyword(line: &str) -> Option<&'static str> {
    let line = line.trim_start();
    if line.starts_with("const ") {
        Some("const")
    } else if line.starts_with("let ") {
        Some("let")
    } else if line.starts_with("var ") {
        Some("var")
    } else if line.starts_with("function ") {
        Some("function")
    } else {
        None
    }
}

fn rest_after_declaration_name<'a>(line: &'a str, keyword: &str, name: &str) -> &'a str {
    let prefix = match keyword {
        "const" => "const ",
        "let" => "let ",
        "var" => "var ",
        _ => return "",
    };
    line.trim_start()
        .strip_prefix(prefix)
        .and_then(|after| after.strip_prefix(name))
        .unwrap_or("")
}

/// Whether the text after a `const` name initializes it with a parameter or a
/// number: `= s;`, `: number = 5;`.
fn followed_initializer(rest: &str, params: &[String]) -> bool {
    let line = rest.lines().next().unwrap_or_default();
    let Some((_, value)) = line.split_once('=') else {
        return false;
    };
    let value = value.trim().trim_end_matches(';').trim_end();
    if value.replace('_', "").parse::<f64>().is_ok() {
        return true;
    }
    params.iter().any(|param| param == value)
}

#[cfg(test)]
mod tests;
