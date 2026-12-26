//! #21733: an edit inside a React hook argument does not require resolving
//! the wrapper's implementation. This supplies advice, never oracle credit.
use super::{
    TypeScriptImport, TypeScriptOwner, parse::parse_on_worker, source_type_for,
    static_limit::imported_symbol_call,
};
use oxc_ast::{
    ast::{CallExpression, Expression},
    ast_kind::AstKind,
};
use oxc_ast_visit::Visit;
use oxc_span::{GetSpan, Span};

pub(super) struct HookEdit {
    pub(super) step: &'static str,
    pub(super) call_effect: bool,
    pub(super) block_callback: bool,
    pub(super) other_import: Option<TypeScriptImport>,
}

const CALLBACK: &str = "Exercise the changed callback in a test. If the hook returns it, call the returned function and assert its result or the state change it causes.";
const MEMO: &str =
    "Test the initial render that runs the memo calculation and assert the value it produces.";
const INITIAL: &str =
    "Test the initial render and assert the value produced by the changed initializer.";
const REDUCER: &str =
    "In a test, dispatch an action that runs the changed reducer and assert the resulting state.";

pub(super) fn read(
    owner: &TypeScriptOwner,
    source: &str,
    line: usize,
    text: &str,
    old: &str,
) -> Option<HookEdit> {
    let text = text.trim();
    let old = old.trim();
    if text == old
        || !text.contains('(')
        || !owner.imports.iter().any(|i| {
            i.source == "react"
                && text.contains(&i.local)
                && (i.namespace
                    || matches!(
                        i.imported.as_deref(),
                        Some(
                            "default"
                                | "useCallback"
                                | "useMemo"
                                | "useState"
                                | "useReducer"
                                | "useRef"
                        )
                    ))
        })
    {
        return None;
    }
    let (line_span, change) = locate(source, line, text, old)?;
    parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        // Owner indexing also records re-exports, which bind no local
        // callee. Only actual value imports can establish a React wrapper.
        let (imports, _) = super::owners::imports_and_plain_require_local(&parsed.program.body);
        let mut scan = Scan {
            change,
            line: line_span,
            bindings: Vec::new(),
            inner: None,
            calls: Vec::new(),
            constructors: Vec::new(),
        };
        scan.visit_program(&parsed.program);
        for call in &scan.calls {
            if call.optional || !call.span.contains_inclusive(change) {
                continue;
            }
            let (local, member) = match &call.callee {
                Expression::Identifier(id) => (id.name.as_str(), None),
                Expression::StaticMemberExpression(m) if !m.optional => {
                    let Expression::Identifier(id) = &m.object else {
                        continue;
                    };
                    (id.name.as_str(), Some(m.property.name.as_str()))
                }
                _ => continue,
            };
            let Some(import) = imports
                .iter()
                .find(|i| i.local == local && i.source == "react")
            else {
                continue;
            };
            // Require a unique binding (the import). A second binding anywhere
            // in the file conservatively retains the existing limitation.
            if scan.bindings.iter().filter(|name| **name == local).count() != 1 {
                continue;
            }
            let hook = match member {
                Some(name) if import.namespace || import.imported.as_deref() == Some("default") => {
                    name
                }
                None => import.imported.as_deref()?,
                _ => continue,
            };
            let (step, call_effect, block_callback) = argument(hook, call, change, scan.inner)?;
            let other_import = remaining_import(&scan, call, source, &imports);
            return Some(HookEdit {
                step,
                call_effect,
                block_callback,
                other_import,
            });
        }
        None
    })
    .ok()?
}

/// Locate the trimmed line and the minimal changed byte range in the same
/// source the parser sees. Refuse stale file text.
fn locate(source: &str, line: usize, text: &str, old: &str) -> Option<(Span, Span)> {
    let start: usize = source
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let actual = source.get(start..)?.lines().next()?;
    if actual.trim() != text {
        return None;
    }
    let start = start + actual.len() - actual.trim_start().len();
    let prefix = text
        .bytes()
        .zip(old.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = text
        .bytes()
        .rev()
        .zip(old.bytes().rev())
        .take((old.len().min(text.len())) - prefix)
        .take_while(|(a, b)| a == b)
        .count();
    let change = Span::new(
        u32::try_from(start + prefix).ok()?,
        u32::try_from(start + text.len() - suffix).ok()?,
    );
    let end = start + text.len();
    Some((
        Span::new(u32::try_from(start).ok()?, u32::try_from(end).ok()?),
        change,
    ))
}

fn remaining_import(
    scan: &Scan<'_>,
    call: &CallExpression<'_>,
    source: &str,
    imports: &[TypeScriptImport],
) -> Option<TypeScriptImport> {
    let span = call.callee.span();
    // Remove just this callee from the import scan. Other calls,
    // including another member of the same namespace, still count.
    let start = scan.line.start as usize;
    let mut without_wrapper = scan.line.source_text(source).to_owned();
    without_wrapper.replace_range(span.start as usize - start..span.end as usize - start, " ");
    // The usual text scan misses type arguments and whitespace
    // before the opening parenthesis for both calls and constructors.
    imported_symbol_call(&without_wrapper, imports)
        .or_else(|| {
            scan.calls
                .iter()
                .filter(|other| other.span != call.span)
                .map(|other| &other.callee)
                .chain(scan.constructors.iter().copied())
                .find_map(|expr| {
                    let mut callee = expr.get_inner_expression();
                    while let Expression::StaticMemberExpression(member) = callee {
                        callee = member.object.get_inner_expression();
                    }
                    let Expression::Identifier(id) = callee else {
                        return None;
                    };
                    imports.iter().find(|i| i.local == id.name.as_str())
                })
        })
        .cloned()
}

struct Scan<'a> {
    change: Span,
    line: Span,
    bindings: Vec<&'a str>,
    inner: Option<Span>,
    calls: Vec<&'a CallExpression<'a>>,
    constructors: Vec<&'a Expression<'a>>,
}

impl<'a> Visit<'a> for Scan<'a> {
    fn enter_node(&mut self, node: AstKind<'a>) {
        match node {
            AstKind::BindingIdentifier(id) => self.bindings.push(id.name.as_str()),
            AstKind::CallExpression(call) if self.line.contains_inclusive(call.callee.span()) => {
                self.calls.push(call)
            }
            AstKind::NewExpression(new) if self.line.contains_inclusive(new.callee.span()) => {
                self.constructors.push(&new.callee)
            }
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
                if node.span().contains_inclusive(self.change) =>
            {
                self.inner = Some(node.span())
            }
            _ => {}
        }
    }
}

fn argument(
    hook: &str,
    call: &CallExpression<'_>,
    change: Span,
    inner: Option<Span>,
) -> Option<(&'static str, bool, bool)> {
    if call.arguments.iter().any(|a| a.as_expression().is_none()) {
        return None;
    }
    let (index, arg) = call
        .arguments
        .iter()
        .enumerate()
        .find(|(_, a)| a.span().contains_inclusive(change))?;
    // At an argument edge a zero-width edit can be a deletion of the
    // adjacent argument or its separator, e.g. dropping the dependency list.
    let span = arg.span();
    if change.is_empty() && (change.start == span.start || change.end == span.end) {
        return None;
    }
    let arg = arg.as_expression()?.get_inner_expression();
    let callback = match arg {
        Expression::ArrowFunctionExpression(f) if !f.r#async => Some(f.body.span),
        Expression::FunctionExpression(f) if !f.r#async && !f.generator => {
            Some(f.body.as_ref()?.span)
        }
        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => return None,
        _ => None,
    };
    if let Some(body) = callback {
        if inner != Some(arg.span()) || !body.contains_inclusive(change) {
            return None;
        }
    } else if inner.is_some_and(|f| arg.span().contains_inclusive(f)) {
        return None;
    }
    let step = match (hook, index, callback.is_some()) {
        ("useCallback", 0, true) => CALLBACK,
        ("useMemo", 0, true) => MEMO,
        ("useState", 0, _)
        | ("useRef", 0, false)
        | ("useReducer", 1, false)
        | ("useReducer", 2, true) => INITIAL,
        ("useReducer", 0, true) => REDUCER,
        _ => return None,
    };
    let call_effect = if hook == "useCallback"
        && let Expression::ArrowFunctionExpression(f) = arg
        && let Some(Expression::CallExpression(c)) = f.get_expression()
    {
        c.arguments
            .iter()
            .any(|a| a.span().contains_inclusive(change))
    } else {
        false
    };
    let block_callback = callback.is_some()
        && !matches!(arg, Expression::ArrowFunctionExpression(f) if f.expression);
    Some((step, call_effect, block_callback))
}
