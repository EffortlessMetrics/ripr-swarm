//! The one literal of a `raise HTTPException(...)` that a request test pins
//! (#20407).
//!
//! `raise HTTPException(status_code=404, detail="Item not found")` names an
//! imported class, so an edit of it reads `missing_import_graph` even when a
//! test sends a request to that route and asserts
//! `response.status_code == 404`. FastAPI and Starlette answer such a raise
//! with exactly that status and `{"detail": <detail>}`. When nothing else the
//! request can run produces the pinned value, the assertion shows that the
//! test reaches this raise, and the edit makes it fail.
//!
//! [`raised_literal_edit`] reads the edit against the workspace's production
//! sources, and [`raised_literal_credits`] reads the tests. Every condition is
//! closed, and anything unread keeps the limit:
//!
//! - the edit changes one literal, `status_code` or `detail`, of one `raise`
//!   of the framework's own `HTTPException`;
//! - the pinned value is not one the framework answers by itself;
//! - no other production code spells the pinned value, computes a status or a
//!   detail, or hands the request to a mounted application, a second
//!   decorator or a dependency from outside the workspace. Another
//!   route handler of the same router is exempt when nothing calls it and its
//!   path cannot match the request;
//! - the handler is registered unconditionally, and no code, the tests
//!   included, edits the routes or adds a handler or a route to the
//!   application from a test;
//! - the application is bound once, is handed to no code that is not read, and
//!   its middleware and exception handlers pass a raised status through
//!   ([`application`]);
//! - for a pinned 404, which the framework also answers for a path without a
//!   route, the client is the framework's own over that application, with no
//!   `base_url` that adds to the path;
//! - the test sends one request, and an unconditional assertion compares the
//!   response of that request with the pinned value.

use super::module_constants::{mentions_identifier, visit_exprs_in_statements, visit_statements};
use super::module_value::{
    ModuleEdit, ModuleValueCredit, assertion_expression, straight_line_assertion,
    with_line_replaced,
};
use super::related_tests::{PythonRelatedCandidate, PythonRelationKind};
use super::source_facts::parse_module_result;
use super::source_utils::is_test_file;
use super::{PythonImport, PythonOwner, PythonTest, expr_full_name};
use rustpython_parser::ast::{self, CmpOp, Constant, Expr, ExprContext, Mod, Ranged, Stmt};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

mod application;

/// The status the framework answers for a path without a route.
const NOT_FOUND: u16 = 404;

const EXCEPTION: &str = "HTTPException";

/// Statuses that FastAPI, Starlette or a security or rate-limit dependency
/// answers without the handler raising anything.
const FRAMEWORK_STATUSES: [u16; 12] = [307, 308, 400, 401, 403, 405, 406, 413, 415, 422, 429, 500];

/// The details of the same answers.
const FRAMEWORK_DETAILS: [&str; 9] = [
    "Bad Request",
    "Forbidden",
    "Internal Server Error",
    "Invalid authentication credentials",
    "Method Not Allowed",
    "Not Found",
    "Not authenticated",
    "There was an error parsing the body",
    "Unauthorized",
];

const REQUEST_METHODS: [&str; 10] = [
    "get", "post", "put", "patch", "delete", "options", "head", "request", "stream", "send",
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Literal {
    Status(u16),
    Detail(String),
}

impl Literal {
    /// The value of a literal `status_code=`: a number or the framework's
    /// `status.HTTP_404_NOT_FOUND`.
    fn status(expr: &Expr) -> Option<Self> {
        let name = match expr {
            Expr::Constant(constant) => {
                let Constant::Int(value) = &constant.value else {
                    return None;
                };
                return value.to_string().parse().ok().map(Self::Status);
            }
            Expr::Attribute(attribute) => attribute.attr.as_str(),
            Expr::Name(name) => name.id.as_str(),
            _ => return None,
        };
        let digits = name.strip_prefix("HTTP_")?.get(..3)?;
        digits.parse().ok().map(Self::Status)
    }

    fn detail(expr: &Expr) -> Option<Self> {
        match expr {
            Expr::Constant(constant) => match &constant.value {
                Constant::Str(text) => Some(Self::Detail(text.clone())),
                _ => None,
            },
            _ => None,
        }
    }

    fn framework_answers(&self) -> bool {
        match self {
            Self::Status(status) => FRAMEWORK_STATUSES.contains(status),
            Self::Detail(detail) => FRAMEWORK_DETAILS.contains(&detail.as_str()),
        }
    }

    fn spelled(&self) -> String {
        match self {
            Self::Status(status) => status.to_string(),
            Self::Detail(detail) => format!("{detail:?}"),
        }
    }

    fn keyword(&self) -> &'static str {
        match self {
            Self::Status(_) => "status_code",
            Self::Detail(_) => "detail",
        }
    }
}

/// An edit of one raised literal, and which of its two values only this raise
/// can produce.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RaisedLiteralEdit {
    old: Literal,
    new: Literal,
    old_is_sole: bool,
    new_is_sole: bool,
    /// The test files whose client sends its requests to the application.
    /// Read only when one of the values is the framework's own 404.
    reaching_files: BTreeSet<PathBuf>,
}

/// One assertion that tells the two values apart.
pub(super) struct RaisedLiteralCredit<'a> {
    pub(super) credit: ModuleValueCredit<'a>,
    /// The assertion holds after the edit; it rejects the old value.
    pub(super) pins_new: bool,
}

/// Read the changed line as such an edit. `sources` are the workspace's Python
/// files and `owners` its functions and classes.
pub(super) fn raised_literal_edit(
    edit: &ModuleEdit<'_>,
    handler: &PythonOwner,
    owners: &[PythonOwner],
    sources: &HashMap<PathBuf, String>,
) -> Option<RaisedLiteralEdit> {
    // A decorator beside the route's own may answer the request itself.
    if handler.route_paths.is_empty() || handler.decorators.len() != handler.route_paths.len() {
        return None;
    }
    let old_source = with_line_replaced(edit.new_source, edit.line, edit.old_line_text?)?;
    let (new_raise, start) = raise_at(edit.file, edit.new_source, edit.line)?;
    let (old_raise, _) = raise_at(edit.file, &old_source, edit.line)?;
    if !is_framework_exception(&new_raise.func, &handler.imports) {
        return None;
    }
    let (old, new) = changed_literal(&old_raise, &new_raise)?;
    // Nobody may replace a dependency with one of their own, or edit which
    // handler answers.
    if !sources.iter().all(|(file, source)| {
        !["dependency_overrides", "routes"]
            .iter()
            .any(|name| mentions_identifier(source, name))
            && (!is_test_file(file) || test_side_answers_nothing(file, source))
    }) || !registered_unconditionally(edit.file, edit.new_source, handler)
        || !application::application_answers_plainly(handler, sources)
    {
        return None;
    }
    let sole = |value: &Literal| {
        !value.framework_answers()
            && sources
                .iter()
                .filter(|(file, _)| {
                    !is_test_file(file)
                        || file.file_name().is_some_and(|name| name == "conftest.py")
                })
                .all(|(file, source)| {
                    let own = (file == edit.file).then_some(start);
                    only_raise_makes(value, file, source, own, handler, owners, sources)
                })
    };
    let not_found = Literal::Status(NOT_FOUND);
    let edit = RaisedLiteralEdit {
        reaching_files: if old == not_found || new == not_found {
            application::files_reaching_application(sources)
        } else {
            BTreeSet::new()
        },
        old_is_sole: sole(&old),
        new_is_sole: sole(&new),
        old,
        new,
    };
    (edit.old_is_sole || edit.new_is_sole).then_some(edit)
}

/// Whether a test file adds nothing to an application that could answer the
/// request: no exception handler, middleware, mount or route.
fn test_side_answers_nothing(file: &Path, source: &str) -> bool {
    const REGISTERS: [&str; 10] = [
        "add_api_route",
        "add_exception_handler",
        "add_middleware",
        "add_route",
        "exception_handler",
        "exception_handlers",
        "include_router",
        "middleware",
        "mount",
        "router",
    ];
    if REGISTERS
        .iter()
        .any(|name| mentions_identifier(source, name))
    {
        return false;
    }
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return false;
    };
    let mut registers = false;
    visit_statements(&module.body, &mut |stmt| {
        let decorators = match stmt {
            Stmt::FunctionDef(function) => &function.decorator_list,
            Stmt::AsyncFunctionDef(function) => &function.decorator_list,
            _ => return,
        };
        registers |= decorators.iter().any(|decorator| {
            matches!(decorator, Expr::Call(call)
                if matches!(call.func.as_ref(), Expr::Attribute(func)
                    if REQUEST_METHODS.contains(&func.attr.as_str())
                        || matches!(func.attr.as_str(), "api_route" | "route")))
        });
    });
    !registers
}

/// Whether the module defines `handler` at its top level, so importing the
/// module always registers it.
fn registered_unconditionally(file: &Path, source: &str, handler: &PythonOwner) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return false;
    };
    module.body.iter().any(|stmt| match stmt {
        Stmt::FunctionDef(function) => function.name.as_str() == handler.name,
        Stmt::AsyncFunctionDef(function) => function.name.as_str() == handler.name,
        _ => false,
    })
}

fn line_of_offset(source: &str, offset: usize) -> usize {
    1 + source
        .bytes()
        .take(offset)
        .filter(|byte| *byte == b'\n')
        .count()
}

/// The call that the `raise` statement holding `line` constructs, and the
/// offset of that call.
fn raise_at(file: &Path, source: &str, line: usize) -> Option<(ast::ExprCall, usize)> {
    let Mod::Module(module) = parse_module_result(file, source).ok()? else {
        return None;
    };
    let mut found = None;
    visit_statements(&module.body, &mut |stmt| {
        let Stmt::Raise(raise) = stmt else {
            return;
        };
        let range = raise.range();
        if line_of_offset(source, usize::from(range.start())) <= line
            && line <= line_of_offset(source, usize::from(range.end()))
            && let Some(Expr::Call(call)) = raise.exc.as_deref()
        {
            found = Some((call.clone(), usize::from(call.range().start())));
        }
    });
    found
}

/// `HTTPException`, bound once by an import from the framework.
fn is_framework_exception(func: &Expr, imports: &[PythonImport]) -> bool {
    let Expr::Name(name) = func else {
        return false;
    };
    let mut bound = imports
        .iter()
        .filter(|import| import.alias == name.id.as_str());
    let (Some(import), None) = (bound.next(), bound.next()) else {
        return false;
    };
    import.imported == EXCEPTION
        && matches!(
            import.source_module.as_str(),
            "fastapi" | "fastapi.exceptions" | "starlette.exceptions"
        )
}

/// The literal two raises of one shape differ in. Both spell `status_code`
/// and `detail`, when present, by keyword.
fn changed_literal(old: &ast::ExprCall, new: &ast::ExprCall) -> Option<(Literal, Literal)> {
    if !old.args.is_empty() || !new.args.is_empty() || old.keywords.len() != new.keywords.len() {
        return None;
    }
    let mut changed = None;
    for (old, new) in old.keywords.iter().zip(&new.keywords) {
        let name = new.arg.as_ref()?.as_str();
        if old.arg.as_ref()?.as_str() != name {
            return None;
        }
        let read = match name {
            "status_code" => Literal::status,
            "detail" => Literal::detail,
            _ => return None,
        };
        let pair = (read(&old.value)?, read(&new.value)?);
        if pair.0 != pair.1 && changed.replace(pair).is_some() {
            return None;
        }
    }
    changed
}

/// Whether nothing in `source` but the changed raise (at `own`) can answer the
/// request with `value`.
fn only_raise_makes(
    value: &Literal,
    file: &Path,
    source: &str,
    own: Option<usize>,
    handler: &PythonOwner,
    owners: &[PythonOwner],
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return false;
    };
    let mut makers: Vec<usize> = Vec::new();
    // `responses={404: {...}}` documents a route and answers nothing.
    let mut documented: Vec<(usize, usize)> = Vec::new();
    let mut own_range = None;
    // `response.status_code = <literal>`, and the places that may name the
    // exception class without giving it another spelling.
    let mut literal_statuses: Vec<usize> = Vec::new();
    let mut plain_uses: Vec<usize> = Vec::new();
    visit_statements(&module.body, &mut |stmt| {
        let start = usize::from(stmt.range().start());
        match stmt {
            Stmt::Assign(assign) => {
                if let [target @ Expr::Attribute(_)] = assign.targets.as_slice()
                    && Literal::status(&assign.value).is_some()
                {
                    literal_statuses.push(usize::from(target.range().start()));
                }
            }
            Stmt::ImportFrom(import)
                if import.names.iter().any(|name| {
                    name.name.as_str() == EXCEPTION
                        && name.asname.as_ref().is_some_and(|alias| alias != EXCEPTION)
                }) =>
            {
                makers.push(start);
            }
            _ => {}
        }
        // A router included on a condition may leave the route out, and an
        // unserved path answers 404.
        if matches!(
            stmt,
            Stmt::If(_) | Stmt::Try(_) | Stmt::For(_) | Stmt::While(_) | Stmt::Match(_)
        ) && source
            .get(start..usize::from(stmt.range().end()))
            .is_none_or(|text| mentions_identifier(text, "include_router"))
        {
            makers.push(start);
        }
    });
    visit_exprs_in_statements(&module.body, &mut |expr| {
        if let Expr::Call(call) = expr {
            exception_uses(&call.func, &mut plain_uses);
            let callee = expr_full_name(&call.func).unwrap_or_default();
            if matches!(
                callee.rsplit('.').next(),
                Some("exception_handler" | "add_exception_handler" | "isinstance")
            ) {
                for argument in &call.args {
                    exception_uses(argument, &mut plain_uses);
                }
            }
        }
    });
    visit_exprs_in_statements(&module.body, &mut |expr| {
        let start = usize::from(expr.range().start());
        // `E = HTTPException` or `class Gone(HTTPException)`: a raise of the
        // new name is not read.
        if is_exception_name(expr) && !plain_uses.contains(&start) {
            makers.push(start);
        }
        // Any other write of a response's status.
        if let Expr::Attribute(node) = expr
            && node.attr.as_str() == "status_code"
            && node.ctx != ExprContext::Load
            && !literal_statuses.contains(&start)
        {
            makers.push(start);
        }
        if let Expr::Call(call) = expr {
            if own == Some(start) {
                own_range = Some((start, usize::from(call.range().end())));
            }
            documented.extend(
                call.keywords
                    .iter()
                    .filter(|keyword| keyword.arg.as_ref().is_some_and(|arg| arg == "responses"))
                    .map(|keyword| {
                        let range = keyword.value.range();
                        (usize::from(range.start()), usize::from(range.end()))
                    }),
            );
        }
        if makes_value(expr, value, owners) {
            makers.push(start);
        }
    });
    let inside = |at: usize, range: &(usize, usize)| range.0 <= at && at < range.1;
    makers
        .into_iter()
        .filter(|at| {
            !own_range.iter().any(|range| inside(*at, range))
                && !documented.iter().any(|range| inside(*at, range))
        })
        .all(|at| {
            let line = line_of_offset(source, at);
            owners.iter().any(|other| {
                other.file == file
                    && other.start_line <= line
                    && line <= other.end_line
                    && other_request_only(other, handler, sources)
            })
        })
}

/// Whether `expr` is the exception class by its own name.
fn is_exception_name(expr: &Expr) -> bool {
    match expr {
        Expr::Name(name) => name.id.as_str() == EXCEPTION && name.ctx == ExprContext::Load,
        Expr::Attribute(node) => node.attr.as_str() == EXCEPTION,
        _ => false,
    }
}

/// Record `expr`, or each element of a tuple, when it is the class.
fn exception_uses(expr: &Expr, uses: &mut Vec<usize>) {
    match expr {
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| exception_uses(elt, uses)),
        _ if is_exception_name(expr) => uses.push(usize::from(expr.range().start())),
        _ => {}
    }
}

/// Whether `expr` may put `value` in a response: it spells the value, computes
/// a status or a detail, mounts another application, or names a dependency
/// from outside the workspace.
fn makes_value(expr: &Expr, value: &Literal, owners: &[PythonOwner]) -> bool {
    match expr {
        Expr::Constant(constant) => match (&constant.value, value) {
            (Constant::Int(number), Literal::Status(status)) => {
                number.to_string() == status.to_string()
            }
            (Constant::Str(text), Literal::Detail(detail)) => text == detail,
            _ => false,
        },
        Expr::Name(name) => names_status(name.id.as_str(), value),
        Expr::Attribute(attribute) => names_status(attribute.attr.as_str(), value),
        Expr::Dict(dict) => dict.keys.iter().zip(&dict.values).any(|(key, entry)| {
            key.as_ref().and_then(Literal::detail) == Some(Literal::Detail("detail".to_string()))
                && Literal::detail(entry).is_none()
        }),
        Expr::Call(call) => {
            let callee = expr_full_name(&call.func).unwrap_or_default();
            let last = callee.rsplit('.').next().unwrap_or_default();
            if matches!(last, "Depends" | "Security") {
                return !matches!(call.args.as_slice(), [Expr::Name(name)]
                    if owners.iter().any(|owner| owner.name == name.id.as_str()));
            }
            // A mounted application answers paths below its own with a 404.
            if matches!(last, "mount" | "Mount") {
                return true;
            }
            // Without a detail the framework answers the status's phrase.
            if matches!(value, Literal::Detail(_))
                && last == EXCEPTION
                && call.args.len() < 2
                && !call
                    .keywords
                    .iter()
                    .any(|keyword| keyword.arg.as_ref().is_none_or(|arg| arg == "detail"))
            {
                return true;
            }
            // `setattr(response, "status_code", value)`.
            if last == "setattr" {
                return true;
            }
            let response = last.ends_with("Response");
            let answers = last == EXCEPTION || response;
            // `JSONResponse(content, status)`; a response that spreads its
            // arguments, or an exception that does, is not read.
            if answers
                && call
                    .args
                    .iter()
                    .any(|argument| matches!(argument, Expr::Starred(_)))
                || response
                    && call
                        .args
                        .get(1)
                        .is_some_and(|status| Literal::status(status).is_none())
            {
                return true;
            }
            let positional = last == EXCEPTION
                && (call
                    .args
                    .first()
                    .is_some_and(|status| Literal::status(status).is_none())
                    || call
                        .args
                        .get(1)
                        .is_some_and(|detail| Literal::detail(detail).is_none()));
            positional
                || call.keywords.iter().any(|keyword| match &keyword.arg {
                    None => answers,
                    Some(arg) if arg == "status_code" => Literal::status(&keyword.value).is_none(),
                    Some(arg) if arg == "detail" => {
                        last == EXCEPTION && Literal::detail(&keyword.value).is_none()
                    }
                    Some(_) => false,
                })
        }
        _ => false,
    }
}

/// `HTTP_404_NOT_FOUND`, `get_object_or_404`, or any use of `HTTPStatus`.
fn names_status(name: &str, value: &Literal) -> bool {
    matches!(value, Literal::Status(status)
        if name == "HTTPStatus" || name.contains(&status.to_string()))
}

/// Whether `other` runs only for requests that `handler` does not serve: a
/// handler of the same router that nothing names, at paths that cannot match.
fn other_request_only(
    other: &PythonOwner,
    handler: &PythonOwner,
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let named_once = sources
        .iter()
        .filter(|(file, _)| !is_test_file(file))
        .map(|(file, source)| {
            if *file == other.file {
                super::route_client::word_count(source, &other.name).saturating_sub(1)
            } else {
                usize::from(mentions_identifier(source, &other.name))
            }
        })
        .sum::<usize>()
        == 0;
    named_once
        && other.name != handler.name
        && other.file == handler.file
        && !other.route_paths.is_empty()
        && other.dynamic_route_decorators.is_empty()
        && other
            .route_receivers
            .iter()
            .chain(&handler.route_receivers)
            .all(|receiver| Some(receiver) == handler.route_receivers.first())
        && other.route_paths.iter().enumerate().all(|(at, path)| {
            handler.route_paths.iter().enumerate().all(|(own, served)| {
                paths_differ(path, served)
                    || verbs_differ(other.route_methods.get(at), handler.route_methods.get(own))
            })
        })
}

/// Whether no request path matches both route templates.
fn paths_differ(left: &str, right: &str) -> bool {
    if [left, right].iter().any(|path| path.contains(":path")) {
        return false;
    }
    let left: Vec<&str> = left.trim_matches('/').split('/').collect();
    let right: Vec<&str> = right.trim_matches('/').split('/').collect();
    left.len() != right.len()
        || left
            .iter()
            .zip(&right)
            .any(|(left, right)| !left.contains('{') && !right.contains('{') && left != right)
}

fn verbs_differ(left: Option<&Vec<String>>, right: Option<&Vec<String>>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => {
            !left.is_empty() && !right.is_empty() && !left.iter().any(|verb| right.contains(verb))
        }
        _ => false,
    }
}

/// The assertions of the tests that request this route and pin a value only
/// the changed raise produces.
pub(super) fn raised_literal_credits<'a>(
    edit: &RaisedLiteralEdit,
    handler: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'a>],
) -> Vec<RaisedLiteralCredit<'a>> {
    candidates
        .iter()
        .filter(|candidate| candidate.relation == PythonRelationKind::ApiClientRouteCall)
        .filter_map(|candidate| {
            let test = candidate.test;
            let request = sole_request(test)?;
            test.assertions.iter().find_map(|assertion| {
                if !straight_line_assertion(test, assertion) {
                    return None;
                }
                let pinned = pinned_value(&assertion_expression(assertion)?, &request, &edit.old)?;
                let pins_new = if pinned == edit.old && edit.old_is_sole {
                    false
                } else if pinned == edit.new && edit.new_is_sole {
                    true
                } else {
                    return None;
                };
                if pinned == Literal::Status(NOT_FOUND) && !edit.reaching_files.contains(&test.file)
                {
                    return None;
                }
                Some(RaisedLiteralCredit {
                    credit: ModuleValueCredit {
                        test,
                        assertion,
                        constant: edit.old.keyword().to_string(),
                        old: edit.old.spelled(),
                        new: edit.new.spelled(),
                        reader: Some(handler.name.clone()),
                    },
                    pins_new,
                })
            })
        })
        .collect()
}

/// How an assertion can name the response of a test's one request.
struct Request {
    /// The variable it is assigned to, bound once in the test.
    local: Option<String>,
    callee: String,
}

fn sole_request(test: &PythonTest) -> Option<Request> {
    let Mod::Module(module) = parse_module_result(Path::new("t.py"), &test.body_text).ok()? else {
        return None;
    };
    let mut requests: Vec<String> = Vec::new();
    let mut stored: Vec<String> = Vec::new();
    let mut opaque = false;
    visit_exprs_in_statements(&module.body, &mut |expr| match expr {
        Expr::Call(call) => {
            if let Expr::Attribute(func) = call.func.as_ref()
                && REQUEST_METHODS.contains(&func.attr.as_str())
            {
                requests.push(expr_full_name(&call.func).unwrap_or_default());
            }
        }
        Expr::Name(name) if name.ctx == ExprContext::Store => stored.push(name.id.to_string()),
        Expr::Attribute(node) => opaque |= node.ctx != ExprContext::Load,
        _ => {}
    });
    let [callee] = requests.as_slice() else {
        return None;
    };
    if opaque || callee.is_empty() {
        return None;
    }
    let mut local = None;
    visit_statements(&module.body, &mut |stmt| {
        if let Stmt::Assign(assign) = stmt
            && let [Expr::Name(target)] = assign.targets.as_slice()
            && is_request(&assign.value, callee)
            && stored
                .iter()
                .filter(|name| name.as_str() == target.id.as_str())
                .count()
                == 1
        {
            local = Some(target.id.to_string());
        }
    });
    Some(Request {
        local,
        callee: callee.clone(),
    })
}

/// `callee(...)`, awaited or not.
fn is_request(expr: &Expr, callee: &str) -> bool {
    match expr {
        Expr::Await(node) => is_request(&node.value, callee),
        Expr::Call(call) => expr_full_name(&call.func).as_deref() == Some(callee),
        _ => false,
    }
}

/// The value an equality pins on the response: its status, its whole body
/// `{"detail": <text>}`, or that key of the body.
fn pinned_value(condition: &Expr, request: &Request, kind: &Literal) -> Option<Literal> {
    let Expr::Compare(compare) = condition else {
        return None;
    };
    let ([CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
        return None;
    };
    let is_response = |expr: &Expr| match expr {
        Expr::Name(name) => request.local.as_deref() == Some(name.id.as_str()),
        other => is_request(other, &request.callee),
    };
    let is_body = |expr: &Expr| {
        matches!(expr, Expr::Call(call)
            if call.args.is_empty()
                && call.keywords.is_empty()
                && matches!(call.func.as_ref(), Expr::Attribute(func)
                    if func.attr.as_str() == "json" && is_response(&func.value)))
    };
    let read = |observed: &Expr, expected: &Expr| match kind {
        Literal::Status(_) => match observed {
            Expr::Attribute(node)
                if node.attr.as_str() == "status_code" && is_response(&node.value) =>
            {
                Literal::status(expected)
            }
            _ => None,
        },
        Literal::Detail(_) => match (observed, expected) {
            (Expr::Subscript(node), _) if is_body(&node.value) => (Literal::detail(&node.slice)?
                == Literal::Detail("detail".to_string()))
            .then(|| Literal::detail(expected))?,
            (_, Expr::Dict(dict)) if is_body(observed) => {
                let ([Some(key)], [text]) = (dict.keys.as_slice(), dict.values.as_slice()) else {
                    return None;
                };
                (Literal::detail(key)? == Literal::Detail("detail".to_string()))
                    .then(|| Literal::detail(text))?
            }
            _ => None,
        },
    };
    read(&compare.left, right).or_else(|| read(right, &compare.left))
}

#[cfg(test)]
#[path = "raised_response/tests.rs"]
mod tests;
