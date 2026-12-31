//! RIPR-SPEC-0243 rule 24a (#21917): a check of a response's status does not
//! observe its body.
//!
//! `return new Response("total " + n * 3, { status: 200 })` was `n * 2`. A
//! handler test that only compares `(await load(2)).status` with `200` passes
//! on both versions, because no part of the body reaches `status`.
//!
//! The credit is withdrawn only when all of this is read, not assumed:
//!
//! - the owner's own `return` builds the global `Response`, with `new
//!   Response(body, init)` or `Response.json(body, init)`, and only `body`
//!   differs between the two versions;
//! - `init` is absent or an object literal without a spread, whose `status`
//!   is absent or a number that allows a body, so neither version throws for
//!   its status;
//! - both bodies are built from literals, names, members and operators in the
//!   same way, so that only the values of literals, property names and the
//!   choice between operators that throw on the same operands differ;
//! - every call of the owner in the workspace stands in an assertion that
//!   compares a member the body does not feed: `status`, `ok`, `statusText`,
//!   `redirected`, `type`, `url`, or a named header other than `content-type`,
//!   `content-length` and `etag`. A test that also reads the body, in any
//!   form, keeps the reading.

use super::parse::parse_on_worker;
use super::*;
use oxc_ast::ast::{
    ArrowFunctionExpression, CallExpression, Function, PropertyKind, ReturnStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::operator::BinaryOperator;
use oxc_syntax::scope::ScopeFlags;

/// Wrappers that let an owner's recorded source parse as a program: a
/// function or arrow declaration as-is, a class member inside a class body.
const WRAPPERS: [(&str, &str); 2] = [("", ""), ("class __ripr_owner__ { ", " }")];

/// `Response` members that the body does not feed.
const BODY_FREE_MEMBERS: [&str; 6] = ["status", "ok", "statusText", "redirected", "type", "url"];

/// Headers a runtime or a framework derives from the body.
const BODY_HEADERS: [&str; 3] = ["content-type", "content-length", "etag"];

/// The body argument of a returned response.
struct Body {
    /// Byte span in the owner's source.
    span: (usize, usize),
    /// How it is built, in evaluation order: every node except the values of
    /// literals. A version built another way can throw, or have an effect,
    /// where this one does not (`Response.json(undefined)`, a `BigInt`).
    shape: Vec<String>,
}

/// Whether replacing line `changed` (0-based, in `owner_source`) changes only
/// the body of the `Response` that the owner returns.
pub(super) fn only_the_response_body_changed(
    file: &Path,
    owner_source: &str,
    changed: usize,
    new_line: &str,
    old_line: &str,
) -> bool {
    if old_line.contains('\n') || !owner_source.contains("Response") {
        return false;
    }
    let mut lines: Vec<&str> = owner_source.lines().collect();
    let new_source = lines.join("\n");
    let Some(line) = lines.get_mut(changed) else {
        return false;
    };
    // The recorded source is the declaration alone, so its first line can be
    // the end of a file line (`export const load = ` is dropped) and its last
    // line the start of one (the `;` after an arrow).
    let mut old_line = old_line;
    if new_line != *line {
        let mut cut = new_line.match_indices(*line);
        let (Some((start, kept)), None) = (cut.next(), cut.next()) else {
            return false;
        };
        let (before, after) = (&new_line[..start], &new_line[start + kept.len()..]);
        let Some(rest) = old_line
            .strip_prefix(before)
            .and_then(|rest| rest.strip_suffix(after))
        else {
            return false;
        };
        old_line = rest;
    }
    *line = old_line;
    let old_source = lines.join("\n");
    let (Some(new), Some(old)) = (
        returned_response_body(file, &new_source, changed),
        returned_response_body(file, &old_source, changed),
    ) else {
        return false;
    };
    new.shape == old.shape
        && new_source.get(..new.span.0) == old_source.get(..old.span.0)
        && new_source.get(new.span.1..) == old_source.get(old.span.1..)
}

fn returned_response_body(file: &Path, source: &str, changed: usize) -> Option<Body> {
    WRAPPERS.iter().find_map(|(prefix, suffix)| {
        let wrapped = format!("{prefix}{source}{suffix}");
        let start = prefix.len();
        parse_on_worker(file, &wrapped, move |file, text, arena| {
            let tree = Parser::new(arena, text, source_type_for(file)).parse();
            if tree.panicked || !tree.errors.is_empty() {
                return None;
            }
            let mut returns = OwnReturns {
                text,
                changed,
                depth: 0,
                found: None,
            };
            returns.visit_program(&tree.program);
            let mut body = returns.found?;
            body.span = (
                body.span.0.checked_sub(start)?,
                body.span.1.checked_sub(start)?,
            );
            Some(body)
        })
        .ok()
        .flatten()
    })
}

/// The `return` of the owner itself, not of a function inside it, whose body
/// argument stands on the changed line.
struct OwnReturns<'t> {
    text: &'t str,
    changed: usize,
    depth: usize,
    found: Option<Body>,
}

impl OwnReturns<'_> {
    fn covers_changed_line(&self, span: oxc_span::Span) -> bool {
        let line_of = |offset: u32| {
            self.text
                .get(..offset as usize)
                .map(|head| head.matches('\n').count())
        };
        match (line_of(span.start), line_of(span.end)) {
            (Some(first), Some(last)) => (first..=last).contains(&self.changed),
            _ => false,
        }
    }

    fn read(&mut self, returned: &Expression<'_>) {
        if self.found.is_none() && self.depth == 1 {
            self.found = response_body(returned, self.text)
                .filter(|(span, _)| self.covers_changed_line(*span))
                .map(|(span, shape)| Body {
                    span: (span.start as usize, span.end as usize),
                    shape,
                });
        }
    }
}

impl<'a> Visit<'a> for OwnReturns<'_> {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        // A generator hands out an iterator, not the response.
        self.depth += if function.generator { 2 } else { 1 };
        walk::walk_function(self, function, flags);
        self.depth -= if function.generator { 2 } else { 1 };
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.depth += 1;
        if arrow.expression
            && let Some(Statement::ExpressionStatement(only)) = arrow.body.statements.first()
        {
            self.read(&only.expression);
        }
        walk::walk_arrow_function_expression(self, arrow);
        self.depth -= 1;
    }

    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        if let Some(argument) = &statement.argument {
            self.read(argument);
        }
        walk::walk_return_statement(self, statement);
    }
}

/// The body of `new Response(body, init)` or `Response.json(body, init)`.
fn response_body(returned: &Expression<'_>, source: &str) -> Option<(oxc_span::Span, Vec<String>)> {
    let is_response = |callee: &Expression<'_>| matches!(callee.get_inner_expression(), Expression::Identifier(id) if id.name == "Response");
    let arguments = match returned.get_inner_expression() {
        Expression::NewExpression(new) if is_response(&new.callee) => &new.arguments,
        Expression::CallExpression(call) if !call.optional => {
            match call.callee.get_inner_expression() {
                Expression::StaticMemberExpression(access)
                    if access.property.name == "json" && is_response(&access.object) =>
                {
                    &call.arguments
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    let (body, init) = match arguments.as_slice() {
        [body] => (body, None),
        [body, init] => (body, Some(init)),
        _ => return None,
    };
    if !init.is_none_or(|init| init.as_expression().is_some_and(status_allows_a_body)) {
        return None;
    }
    let body = body.as_expression()?;
    let mut shape = Vec::new();
    evaluates_plainly(body, source, &mut shape).then_some((body.span(), shape))
}

fn status_allows_a_body(init: &Expression<'_>) -> bool {
    let Expression::ObjectExpression(init) = init.get_inner_expression() else {
        return false;
    };
    init.properties.iter().all(|property| match property {
        ObjectPropertyKind::ObjectProperty(property) => {
            match property.key.static_name().as_deref() {
                Some("status") => matches!(
                    property.value.get_inner_expression(),
                    Expression::NumericLiteral(status)
                        if (200.0..600.0).contains(&status.value)
                            && status.value.fract() == 0.0
                            && ![204.0, 205.0, 304.0].contains(&status.value)
                ),
                Some(_) => true,
                None => false,
            }
        }
        ObjectPropertyKind::SpreadProperty(_) => false,
    })
}

/// Whether evaluating `value` only combines literals, names and members. What
/// it is built from is added to `shape`.
fn evaluates_plainly(value: &Expression<'_>, source: &str, shape: &mut Vec<String>) -> bool {
    match value.get_inner_expression() {
        Expression::StringLiteral(_) => note(shape, "string"),
        Expression::NumericLiteral(_) => note(shape, "number"),
        Expression::BooleanLiteral(_) => note(shape, "boolean"),
        Expression::NullLiteral(_) => note(shape, "null"),
        // `Response.json(undefined)` throws.
        Expression::Identifier(id) => note(shape, &id.name) && id.name != "undefined",
        Expression::StaticMemberExpression(access) => {
            note(shape, access.span().source_text(source))
                && evaluates_plainly(&access.object, source, &mut Vec::new())
        }
        Expression::TemplateLiteral(template) => {
            note(shape, "template")
                && template
                    .expressions
                    .iter()
                    .all(|part| evaluates_plainly(part, source, shape))
                && note(shape, "end")
        }
        Expression::BinaryExpression(binary) => {
            operator_kind(binary.operator).is_some_and(|kind| note(shape, kind))
                // A `BigInt` divisor that becomes zero throws, so a divisor is
                // a literal or the same text in both versions.
                && (!matches!(
                    binary.operator,
                    BinaryOperator::Division | BinaryOperator::Remainder
                ) || is_literal(&binary.right)
                    || note(shape, binary.right.span().source_text(source)))
                && [&binary.left, &binary.right].into_iter().all(|operand| {
                    keeps_its_type(operand) && evaluates_plainly(operand, source, shape)
                })
        }
        // Which operand is the result can change with a literal, so the ones
        // that may be left out are literals only.
        Expression::LogicalExpression(logical) => {
            note(shape, logical.operator.as_str())
                && evaluates_plainly(&logical.left, source, shape)
                && is_literal(&logical.right)
                && evaluates_plainly(&logical.right, source, shape)
        }
        Expression::ConditionalExpression(choice) => {
            note(shape, "?")
                && is_literal(&choice.consequent)
                && is_literal(&choice.alternate)
                && [&choice.test, &choice.consequent, &choice.alternate]
                    .into_iter()
                    .all(|part| evaluates_plainly(part, source, shape))
        }
        Expression::ArrayExpression(array) => {
            note(shape, "[")
                && array.elements.iter().all(|element| {
                    element
                        .as_expression()
                        .is_some_and(|element| evaluates_plainly(element, source, shape))
                })
                && note(shape, "]")
        }
        Expression::ObjectExpression(object) => {
            let mut keys = Vec::new();
            note(shape, "{")
                && object.properties.iter().all(|property| match property {
                    ObjectPropertyKind::ObjectProperty(property) => {
                        property.key.static_name().is_some_and(|key| {
                            // These change how the value is written as JSON or
                            // as a string; a repeated key drops a value.
                            let plain = !["toJSON", "__proto__", "toString", "valueOf"]
                                .contains(&key.as_ref())
                                && !keys.contains(&key);
                            keys.push(key);
                            plain
                        }) && !property.method
                            && property.kind == PropertyKind::Init
                            && evaluates_plainly(&property.value, source, shape)
                    }
                    ObjectPropertyKind::SpreadProperty(_) => false,
                })
                && note(shape, "}")
        }
        // `JSON.stringify(value)` is the usual way to write a JSON body.
        Expression::CallExpression(call) => {
            call.callee.span().source_text(source) == "JSON.stringify"
                && note(shape, "JSON.stringify")
                && matches!(call.arguments.as_slice(), [only] if only
                    .as_expression()
                    .is_some_and(|only| evaluates_plainly(only, source, shape)))
        }
        _ => false,
    }
}

fn note(shape: &mut Vec<String>, part: &str) -> bool {
    shape.push(part.to_string());
    true
}

/// Whether an operand has the same type in both versions. `(n > 2 ? "" : 0) + n`
/// adds a string or a number to `n`, and a `BigInt` refuses only the number, so
/// a changed choice between two types can throw.
fn keeps_its_type(operand: &Expression<'_>) -> bool {
    // A choice made by a name or a member alone is the same in both versions.
    let unchanged = |choice: &Expression<'_>| {
        matches!(
            choice.get_inner_expression(),
            Expression::Identifier(_) | Expression::StaticMemberExpression(_)
        )
    };
    match operand.get_inner_expression() {
        Expression::ConditionalExpression(choice) => {
            unchanged(&choice.test)
                || std::mem::discriminant(choice.consequent.get_inner_expression())
                    == std::mem::discriminant(choice.alternate.get_inner_expression())
        }
        Expression::LogicalExpression(logical) => unchanged(&logical.left),
        _ => true,
    }
}

fn is_literal(value: &Expression<'_>) -> bool {
    matches!(
        value.get_inner_expression(),
        Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
    )
}

/// Operators with one name throw on the same operands and yield the same type.
fn operator_kind(operator: BinaryOperator) -> Option<&'static str> {
    match operator {
        BinaryOperator::Addition => Some("+"),
        BinaryOperator::Subtraction | BinaryOperator::Multiplication => Some("*"),
        BinaryOperator::Division => Some("/"),
        BinaryOperator::Remainder => Some("%"),
        BinaryOperator::LessThan
        | BinaryOperator::LessEqualThan
        | BinaryOperator::GreaterThan
        | BinaryOperator::GreaterEqualThan => Some("<"),
        BinaryOperator::Equality | BinaryOperator::Inequality => Some("=="),
        BinaryOperator::StrictEquality | BinaryOperator::StrictInequality => Some("==="),
        _ => None,
    }
}

/// The response members the related tests compare, when they are all the
/// workspace reads from the owner's result and the body feeds none of them.
pub(super) fn only_body_free_members_read(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: &std::collections::HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
    root: &Path,
) -> Option<String> {
    let text_of = |file: &Path| sources.get(file).map(String::as_str);
    // `JSON` matters only to a body that is written with it, which
    // `Response.json(..)` does by calling `JSON.stringify`.
    let writes_json = owner
        .source_text
        .as_deref()
        .is_none_or(|source| source.contains("JSON") || source.contains("json"));
    let globals_hold = |source: &str| {
        names_the_global_response(source) && (!writes_json || only_calls_the_global_json(source))
    };
    if !globals_hold(text_of(&owner.file)?)
        || !candidates
            .iter()
            .all(|candidate| text_of(&candidate.test.file).is_some_and(globals_hold))
    {
        return None;
    }
    let member = |candidate: &TypeScriptRelatedCandidate<'_>, assertion: &TypeScriptAssertion| {
        let mut callees: Vec<String> = ts_owner_call_names(candidate, owner, alias_map, Some(root))
            .into_iter()
            .map(str::to_string)
            .collect();
        callees.extend(
            unshadowed_owner_namespace_receivers(candidate.test, owner, alias_map, Some(root))
                .iter()
                .map(|receiver| format!("{receiver}.{}", owner.name)),
        );
        let observed = assertion.observed_expression.as_deref()?;
        // Inside `.then((r) => { .. })` the reader writes the owner call for
        // `r`, and other uses of `r` in the callback stay unseen.
        let source = text_of(&candidate.test.file)?;
        let member_of = match assertion.observed_start {
            Some(start) => {
                let start = start as usize;
                let tail = source.get(start..)?;
                if tail.starts_with(observed) {
                    observed
                } else {
                    let len = assertion.observed_file_len? as usize;
                    source.get(start..start.checked_add(len)?)?
                }
            }
            None => {
                if !row_writes_the_call(source, assertion.line, observed, &callees) {
                    return None;
                }
                observed
            }
        };
        body_free_member(&candidate.test.file, member_of, &callees)
    };
    let confined = super::returned_literal_pin_guard::owner_result_reaches_only(
        owner,
        candidates,
        |candidate, assertion| member(candidate, assertion).is_some(),
        &["resolves"],
        sources,
        alias_map,
        root,
    ) && {
        // Last, because these read every source: only an owner whose tests
        // already satisfy the rest pays for them.
        let modules = modules_that_export(owner, sources, root);
        !sources.values().any(|source| {
            may_replace_the_global_response(source)
                || writes_json && !only_calls_the_global_json(source)
                || modules
                    .iter()
                    .any(|module| takes_the_whole_module(source, module))
        })
    };
    confined.then(|| {
        let members: std::collections::BTreeSet<String> = candidates
            .iter()
            .flat_map(|candidate| {
                candidate
                    .test
                    .assertions
                    .iter()
                    .filter_map(|assertion| member(candidate, assertion))
            })
            .map(|member| format!("`{member}`"))
            .collect();
        members.into_iter().collect::<Vec<_>>().join(", ")
    })
}

/// Whether the line of a table row's check writes the owner call right inside
/// `expect(`, as `observed` has it up to the arguments, which hold the row's
/// values there and the parameter names in the file. A callback after it may
/// use the result unseen.
fn row_writes_the_call(source: &str, line: usize, observed: &str, callees: &[String]) -> bool {
    let masked = ts_mask_literals_and_comments(source);
    let lines: Vec<&str> = masked.lines().collect();
    let Some(first) = line.checked_sub(1) else {
        return false;
    };
    let last = first
        .saturating_add(observed.lines().count().saturating_sub(1))
        .min(lines.len().saturating_sub(1));
    let Some(slice) = lines.get(first..=last) else {
        return false;
    };
    let text = slice.join("\n");
    callees.iter().any(|callee| {
        let call = format!("{callee}(");
        observed.find(&call).is_some_and(|at| {
            let written = format!("expect({}", &observed[..at + call.len()]);
            text.split_once(&written)
                .is_some_and(|(_, rest)| !rest.contains("=>") && !rest.contains("function"))
        })
    })
}

/// Whether this source may put another `Response` in the global's place, or
/// patch it. One that declares or imports its own `Response` only shadows the
/// global for itself, so naming the global object is what counts there.
fn may_replace_the_global_response(source: &str) -> bool {
    source.contains("Response")
        && !names_the_global_response(source)
        && (!own_response(source)
            || ["globalThis", "global", "window", "self", "stubGlobal"]
                .iter()
                .any(|word| super::classifier::word_occurrences(source, word) > 0))
}

/// Whether every mention of `JSON` in this source reads one of the global's two
/// methods. A declaration, an import, an assignment to a method, a spy or a
/// stub puts another writer in its place, which can throw or record the value.
fn only_calls_the_global_json(source: &str) -> bool {
    if !source.contains("JSON") {
        return true;
    }
    // `vi.stubGlobal("JSON", ..)`, `globalThis["JSON"]`; a plain `"JSON"` is text.
    if ["'JSON'", "\"JSON\"", "`JSON`"]
        .iter()
        .any(|quoted| source.contains(quoted))
        && ["globalThis", "global", "window", "self", "stubGlobal"]
            .iter()
            .any(|word| super::classifier::word_occurrences(source, word) > 0)
    {
        return false;
    }
    let code = ts_mask_literals_and_comments(source);
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    code.match_indices("JSON").all(|(at, name)| {
        let (before, after) = (&code[..at], &code[at + name.len()..]);
        if before.chars().next_back().is_some_and(is_word)
            || after.chars().next().is_some_and(is_word)
        {
            return true;
        }
        let Some(rest) = [".stringify", ".parse"]
            .iter()
            .find_map(|method| after.trim_start().strip_prefix(method))
        else {
            return false;
        };
        // Only a call, a comparison or the end of an expression follows a
        // read. `as any) =`, `||=` and `] =` follow a write.
        let next = rest.trim_start();
        let closed = next.trim_start_matches([')', ']', '}', ' ']);
        let read = next.is_empty()
            || rest.starts_with(['\n', '\r'])
            || next.starts_with(['(', '<', ')', ']', '}', ',', ';', '=']);
        read && (!closed.starts_with('=') || closed.starts_with("=="))
            && !before.trim_end().ends_with("delete")
    })
}

fn own_response(source: &str) -> bool {
    let code = ts_mask_literals_and_comments(source);
    code.lines().any(|line| {
        let line = line.trim_start().trim_start_matches("export ");
        (line.starts_with("import ") && line.contains(" from ") || line.starts_with("class "))
            && super::classifier::word_occurrences(line, "Response") > 0
    })
}

/// A module that hands the owner out.
struct ExportingModule {
    /// Its path without the extension.
    path: PathBuf,
    /// The `name` of the package it belongs to.
    package: Option<String>,
}

/// The owner's module and every module that re-exports the owner by name, as
/// `export { load } from "./m"` does. A module that passes one of these on with
/// `export *` takes it whole, which [`takes_the_whole_module`] refuses itself.
fn modules_that_export(
    owner: &TypeScriptOwner,
    sources: &std::collections::HashMap<PathBuf, String>,
    root: &Path,
) -> Vec<ExportingModule> {
    sources
        .iter()
        .filter(|(_, source)| {
            super::returned_literal_pin_guard::plain_reexport_mentions(source, &owner.name) > 0
        })
        .map(|(file, _)| file)
        .chain([&owner.file])
        .map(|file| ExportingModule {
            path: file.with_extension(""),
            package: package_name(root, file),
        })
        .collect()
}

/// The `name` in the nearest `package.json` above `file`, up to `root`.
fn package_name(root: &Path, file: &Path) -> Option<String> {
    let relative = file.strip_prefix(root).unwrap_or(file);
    let manifest = relative.ancestors().skip(1).find_map(|directory| {
        crate::bounded_input::read_repository_artifact(root.join(directory).join("package.json"))
            .ok()
    })?;
    let manifest: serde_json::Value = serde_json::from_str(&manifest).ok()?;
    manifest["name"].as_str().map(str::to_string)
}

/// Whether this source takes every export of `module` at once: `import * as
/// api`, `export *`, `require(..)`, `import(..)`, `importActual(..)` or a glob
/// of modules. It can then call the owner without naming it.
fn takes_the_whole_module(source: &str, module: &ExportingModule) -> bool {
    let name_of = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };
    let name = name_of(&module.path);
    let directory = module.path.parent().and_then(name_of);
    let index = name.as_deref() == Some("index");
    // Each quoted text is the odd part between two quotes of one kind.
    let names_module = |rest: &str| {
        let Some(open) = rest.find(['\'', '"', '`']) else {
            return false;
        };
        let quote = &rest[open..=open];
        let specifier = rest[open + 1..].split(quote).next().unwrap_or_default();
        // `#api`, `$lib` or `@app`: a configured alias, which can be any
        // module. No published package has such a name without a slash.
        if specifier.starts_with(['#', '$', '@', '~'])
            && !specifier.trim_end_matches('/').contains('/')
        {
            return true;
        }
        // `@acme/api` or one of its subpaths, whose files only the package's
        // own `exports` name.
        if module.package.as_deref().is_some_and(|package| {
            specifier
                .strip_prefix(package)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        }) {
            return true;
        }
        let last = specifier
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or_default();
        let stem = last
            .rsplit_once('.')
            .filter(|(stem, extension)| {
                !stem.is_empty()
                    && matches!(
                        *extension,
                        "js" | "ts" | "jsx" | "tsx" | "mjs" | "mts" | "cjs" | "cts"
                    )
            })
            .map_or(last, |(stem, _)| stem);
        name.as_deref() == Some(stem)
            || index && (directory.as_deref() == Some(stem) || matches!(last, "" | "." | ".."))
    };
    source.contains("import.meta.glob")
        || [
            "* as",
            "export *",
            "require(",
            "import(",
            "importActual",
            "requireActual",
        ]
        .iter()
        .any(|taking| source.split(taking).skip(1).any(names_module))
}

/// Whether `Response` in this source is the global: every mention of the name
/// constructs it, calls one of its static methods or stands in a type.
fn names_the_global_response(source: &str) -> bool {
    // `vi.stubGlobal("Response", ..)`.
    if ["'Response'", "\"Response\"", "`Response`"]
        .iter()
        .any(|quoted| source.contains(quoted))
    {
        return false;
    }
    let code = ts_mask_literals_and_comments(source);
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    code.match_indices("Response").all(|(at, name)| {
        let (before, after) = (&code[..at], &code[at + name.len()..]);
        if before.chars().next_back().is_some_and(is_word)
            || after.chars().next().is_some_and(is_word)
        {
            return true;
        }
        let (before, after) = (before.trim_end(), after.trim_start());
        let follows = |keyword: &str| {
            before
                .strip_suffix(keyword)
                .is_some_and(|rest| !rest.chars().next_back().is_some_and(is_word))
        };
        // `{ Other: Response }` in a pattern would rebind the name; a
        // parameter's type stands directly between parentheses.
        let typed = before.ends_with('<')
            || before.ends_with(['|', '&']) && !before.ends_with("||") && !before.ends_with("&&")
            || (before.ends_with(':')
                && (!after.starts_with(['}', ',']) || opened_by_parenthesis(before)));
        let checked = before.ends_with("nstanceOf(") && after.starts_with(')');
        checked
            || follows("new")
            || follows("instanceof")
            || [".json", ".redirect", ".error"].iter().any(|method| {
                after
                    .strip_prefix(method)
                    .is_some_and(|rest| rest.trim_start().starts_with('('))
            })
            || typed && !after.starts_with('.')
    })
}

/// Whether the innermost bracket still open at the end of `code` is `(`.
fn opened_by_parenthesis(code: &str) -> bool {
    let mut closed = 0usize;
    for c in code.chars().rev() {
        match c {
            ')' | ']' | '}' => closed += 1,
            '(' | '[' | '{' if closed == 0 => return c == '(',
            '(' | '[' | '{' => closed -= 1,
            _ => {}
        }
    }
    false
}

/// The member that `observed` compares when it reads only parts of the
/// owner's response that the body does not feed: `(await load(2)).status`,
/// `load(2).then((r) => r.status)`, `(await load(2)).headers.get("x-kind")`.
/// `owner_callees` are the owner's callees as the test writes them.
fn body_free_member(file: &Path, observed: &str, owner_callees: &[String]) -> Option<String> {
    let owner_callees = owner_callees.to_vec();
    // `await` is an expression only inside an `async` function.
    let wrapped = format!("async () => (\n{observed}\n)");
    parse_on_worker(file, &wrapped, move |file, source, arena| {
        let wrapper = Parser::new(arena, source, source_type_for(file))
            .parse_expression()
            .ok()?;
        let Expression::ArrowFunctionExpression(wrapper) = &wrapper else {
            return None;
        };
        let [Statement::ExpressionStatement(only)] = wrapper.body.statements.as_slice() else {
            return None;
        };
        let reader = MemberReader {
            source,
            owner_callees: &owner_callees,
        };
        reader.member(&only.expression, None)
    })
    .ok()
    .flatten()
}

struct MemberReader<'r> {
    source: &'r str,
    owner_callees: &'r [String],
}

impl MemberReader<'_> {
    /// `parameter` is the name a `.then` callback gives the response.
    fn member(&self, value: &Expression<'_>, parameter: Option<&str>) -> Option<String> {
        match value.get_inner_expression() {
            Expression::StaticMemberExpression(access) => {
                let name = access.property.name.as_str();
                (BODY_FREE_MEMBERS.contains(&name) && self.is_response(&access.object, parameter))
                    .then(|| name.to_string())
            }
            Expression::AwaitExpression(awaited) if parameter.is_none() => {
                self.member_of_then(&awaited.argument)
            }
            Expression::CallExpression(call) => self.header(call, parameter).or_else(|| {
                parameter
                    .is_none()
                    .then(|| self.member_of_then(value))
                    .flatten()
            }),
            _ => None,
        }
    }

    /// `<owner call>.then((r) => <member of r>)`.
    fn member_of_then(&self, value: &Expression<'_>) -> Option<String> {
        let Expression::CallExpression(call) = value.get_inner_expression() else {
            return None;
        };
        let Expression::StaticMemberExpression(then) = call.callee.get_inner_expression() else {
            return None;
        };
        let [Argument::ArrowFunctionExpression(callback)] = call.arguments.as_slice() else {
            return None;
        };
        if then.property.name != "then"
            || !self.is_owner_call(&then.object)
            || !callback.expression
            || callback.params.rest.is_some()
        {
            return None;
        }
        let [parameter] = callback.params.items.as_slice() else {
            return None;
        };
        let name = parameter.pattern.get_identifier_name()?;
        let Some(Statement::ExpressionStatement(only)) = callback.body.statements.first() else {
            return None;
        };
        self.member(&only.expression, Some(name.as_str()))
    }

    /// `<response>.headers.get("x-kind")`.
    fn header(&self, call: &CallExpression<'_>, parameter: Option<&str>) -> Option<String> {
        let Expression::StaticMemberExpression(get) = call.callee.get_inner_expression() else {
            return None;
        };
        let Expression::StaticMemberExpression(headers) = get.object.get_inner_expression() else {
            return None;
        };
        let [Argument::StringLiteral(name)] = call.arguments.as_slice() else {
            return None;
        };
        let header = name.value.to_ascii_lowercase();
        (get.property.name == "get"
            && headers.property.name == "headers"
            && !BODY_HEADERS.contains(&header.as_str())
            && self.is_response(&headers.object, parameter))
        .then(|| format!("headers.get(\"{header}\")"))
    }

    fn is_response(&self, value: &Expression<'_>, parameter: Option<&str>) -> bool {
        match (value.get_inner_expression(), parameter) {
            (Expression::Identifier(id), Some(parameter)) => id.name == parameter,
            (Expression::AwaitExpression(awaited), None) => self.is_owner_call(&awaited.argument),
            (_, None) => self.is_owner_call(value),
            _ => false,
        }
    }

    fn is_owner_call(&self, value: &Expression<'_>) -> bool {
        matches!(value.get_inner_expression(), Expression::CallExpression(call)
        if self.owner_callees.iter().any(|callee| {
            callee == call.callee.get_inner_expression().span().source_text(self.source)
        }))
    }
}
