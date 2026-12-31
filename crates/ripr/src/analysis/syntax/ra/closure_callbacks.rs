//! Closure-callback helper shape (#9981).
//!
//! ```text
//! fn run_test(expected: &str, f: impl FnOnce() -> String) {
//!     let got = f();
//!     assert_eq!(got, expected);
//! }
//! #[test] fn a() { run_test("hi bob", || greet("bob")); }
//! ```
//!
//! Two parser-backed questions, one per side. The test side asks which
//! argument positions of a direct call to the helper hold a closure literal
//! whose body makes a call that runs when the closure is invoked (a call under
//! a nested closure, `async` block or `fn` inside it does not). The helper
//! side asks which of its parameters it invokes as a plain statement-level
//! call. The facts producer credits the
//! helper's assertion through this path only when the two meet, so a closure
//! that this path cannot show to run earns nothing from it. That statement is
//! limited to this closure-callback path. The plain-helper path (a helper that
//! invokes no parameter, so it never runs a closure or only forwards it, the
//! tracing `with_default` shape of #9981) asks [`passes_call_making_closure`]
//! and lends nothing when the test hands it a call-making closure (#9997),
//! except that [`forwarded_callback_params`] lets the facts producer follow
//! one forwarded parameter into a same-file function that eagerly invokes it
//! (#9981 forwarding residual).

use super::*;
use crate::analysis::syntax::node_has_macro_escape;
use crate::analysis::syntax::run_memo::{Product, memoize};
use ra_ap_syntax::ast::HasArgList;

/// A helper parameter the helper body invokes directly (`f()`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InvokedCallbackParam {
    pub(crate) position: usize,
    pub(crate) name: String,
    /// 1-based line, relative to the parsed text, where the invoking
    /// statement ends, and the byte column of that end within the line. An
    /// assertion observes the callback only when it starts at or after this
    /// point, which also orders two statements that share a line.
    pub(crate) end_line: usize,
    pub(crate) end_column: usize,
}

/// A helper parameter the helper body hands, as a bare argument, to another
/// call instead of invoking it (#9981 forwarding residual):
/// `with_default(subscriber, fun);`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ForwardedCallbackParam {
    pub(crate) position: usize,
    pub(crate) name: String,
    /// The receiving callee as written, whitespace removed: a path
    /// (`with_default`, `tracing::subscriber::with_default`) or `.method`.
    pub(crate) callee: String,
    /// The callee's name when it is a single-segment free-function call, the
    /// only spelling a same-file resolution may follow.
    pub(crate) local_callee: Option<String>,
    /// Position of the forwarded name among the receiving call's arguments.
    pub(crate) argument_position: usize,
    /// 1-based line, relative to the parsed text, where the forwarding
    /// statement ends, and the byte column of that end within the line.
    pub(crate) end_line: usize,
    pub(crate) end_column: usize,
}

/// Parameters of the free function in `helper_text` that its body does not
/// invoke but passes, as a bare unparenthesized argument, to a call that is
/// itself a statement the body reaches unconditionally and in order (the
/// same grammar as [`invoked_callback_params`]: `g(.., f, ..);`, a tail
/// `g(f)`, or `let PAT = g(f);`, optionally as the receiver of a method chain
/// such as `g(f).unwrap()`). The parameter must be a plain immutable
/// identifier bound nowhere else, and the forwarding argument must be its only
/// mention in the body (an identifier token count, so a mention inside a macro
/// argument also refuses). An `async fn`, a method (`self`) or an unparsable
/// text yields `None`.
///
/// Forwarding says nothing about whether the receiving call runs the closure;
/// the facts producer decides that, and only for a same-file callee whose own
/// body eagerly invokes the forwarded argument.
pub(crate) fn forwarded_callback_params(helper_text: &str) -> Option<Vec<ForwardedCallbackParam>> {
    let parse = parse_clean_source_file(helper_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if function.async_token().is_some() {
        return None;
    }
    let parameters = function.param_list()?;
    if parameters.self_param().is_some() {
        return None;
    }
    let body = function.body()?;
    let eager = eager_statement_exprs(&body);
    let line_index = LineIndex::new(helper_text);
    let mut forwarded = Vec::new();
    for (position, parameter) in parameters.params().enumerate() {
        let Some(name) = plain_callback_param(&function, &parameter) else {
            continue;
        };
        if eager_invocation_end(&body, &name).is_some() {
            continue;
        }
        let mentions = body
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| {
                token.kind() == ra_ap_syntax::SyntaxKind::IDENT && token.text() == name.as_str()
            })
            .count();
        if mentions != 1 {
            continue;
        }
        let Some((callee, local_callee, argument_position, end)) =
            eager.iter().find_map(|(expression, end)| {
                let (callee, local, argument_position) = forwarding_call(expression, &name)?;
                Some((callee, local, argument_position, *end))
            })
        else {
            continue;
        };
        let end_line = line_index.line_for_range_end(end);
        let line_start = line_index.starts.get(end_line - 1).copied().unwrap_or(0);
        forwarded.push(ForwardedCallbackParam {
            position,
            name,
            callee,
            local_callee,
            argument_position,
            end_line,
            end_column: text_size_to_usize(end).saturating_sub(line_start),
        });
    }
    Some(forwarded)
}

/// Names of the parameters of the free function in `function_text` that are
/// plain identifier patterns (`f`, `mut f`; no `ref`, no `@` subpattern)
/// bound nowhere else in the function (#9478). A call spelled with such a
/// name can only call the argument passed at that position, whatever that
/// argument is, so the helper-credit pass may treat it as an opaque call that
/// names no function. `mut` is admitted: reassigning the parameter changes
/// which function the opaque call runs, and the caller credits none of them.
/// `None` for a method (`self`) or an unparsable text.
///
/// Pure in the text, and asked once per test that calls the helper, so the
/// run memo keeps it (#8629).
pub(crate) fn opaque_callable_param_names(function_text: &str) -> Option<BTreeSet<String>> {
    super::super::run_memo::memoize(
        super::super::run_memo::Product::OpaqueCallableParams,
        0,
        function_text,
        || opaque_callable_param_names_uncached(function_text),
    )
}

fn opaque_callable_param_names_uncached(function_text: &str) -> Option<BTreeSet<String>> {
    let parse = parse_clean_source_file(function_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let parameters = function.param_list()?;
    if parameters.self_param().is_some() {
        return None;
    }
    let mut names = BTreeSet::new();
    for parameter in parameters.params() {
        let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
            continue;
        };
        if pattern.at_token().is_some() || pattern.ref_token().is_some() {
            continue;
        }
        let Some(name) = pattern.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let bindings = function
            .syntax()
            .descendants()
            .filter(|node| node != function.syntax())
            .filter_map(|node| ast::AnyHasName::cast(node).and_then(|named| named.name()))
            .filter(|bound| bound.text() == name)
            .count();
        if bindings == 1 {
            names.insert(name);
        }
    }
    Some(names)
}

/// The names an assertion in the free function in `function_text` may read
/// when the helper's `called` parameters run opaque function values (#9478).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LendableNames {
    /// Every name the function binds: parameters and any pattern or item
    /// binding in its body.
    pub(crate) bound: BTreeSet<String>,
    /// The bound names an assertion may read: immutable plain parameters that
    /// are not `called`, are bound once, and whose type cannot be written
    /// through (`read_only_type`); then, to a fixed point, the immutable
    /// single-binding names of a `for` pattern whose iterable reads only such
    /// names or unbound paths.
    pub(crate) readable: BTreeSet<String>,
}

/// [`LendableNames`] for the free function in `function_text`. An allowlist,
/// not a taint walk: a value an opaque parameter call produced can reach a
/// local through any store (`s.push(f(v))`, `*slot = f(v)` through a `&mut`
/// alias, a block inside a macro argument), and no forward walk names them
/// all. An immutable parameter of a read-only type cannot be rebound or
/// written through except by interior mutability behind a shared borrow
/// (#18658). `None` for a method (`self`) or an unparsable text.
///
/// Pure in the text and the names, and asked once per test that calls the
/// helper, so the run memo keeps it (#8629).
pub(crate) fn lendable_names(function_text: &str, called: &[String]) -> Option<LendableNames> {
    super::super::run_memo::memoize_with(
        super::super::run_memo::Product::LendableNames,
        0,
        &called.join("\0"),
        function_text,
        || lendable_names_uncached(function_text, called),
    )
}

fn lendable_names_uncached(function_text: &str, called: &[String]) -> Option<LendableNames> {
    let parse = parse_clean_source_file(function_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let parameters = function.param_list()?;
    if parameters.self_param().is_some() {
        return None;
    }
    let mut counts = BTreeMap::<String, usize>::new();
    for node in function.syntax().descendants() {
        if node == *function.syntax() {
            continue;
        }
        if let Some(name) = ast::AnyHasName::cast(node).and_then(|named| named.name()) {
            *counts.entry(name.text().to_string()).or_default() += 1;
        }
    }
    let once = |name: &str| counts.get(name) == Some(&1);
    let immutable_plain = |pattern: &ast::IdentPat| {
        pattern.mut_token().is_none()
            && pattern.ref_token().is_none()
            && pattern.at_token().is_none()
    };
    let generics: BTreeSet<String> = function
        .generic_param_list()
        .map(|list| {
            list.type_or_const_params()
                .filter_map(|param| param.name().map(|name| name.text().to_string()))
                .collect()
        })
        .unwrap_or_default();
    let mut readable = BTreeSet::new();
    for parameter in parameters.params() {
        let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
            continue;
        };
        let Some(name) = pattern.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let read_only = parameter
            .ty()
            .is_some_and(|ty| read_only_type(&ty, &generics, false));
        if immutable_plain(&pattern) && once(&name) && !called.contains(&name) && read_only {
            readable.insert(name);
        }
    }
    let bound: BTreeSet<String> = counts.keys().cloned().collect();
    loop {
        let before = readable.len();
        for each in function
            .syntax()
            .descendants()
            .filter_map(ast::ForExpr::cast)
        {
            let (Some(pattern), Some(iterable)) = (each.pat(), each.iterable()) else {
                continue;
            };
            let reads_readable = iterable
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| token.kind() == ra_ap_syntax::SyntaxKind::IDENT)
                .all(|token| readable.contains(token.text()) || !bound.contains(token.text()));
            let names: Vec<ast::IdentPat> = pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .collect();
            let plain = names.iter().all(|ident| {
                immutable_plain(ident) && ident.name().is_some_and(|name| once(name.text()))
            });
            if reads_readable && plain {
                readable.extend(
                    names
                        .iter()
                        .filter_map(|ident| ident.name().map(|name| name.text().to_string())),
                );
            }
        }
        if readable.len() == before {
            return Some(LendableNames { bound, readable });
        }
    }
}

/// Whether an immutable binding of type `ty` can never be written through.
/// An allowlist, because a type's text cannot show what a path names: `type
/// Slot<'a> = &'a mut bool` and a struct holding `&'a mut bool` both let
/// `*slot = ..` or `*hold.r = ..` write through an immutable binding (second
/// review of #9478). Readable by value: primitives, `String` and the
/// function's own type parameters (no `*t = ..` or `&mut self` call typechecks
/// on a bare `T`), and tuples, arrays and slices of those. Behind a shared
/// reference any path is readable, since `&&mut T` cannot be written through,
/// unless its text names `mut`, `impl`, `dyn`, or a known interior-mutable
/// type (#18658).
fn read_only_type(ty: &ast::Type, generics: &BTreeSet<String>, behind_shared: bool) -> bool {
    const OWNED_READ_ONLY: [&str; 18] = [
        "bool", "char", "str", "String", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16",
        "i32", "i64", "i128", "isize", "f32", "f64",
    ];
    match ty {
        ast::Type::RefType(reference) => {
            reference.mut_token().is_none()
                && reference
                    .ty()
                    .is_some_and(|inner| read_only_type(&inner, generics, true))
        }
        ast::Type::PathType(path) if behind_shared => !shared_borrow_type_forbidden(path),
        ast::Type::PathType(path) => {
            let text = path.syntax().text().to_string();
            OWNED_READ_ONLY.contains(&text.as_str()) || generics.contains(&text)
        }
        ast::Type::TupleType(tuple) => tuple
            .fields()
            .all(|field| read_only_type(&field, generics, behind_shared)),
        ast::Type::SliceType(slice) => slice
            .ty()
            .is_some_and(|inner| read_only_type(&inner, generics, behind_shared)),
        ast::Type::ArrayType(array) => array
            .ty()
            .is_some_and(|inner| read_only_type(&inner, generics, behind_shared)),
        ast::Type::ParenType(paren) => paren
            .ty()
            .is_some_and(|inner| read_only_type(&inner, generics, behind_shared)),
        _ => false,
    }
}

const INTERIOR_MUTABILITY_IDENTS: &[&str] = &[
    "Cell",
    "RefCell",
    "UnsafeCell",
    "OnceCell",
    "OnceLock",
    "LazyCell",
    "LazyLock",
    "Mutex",
    "RwLock",
];

/// Whether a path type behind a shared borrow may be mutated through (#18658).
fn shared_borrow_type_forbidden(path: &ast::PathType) -> bool {
    path.syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| match token.text() {
            "mut" | "impl" | "dyn" => true,
            text if token.kind() == ra_ap_syntax::SyntaxKind::IDENT => {
                INTERIOR_MUTABILITY_IDENTS.contains(&text) || text.starts_with("Atomic")
            }
            _ => false,
        })
}

/// One function of a file and the module-level `static` names it can see.
#[derive(Clone, Debug, PartialEq, Eq)]
struct FnVisibleStatics {
    name: String,
    start_line: usize,
    end_line: usize,
    /// Shared by every function of one module.
    statics: Arc<BTreeSet<String>>,
}

/// The module-level `static` names each function of one file can see, read
/// from one parse. A file's tests ask about its helpers one test at a time,
/// and each question used to parse the whole file again (#19968).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModuleStaticsByFn {
    functions: Arc<Vec<FnVisibleStatics>>,
}

impl ModuleStaticsByFn {
    /// `static` item names visible to the free function on `fn_line` named
    /// `fn_name`. `None` when the file holds no such function, or more than
    /// one.
    pub(crate) fn visible_to(&self, fn_line: usize, fn_name: &str) -> Option<&BTreeSet<String>> {
        let mut functions = self.functions.iter().filter(|function| {
            function.name == fn_name
                && function.start_line <= fn_line
                && fn_line <= function.end_line
        });
        let function = functions.next()?;
        functions
            .next()
            .is_none()
            .then_some(function.statics.as_ref())
    }
}

/// [`ModuleStaticsByFn`] of `source`. `None` when it does not parse.
pub(crate) fn module_statics_by_fn(source: &str) -> Option<ModuleStaticsByFn> {
    memoize(Product::ModuleStaticsByFn, 0, source, || {
        module_statics_by_fn_uncached(source)
    })
}

fn module_statics_by_fn_uncached(source: &str) -> Option<ModuleStaticsByFn> {
    let parse = parse_clean_source_file(source)?;
    let tree = parse.tree();
    let line_index = LineIndex::new(source);
    let module_items = |node: &ra_ap_syntax::SyntaxNode| {
        ast::Module::cast(node.clone()).and_then(|module| module.item_list())
    };
    let mut functions = Vec::new();
    // The statics in scope at the walk's position: the file's own, then those
    // of each inline module around it, outer to inner.
    let mut visible = vec![Arc::new(
        static_names(tree.items()).collect::<BTreeSet<_>>(),
    )];
    for event in tree.syntax().preorder() {
        match event {
            ra_ap_syntax::WalkEvent::Enter(node) => {
                if let Some(list) = module_items(&node) {
                    let mut names = visible.last().map(|names| (**names).clone())?;
                    names.extend(static_names(list.items()));
                    visible.push(Arc::new(names));
                } else if let Some(function) = ast::Fn::cast(node)
                    && let Some(name) = function.name()
                {
                    let range = function.syntax().text_range();
                    functions.push(FnVisibleStatics {
                        name: name.text().to_string(),
                        start_line: line_index.line(range.start()),
                        end_line: line_index.line(range.end()),
                        statics: Arc::clone(visible.last()?),
                    });
                }
            }
            ra_ap_syntax::WalkEvent::Leave(node) => {
                if module_items(&node).is_some() {
                    visible.pop();
                }
            }
        }
    }
    Some(ModuleStaticsByFn {
        functions: Arc::new(functions),
    })
}

/// The names the `static` items among `items` declare.
fn static_names(items: impl Iterator<Item = ast::Item>) -> impl Iterator<Item = String> {
    items.filter_map(|item| match item {
        ast::Item::Static(item) => item
            .name()
            .map(|name| name.text().trim_start_matches("r#").to_string()),
        _ => None,
    })
}

/// Whether the free function in `function_text` never names its parameter at
/// `position`: a `_` pattern, or a plain identifier (no `@` subpattern) with
/// no identifier token of that name in the body, so the argument passed there
/// is never used and a closure passed there never runs (#9981). `Some(false)`
/// for any other pattern or a mentioned name; `None` for a method (`self`),
/// a missing parameter or an unparsable text.
pub(crate) fn param_never_mentioned(function_text: &str, position: usize) -> Option<bool> {
    let parse = parse_clean_source_file(function_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let parameters = function.param_list()?;
    if parameters.self_param().is_some() {
        return None;
    }
    let parameter = parameters.params().nth(position)?;
    let name = match parameter.pat()? {
        ast::Pat::WildcardPat(_) => return Some(true),
        ast::Pat::IdentPat(pattern) if pattern.pat().is_none() => {
            pattern.name()?.text().to_string()
        }
        _ => return Some(false),
    };
    let body = function.body()?;
    Some(
        !body
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .any(|token| {
                token.kind() == ra_ap_syntax::SyntaxKind::IDENT && token.text() == name.as_str()
            }),
    )
}

/// The call in a statement expression that receives `name` as a bare
/// argument: the expression itself, or the receiver of a method chain on it
/// (`with_default(f).unwrap()`), which is evaluated first and in full. Yields
/// the callee spelling, single-segment name and argument position.
fn forwarding_call(expression: &ast::Expr, name: &str) -> Option<(String, Option<String>, usize)> {
    let mut current = expression.clone();
    loop {
        if let Some((callee, local, arguments)) = forwarding_call_parts(&current)
            && let Some(position) = arguments.args().position(|argument| {
                matches!(&argument, ast::Expr::PathExpr(path)
                    if path.path().is_some_and(|path| path.qualifier().is_none()
                        && path.segment().and_then(|segment| segment.name_ref())
                            .is_some_and(|reference| reference.text() == name)))
            })
        {
            return Some((callee, local, position));
        }
        let ast::Expr::MethodCallExpr(method) = current else {
            return None;
        };
        current = method.receiver()?;
    }
}

/// The callee spelling, single-segment name and argument list of a call or
/// method call. A computed callee (`(g)(f)`, `self.g(f)` field call) yields
/// `None`.
fn forwarding_call_parts(expression: &ast::Expr) -> Option<(String, Option<String>, ast::ArgList)> {
    match expression {
        ast::Expr::CallExpr(call) => {
            let ast::Expr::PathExpr(path) = call.expr()? else {
                return None;
            };
            let spelling: String = path
                .syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect();
            Some((spelling, single_segment_callee(call), call.arg_list()?))
        }
        ast::Expr::MethodCallExpr(method) => Some((
            format!(".{}", method.name_ref()?.text()),
            None,
            method.arg_list()?,
        )),
        _ => None,
    }
}

/// Argument positions at which any call to `helper` in `test_text`, reached or
/// not, passes an argument that holds a call-making closure literal or a name
/// bound earlier to one (the [`passes_call_making_closure`] reading, per
/// position). Unlike that reading, a closure whose body holds a macro call
/// (`|| my_macro!(greet("bob"))`) also counts here: the macro may expand to the
/// owner call, and counting it can only withhold credit. The forwarding credit (#9981) requires this set to be exactly
/// the forwarded position, so a second closure the helper never runs cannot
/// carry the owner call. `None` when the text does not parse cleanly.
pub(crate) fn call_making_closure_positions(
    test_text: &str,
    helper: &str,
) -> Option<BTreeSet<usize>> {
    let parse = parse_clean_source_file(test_text)?;
    let mut positions = BTreeSet::new();
    for call in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|call| single_segment_callee(call).as_deref() == Some(helper))
    {
        let Some(arguments) = call.arg_list() else {
            continue;
        };
        for (position, argument) in arguments.args().enumerate() {
            if holds_code_running_closure(argument.syntax(), CountsMacros::Yes)
                || retained_callback_name(argument).is_some_and(|name| {
                    bound_to_code_running_closure(&call, &name, CountsMacros::Yes)
                })
            {
                positions.insert(position);
            }
        }
    }
    Some(positions)
}

/// Argument positions at which a direct call to `helper` in `test_text`
/// passes a closure literal whose body makes a call that runs when the
/// closure is invoked (not one under a nested closure, `async` block or `fn`).
/// The helper call itself must be a statement the test body reaches
/// unconditionally and in order. `None` when the text does not parse cleanly.
pub(crate) fn closure_argument_positions(test_text: &str, helper: &str) -> Option<BTreeSet<usize>> {
    // Pure in the text and helper name; the overlapping indexes of one run
    // credit the same tests and re-read the same bodies.
    crate::analysis::syntax::run_memo::memoize_with(
        crate::analysis::syntax::run_memo::Product::ClosureArgumentPositions,
        0,
        helper,
        test_text,
        || closure_argument_positions_uncached(test_text, helper),
    )
}

fn closure_argument_positions_uncached(test_text: &str, helper: &str) -> Option<BTreeSet<usize>> {
    let parse = parse_clean_source_file(test_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let body = function.body()?;
    let mut positions = BTreeSet::new();
    for (expression, _) in eager_statement_exprs(&body) {
        let ast::Expr::CallExpr(call) = expression else {
            continue;
        };
        if single_segment_callee(&call).as_deref() != Some(helper) {
            continue;
        }
        let Some(arguments) = call.arg_list() else {
            continue;
        };
        for (position, argument) in arguments.args().enumerate() {
            let ast::Expr::ClosureExpr(closure) = argument else {
                continue;
            };
            // An `async` closure only builds a future when invoked.
            if closure.async_token().is_some() {
                continue;
            }
            // The call must run when the closure is invoked, so a call under
            // a nested closure, `async` block or `fn` inside it does not count.
            let makes_call = closure.body().is_some_and(|closure_body| {
                closure_body.syntax().descendants().any(|node| {
                    (ast::CallExpr::can_cast(node.kind())
                        || ast::MethodCallExpr::can_cast(node.kind()))
                        && !node
                            .ancestors()
                            .take_while(|ancestor| ancestor != closure.syntax())
                            .any(|ancestor| {
                                ast::ClosureExpr::can_cast(ancestor.kind())
                                    || ast::Fn::can_cast(ancestor.kind())
                                    || ast::BlockExpr::cast(ancestor)
                                        .is_some_and(|block| block.async_token().is_some())
                            })
                })
            });
            if makes_call {
                positions.insert(position);
            }
        }
    }
    Some(positions)
}

/// Whether any call to `helper` in `test_text`, reached or not, passes an
/// argument that contains a closure literal whose body holds a call, or a
/// name (possibly cloned) the test bound earlier to one. The plain-helper path
/// asks this of
/// a helper that never invokes a parameter directly (#9997): such a helper
/// either never runs the closure or only forwards it, so its assertions cannot
/// be shown to observe what the closure called. Deliberately broader than
/// [`closure_argument_positions`]: no eager-reach, `async` or nested-call
/// exemption applies, because this only withholds. Text that does not
/// parse cleanly answers `true`.
///
/// A named argument (`c`, `&c`, `(c)`) is withheld when a `let c = <call-making
/// closure value>` — a closure literal with a call, a `Box`/`Rc`/`Arc::new` of
/// one, or an alias/clone chain to either (up to four hops, then fail-closed) — (the
/// literal bare, `&`-borrowed or parenthesized) precedes the helper call in a
/// block that encloses it. Rebinding, `mut` and shadowing do not exempt it: any
/// such earlier binding withholds, so a later `let c = 5` is a missed advisory
/// rather than a guess about which binding the name reaches. A binding in a
/// block that does not enclose the call is another name and does not count.
/// An argument or initializer may retain that name through zero-argument,
/// nongeneric `.clone()` calls (#13219). This only withholds: recognizing the
/// spelling neither establishes `Clone` dispatch nor grants callback execution.
/// Function items passed by name are not recognized.
pub(crate) fn passes_call_making_closure(test_text: &str, helper: &str) -> bool {
    // Pure in the text and the helper name; the helper-credit pass asks it
    // once per (test, helper call) in every overlapping index of a diff run.
    super::super::run_memo::memoize_with(
        super::super::run_memo::Product::CallMakingClosure,
        0,
        helper,
        test_text,
        || passes_call_making_closure_uncached(test_text, helper),
    )
}

/// [`passes_call_making_closure`] for many `(test_text, helper)` queries under
/// the same memo key, the scope's misses computed on the rayon pool (#12947).
pub(crate) fn passes_call_making_closure_many(queries: &[(&str, &str)]) -> Vec<bool> {
    use super::super::run_memo::{Product, memoize_many_with};
    memoize_many_with(
        Product::CallMakingClosure,
        &text_helper_queries(queries),
        |query| passes_call_making_closure_uncached(query.source, query.extra),
    )
}

/// [`closure_argument_positions`] for many `(test_text, helper)` queries
/// under the same memo key, the scope's misses computed on the rayon pool
/// (#12947).
pub(crate) fn closure_argument_positions_many(
    queries: &[(&str, &str)],
) -> Vec<Option<BTreeSet<usize>>> {
    use super::super::run_memo::{Product, memoize_many_with};
    memoize_many_with(
        Product::ClosureArgumentPositions,
        &text_helper_queries(queries),
        |query| closure_argument_positions_uncached(query.source, query.extra),
    )
}

/// [`invoked_callback_params`] for many helper texts under the same memo
/// key, the scope's misses computed on the rayon pool (#12947).
pub(crate) fn invoked_callback_params_many(
    helper_texts: &[&str],
) -> Vec<Option<Vec<InvokedCallbackParam>>> {
    crate::analysis::syntax::run_memo::memoize_many(
        crate::analysis::syntax::run_memo::Product::InvokedCallbackParams,
        helper_texts,
        invoked_callback_params_uncached,
    )
}

/// `(text, helper name)` as the keys [`super::super::run_memo::memoize_with`]
/// uses for the per-call products above: discriminator 0, the name as the
/// extra query.
fn text_helper_queries<'a>(
    queries: &[(&'a str, &'a str)],
) -> Vec<super::super::run_memo::MemoQuery<'a>> {
    queries
        .iter()
        .map(|(source, extra)| super::super::run_memo::MemoQuery {
            discriminator: 0,
            extra,
            source,
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    static CALL_MAKING_CLOSURE_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Parses [`passes_call_making_closure`] ran on this thread since the last
/// call.
#[cfg(test)]
pub(crate) fn take_call_making_closure_scans() -> usize {
    CALL_MAKING_CLOSURE_SCANS.with(|count| count.replace(0))
}

fn passes_call_making_closure_uncached(test_text: &str, helper: &str) -> bool {
    #[cfg(test)]
    CALL_MAKING_CLOSURE_SCANS.with(|count| count.set(count.get() + 1));
    let Some(parse) = parse_clean_source_file(test_text) else {
        return true;
    };
    let root = parse.tree().syntax().clone();
    root.descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|call| single_segment_callee(call).as_deref() == Some(helper))
        .any(|call| {
            call.arg_list().is_some_and(|arguments| {
                arguments.args().any(|argument| {
                    holds_call_making_closure(argument.syntax())
                        || retained_callback_name(argument)
                            .is_some_and(|name| bound_to_call_making_closure(&call, &name))
                })
            })
        })
}

/// Whether a closure body's macro call counts as code that may call the owner.
/// Only the forwarding-credit position check counts it (#9981); the #9997
/// withholding reading is unchanged.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CountsMacros {
    Yes,
    No,
}

/// Whether `node` holds a closure literal whose body has a call or method call.
/// Any closure inside it counts, so `&|| ..`, `(|| ..)` and `Box::new(|| ..)`
/// do; one inside a nested `fn` item within `node` does not.
fn holds_call_making_closure(node: &ra_ap_syntax::SyntaxNode) -> bool {
    holds_code_running_closure(node, CountsMacros::No)
}

/// [`holds_call_making_closure`], also counting a macro call in the closure
/// body when `macros` is [`CountsMacros::Yes`].
fn holds_code_running_closure(node: &ra_ap_syntax::SyntaxNode, macros: CountsMacros) -> bool {
    node.descendants()
        .filter_map(ast::ClosureExpr::cast)
        .filter(|closure| {
            !closure
                .syntax()
                .ancestors()
                .take_while(|ancestor| ancestor != node)
                .any(|ancestor| ast::Fn::can_cast(ancestor.kind()))
        })
        .any(|closure| {
            closure.body().is_some_and(|body| {
                body.syntax().descendants().any(|inner| {
                    ast::CallExpr::can_cast(inner.kind())
                        || ast::MethodCallExpr::can_cast(inner.kind())
                        || (macros == CountsMacros::Yes && ast::MacroCall::can_cast(inner.kind()))
                })
            })
        })
}

/// A single-segment source name retained through parentheses, borrows and
/// argumentless `.clone()` calls. Other methods and computed receivers do not
/// identify a binding; an ordinary value clone alone must not withhold credit.
fn retained_callback_name(argument: ast::Expr) -> Option<String> {
    match argument {
        ast::Expr::ParenExpr(paren) => retained_callback_name(paren.expr()?),
        ast::Expr::RefExpr(borrow) => retained_callback_name(borrow.expr()?),
        ast::Expr::MethodCallExpr(method) => {
            if method.name_ref()?.text() != "clone"
                || method.generic_arg_list().is_some()
                || method.arg_list()?.args().next().is_some()
            {
                return None;
            }
            retained_callback_name(method.receiver()?)
        }
        ast::Expr::PathExpr(path) => {
            let path = path.path()?;
            if path.qualifier().is_some() {
                return None;
            }
            Some(path.segment()?.name_ref()?.text().to_string())
        }
        _ => None,
    }
}

/// Whether `call` sits after a `let NAME = <call-making closure value>` in a
/// block that encloses it. The initializer is a closure literal, a smart-pointer
/// `new` of one, or a name retained through aliases/clones of either (depth cap
/// four, then fail-closed withhold).
fn bound_to_call_making_closure(call: &ast::CallExpr, name: &str) -> bool {
    bound_to_code_running_closure(call, name, CountsMacros::No)
}

/// [`bound_to_call_making_closure`] with the macro reading of
/// [`holds_code_running_closure`].
fn bound_to_code_running_closure(call: &ast::CallExpr, name: &str, macros: CountsMacros) -> bool {
    bound_to_call_making_closure_before(
        call.syntax().text_range().start(),
        call.syntax(),
        name,
        0,
        macros,
    )
}

const PLAIN_HELPER_NAMED_BINDING_DEPTH_CAP: u8 = 4;

fn bound_to_call_making_closure_before(
    before: ra_ap_syntax::TextSize,
    context: &ra_ap_syntax::SyntaxNode,
    name: &str,
    depth: u8,
    macros: CountsMacros,
) -> bool {
    if depth > PLAIN_HELPER_NAMED_BINDING_DEPTH_CAP {
        return true;
    }
    context
        .ancestors()
        .filter_map(ast::StmtList::cast)
        .flat_map(|list| list.statements())
        .filter_map(|statement| match statement {
            ast::Stmt::LetStmt(binding) => Some(binding),
            _ => None,
        })
        .filter(|binding| binding.syntax().text_range().end() <= before)
        .filter(|binding| {
            matches!(binding.pat(), Some(ast::Pat::IdentPat(pattern))
                if pattern.name().is_some_and(|bound| bound.text() == name))
        })
        .any(|binding| {
            binding.initializer().is_some_and(|initializer| {
                call_making_closure_initializer(initializer, binding, depth, macros)
            })
        })
}

fn call_making_closure_initializer(
    initializer: ast::Expr,
    binding: ast::LetStmt,
    depth: u8,
    macros: CountsMacros,
) -> bool {
    if closure_literal(initializer.clone())
        .is_some_and(|closure| holds_code_running_closure(closure.syntax(), macros))
    {
        return true;
    }
    if smart_pointer_new_with_call_making_closure(initializer.clone(), macros) {
        return true;
    }
    let Some(alias) = retained_callback_name(initializer) else {
        return false;
    };
    bound_to_call_making_closure_before(
        binding.syntax().text_range().start(),
        binding.syntax(),
        &alias,
        depth.saturating_add(1),
        macros,
    )
}

fn smart_pointer_new_with_call_making_closure(expression: ast::Expr, macros: CountsMacros) -> bool {
    let expression = match expression {
        ast::Expr::ParenExpr(paren) => {
            let Some(inner) = paren.expr() else {
                return false;
            };
            inner
        }
        ast::Expr::RefExpr(borrow) => {
            let Some(inner) = borrow.expr() else {
                return false;
            };
            inner
        }
        other => other,
    };
    let ast::Expr::CallExpr(call) = expression else {
        return false;
    };
    let Some(callee) = call.expr() else {
        return false;
    };
    if !smart_pointer_new_callee(callee) {
        return false;
    };
    let Some(arguments) = call.arg_list() else {
        return false;
    };
    let mut args = arguments.args();
    let Some(first) = args.next() else {
        return false;
    };
    if args.next().is_some() {
        return false;
    }
    closure_literal(first)
        .is_some_and(|closure| holds_code_running_closure(closure.syntax(), macros))
}

fn smart_pointer_new_callee(expression: ast::Expr) -> bool {
    let ast::Expr::PathExpr(path_expr) = expression else {
        return false;
    };
    let Some(path) = path_expr.path() else {
        return false;
    };
    let Some(names) = path_segment_names(&path) else {
        return false;
    };
    match names.as_slice() {
        [a, b] if a == "Box" && b == "new" => true,
        [a, b] if a == "Rc" && b == "new" => true,
        [a, b] if a == "Arc" && b == "new" => true,
        [a, b, c, d] if a == "std" && b == "boxed" && c == "Box" && d == "new" => true,
        [a, b, c, d] if a == "std" && b == "rc" && c == "Rc" && d == "new" => true,
        [a, b, c, d] if a == "std" && b == "sync" && c == "Arc" && d == "new" => true,
        _ => false,
    }
}

fn path_segment_names(path: &ast::Path) -> Option<Vec<String>> {
    let mut names = Vec::new();
    if let Some(qualifier) = path.qualifier() {
        names.extend(path_segment_names(&qualifier)?);
    }
    let segment = path.segment()?;
    if segment.generic_arg_list().is_some() {
        return None;
    }
    names.push(segment.name_ref()?.text().to_string());
    Some(names)
}

fn closure_literal(expression: ast::Expr) -> Option<ast::ClosureExpr> {
    match expression {
        ast::Expr::ParenExpr(paren) => closure_literal(paren.expr()?),
        ast::Expr::RefExpr(borrow) => closure_literal(borrow.expr()?),
        ast::Expr::ClosureExpr(closure) => Some(closure),
        _ => None,
    }
}

/// End of the statement that eagerly invokes `name`, when the function body
/// reaches it unconditionally. The grammar is deliberately small: a direct
/// statement of the body block that is `name(..);`, a tail `name(..)`, or
/// `let PAT = name(..);` (no `else`), preceded only by statements free of
/// `return`, `?`, `break`, `continue` and loops. A call under `if`, `match`,
/// a loop, a closure, an `async` block, a nested `fn` or a macro argument is
/// not admitted, so it stays uncredited rather than guessed at.
fn eager_invocation_end(body: &ast::BlockExpr, name: &str) -> Option<TextSize> {
    eager_statement_exprs(body)
        .into_iter()
        .find_map(|(expression, end)| {
            matches!(&expression, ast::Expr::CallExpr(call)
            if single_segment_callee(call).as_deref() == Some(name))
            .then_some(end)
        })
}

/// The expression of each statement a block reaches unconditionally and in
/// order, with the byte offset where the statement ends: `expr;`, a tail
/// expression, and the initializer of a `let` without `else`. The walk stops
/// after a statement that may leave the function or never finish, or that
/// holds a macro this producer cannot see through, so nothing past it is
/// admitted as eager.
fn eager_statement_exprs(body: &ast::BlockExpr) -> Vec<(ast::Expr, TextSize)> {
    let Some(list) = body.stmt_list() else {
        return Vec::new();
    };
    let mut reached = Vec::new();
    for statement in list.statements() {
        let expression = match &statement {
            ast::Stmt::ExprStmt(expression) => expression.expr(),
            ast::Stmt::LetStmt(binding) if binding.let_else().is_none() => binding.initializer(),
            _ => None,
        };
        // The statement's own operands run before the call: an exit or an
        // opaque macro anywhere in it (`run({ return; x }, ..)`) means the
        // call may never run, so it is not yielded either.
        let barrier =
            may_exit_early(statement.syntax()) || node_has_macro_escape(statement.syntax());
        if let Some(expression) = expression
            && !barrier
        {
            reached.push((expression, statement.syntax().text_range().end()));
        }
        if barrier {
            return reached;
        }
    }
    if let Some(tail) = list.tail_expr()
        && !may_exit_early(tail.syntax())
        && !node_has_macro_escape(tail.syntax())
    {
        let end = tail.syntax().text_range().end();
        reached.push((tail, end));
    }
    reached
}

/// Whether the callback parameter's identity could change before it is
/// called. Only immutable bare-identifier parameters are admitted, so a `mut`
/// binding is refused outright (assignment forms such as `(f) = g`,
/// `(f,) = (g,)` or `mem::replace(&mut (f), g)` all need `mut`), and so is any
/// `&mut` borrow that mentions the name.
fn identity_may_change(function: &ast::Fn, name: &str, is_mut: bool) -> bool {
    is_mut
        || function.syntax().descendants().any(|node| {
            ast::RefExpr::cast(node).is_some_and(|borrow| {
                borrow.mut_token().is_some()
                    && borrow.syntax().descendants().any(|inner| {
                        ast::NameRef::cast(inner).is_some_and(|reference| reference.text() == name)
                    })
            })
        })
}

/// Start column (byte offset within its line) of each macro invocation that
/// begins on the 1-based `line` of `text`, with the invocation's own text.
/// Comments and strings are not macro invocations, so only real parser sites
/// appear. `None` when the text does not parse cleanly.
pub(crate) fn macro_call_columns(text: &str, line: usize) -> Option<Vec<(String, usize)>> {
    let parse = parse_clean_source_file(text)?;
    let line_index = LineIndex::new(text);
    let line_start = line_index.starts.get(line.checked_sub(1)?).copied()?;
    Some(
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .filter_map(|call| {
                let start = call.path()?.syntax().text_range().start();
                (line_index.line(start) == line).then(|| {
                    (
                        call.syntax().text().to_string(),
                        text_size_to_usize(start).saturating_sub(line_start),
                    )
                })
            })
            .collect(),
    )
}

/// Whether running `node` may leave the function or never finish.
fn may_exit_early(node: &ra_ap_syntax::SyntaxNode) -> bool {
    node.descendants().any(|descendant| {
        matches!(
            descendant.kind(),
            ra_ap_syntax::SyntaxKind::RETURN_EXPR
                | ra_ap_syntax::SyntaxKind::TRY_EXPR
                | ra_ap_syntax::SyntaxKind::BREAK_EXPR
                | ra_ap_syntax::SyntaxKind::CONTINUE_EXPR
                | ra_ap_syntax::SyntaxKind::LOOP_EXPR
                | ra_ap_syntax::SyntaxKind::WHILE_EXPR
                | ra_ap_syntax::SyntaxKind::FOR_EXPR
        ) && {
            // A nested fn, closure or `async` block (the statement itself
            // included) owns its own exits.
            let mut deferred = false;
            for ancestor in descendant.ancestors().skip(1) {
                if ast::ClosureExpr::can_cast(ancestor.kind())
                    || ast::Fn::can_cast(ancestor.kind())
                    || ast::BlockExpr::cast(ancestor.clone())
                        .is_some_and(|block| block.async_token().is_some())
                {
                    deferred = true;
                    break;
                }
                if ancestor == *node {
                    break;
                }
            }
            !deferred
        }
    })
}

/// Parameters of the free function in `helper_text` that its body eagerly
/// invokes (see [`eager_invocation_end`]) as `param(..)`. A
/// parameter counts only as a plain identifier binding that nothing else in
/// the function rebinds, so a shadowing `let` or pattern cannot redirect the
/// call. A method (`self`) or an unparsable text yields `None`.
pub(crate) fn invoked_callback_params(helper_text: &str) -> Option<Vec<InvokedCallbackParam>> {
    crate::analysis::syntax::run_memo::memoize(
        crate::analysis::syntax::run_memo::Product::InvokedCallbackParams,
        0,
        helper_text,
        || invoked_callback_params_uncached(helper_text),
    )
}

fn invoked_callback_params_uncached(helper_text: &str) -> Option<Vec<InvokedCallbackParam>> {
    let parse = parse_clean_source_file(helper_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let parameters = function.param_list()?;
    if parameters.self_param().is_some() {
        return None;
    }
    let body = function.body()?;
    let line_index = LineIndex::new(helper_text);
    let mut invoked = Vec::new();
    for (position, parameter) in parameters.params().enumerate() {
        let Some(name) = plain_callback_param(&function, &parameter) else {
            continue;
        };
        if let Some(end) = eager_invocation_end(&body, &name) {
            let end_line = line_index.line_for_range_end(end);
            let line_start = line_index.starts.get(end_line - 1).copied().unwrap_or(0);
            invoked.push(InvokedCallbackParam {
                position,
                name,
                end_line,
                end_column: text_size_to_usize(end).saturating_sub(line_start),
            });
        }
    }
    Some(invoked)
}

/// The name of a parameter that is a plain, immutable identifier binding
/// nothing else in the function rebinds, so a call spelled with that name can
/// only be a call of the argument the caller passed at that position.
fn plain_callback_param(function: &ast::Fn, parameter: &ast::Param) -> Option<String> {
    let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
        return None;
    };
    if pattern.at_token().is_some() || pattern.ref_token().is_some() {
        return None;
    }
    let name = pattern.name().map(|name| name.text().to_string())?;
    let bindings = function
        .syntax()
        .descendants()
        .filter(|node| node != function.syntax())
        .filter_map(|node| ast::AnyHasName::cast(node).and_then(|named| named.name()))
        .filter(|bound| bound.text() == name)
        .count();
    if bindings != 1 || identity_may_change(function, &name, pattern.mut_token().is_some()) {
        return None;
    }
    Some(name)
}

/// Positions of the parameters of the free function in `helper_text` that its
/// body invokes as `param(..)` on a path every call of the function runs
/// (#11199). Unlike [`invoked_callback_params`] the call may be nested in an
/// argument, an operand or a standard assertion macro
/// (`assert_eq!(f(x), want)`), because the question is only whether the
/// argument is run, not what an assertion observes afterwards. A call under
/// `if`/`match`/a loop, the right side of `&&`/`||`, a closure, an `async`
/// block or a nested `fn`, in an `async fn`, or after a statement that may
/// leave the function or hold an opaque macro, is not admitted. A parameter
/// counts only as a plain identifier binding nothing else rebinds. A method
/// (`self`) or an unparsable text yields `None`.
pub(crate) fn unconditionally_invoked_param_positions(
    helper_text: &str,
) -> Option<BTreeSet<usize>> {
    let parse = parse_clean_source_file(helper_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    // Calling an `async fn` builds a future; the body does not run.
    if function.async_token().is_some() {
        return None;
    }
    let parameters = function.param_list()?;
    if parameters.self_param().is_some() {
        return None;
    }
    let body = function.body()?;
    let eager = eager_statement_exprs(&body);
    let mut positions = BTreeSet::new();
    for (position, parameter) in parameters.params().enumerate() {
        let Some(name) = plain_callback_param(&function, &parameter) else {
            continue;
        };
        if eager
            .iter()
            .any(|(expression, _)| invokes_param_unconditionally(expression.syntax(), &name))
        {
            positions.insert(position);
        }
    }
    Some(positions)
}

/// Whether `root` (one eagerly reached statement expression) calls `name` on
/// a path that always evaluates the call: directly, or as an operand of a
/// standard assertion macro.
fn invokes_param_unconditionally(root: &ra_ap_syntax::SyntaxNode, name: &str) -> bool {
    root.descendants().any(|node| {
        if let Some(call) = ast::CallExpr::cast(node.clone()) {
            single_segment_callee(&call).as_deref() == Some(name)
                && evaluates_unconditionally_within(&node, root)
        } else if let Some(call) = ast::MacroCall::cast(node.clone()) {
            assertion_operands_invoke(&call, name) && evaluates_unconditionally_within(&node, root)
        } else {
            false
        }
    })
}

/// Whether every node from `node` up to `root` evaluates its operand
/// unconditionally and in the enclosing function's own frame: calls, call
/// arguments, borrows, parentheses, field and index reads, tuples, casts,
/// unary operators and binary operators other than the right side of `&&` or
/// `||`. Anything else (a branch, loop, closure, block, `async`, nested item
/// or macro) may skip or defer the call.
fn evaluates_unconditionally_within(
    node: &ra_ap_syntax::SyntaxNode,
    root: &ra_ap_syntax::SyntaxNode,
) -> bool {
    use ra_ap_syntax::SyntaxKind as Kind;
    let mut child = node.clone();
    while child != *root {
        let Some(parent) = child.parent() else {
            return false;
        };
        let admitted = match parent.kind() {
            Kind::CALL_EXPR
            | Kind::ARG_LIST
            | Kind::METHOD_CALL_EXPR
            | Kind::REF_EXPR
            | Kind::PAREN_EXPR
            | Kind::FIELD_EXPR
            | Kind::INDEX_EXPR
            | Kind::TUPLE_EXPR
            | Kind::CAST_EXPR
            | Kind::PREFIX_EXPR
            | Kind::MACRO_EXPR => true,
            Kind::BIN_EXPR => ast::BinExpr::cast(parent.clone()).is_some_and(|binary| {
                let lazy = matches!(
                    binary.op_kind(),
                    Some(ast::BinaryOp::LogicOp(ast::LogicOp::And | ast::LogicOp::Or))
                );
                !lazy || binary.lhs().is_some_and(|lhs| *lhs.syntax() == child)
            }),
            _ => false,
        };
        if !admitted {
            return false;
        }
        child = parent;
    }
    true
}

/// Whether a standard assertion macro evaluates a call of `name` among the
/// operands it always runs (`assert!(a)`, `assert_eq!(a, b)`; the message
/// arguments are not read). The operands are parsed as the arguments of a
/// synthetic call so strings, nesting and commas follow the real grammar; a
/// tree that does not parse cleanly, or a macro this reader does not know,
/// answers `false`.
fn assertion_operands_invoke(call: &ast::MacroCall, name: &str) -> bool {
    let Some(path) = call.path() else {
        return false;
    };
    let operands = match path.syntax().text().to_string().trim() {
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => 2,
        "assert" | "debug_assert" => 1,
        _ => return false,
    };
    let Some(tree) = call.token_tree() else {
        return false;
    };
    let text = tree.syntax().text().to_string();
    let Some(inner) = text.get(1..text.len().saturating_sub(1)) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(&format!(
        "fn ripr_operands() {{ ripr_operands_call({inner}); }}"
    )) else {
        return false;
    };
    let Some(outer) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::CallExpr::cast)
    else {
        return false;
    };
    // The synthetic call must be the wrapper's own, so an operand list that
    // closed the wrapper early cannot smuggle a different call in.
    if single_segment_callee(&outer).as_deref() != Some("ripr_operands_call") {
        return false;
    }
    let Some(arguments) = outer.arg_list() else {
        return false;
    };
    arguments.args().take(operands).any(|operand| {
        operand.syntax().descendants().any(|node| {
            ast::CallExpr::cast(node.clone()).is_some_and(|inner| {
                single_segment_callee(&inner).as_deref() == Some(name)
                    && evaluates_unconditionally_within(&node, operand.syntax())
            })
        })
    })
}

fn single_segment_callee(call: &ast::CallExpr) -> Option<String> {
    let ast::Expr::PathExpr(path) = call.expr()? else {
        return None;
    };
    let path = path.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    Some(path.segment()?.name_ref()?.text().to_string())
}

#[cfg(test)]
mod tests;
