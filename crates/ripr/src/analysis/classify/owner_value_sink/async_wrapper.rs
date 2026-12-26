//! #20329: async wrappers hand back a container around the owner's value,
//! not the value.
//!
//! `tokio::spawn(over(10)).await` is a `Result<bool, JoinError>`,
//! `join_all([over(10)]).await` is a `Vec<bool>`, `stream::once(over(10))`
//! is a stream of one item and `over(10).now_or_never()` is an
//! `Option<bool>`. A shape-only read of any of them (`.is_ok()`, `.len()`,
//! `.count()`, `.is_some()`, `handle.is_finished()`) passes for either
//! version of `over`. The one-argument forwarding reading would call each of
//! them the owner's value, and then every method of it a read of that value.
//!
//! This module only names the wrappers. The caller reads a named wrapper as
//! a container ([`super::Sink::Payload`]), so the existing payload rules
//! decide: `.unwrap()` and `.expect(..)` take the value out, a whole
//! comparison (`== Ok(false)`, `== [false]`) still reaches, and a shape-only
//! read masks. The names are matched by spelling, so a test's own
//! one-argument `spawn` helper reads as a container too. That direction only
//! withholds.

use ra_ap_syntax::ast::{self, HasArgList};

/// Free functions that start a task and hand back its join handle. Awaited,
/// the handle is a `Result` around the task's output.
const TASK_SPAWNERS: &[&str] = &["spawn", "spawn_local", "spawn_blocking"];

/// Free functions that drive a collection of futures and hand back the
/// collection of their outputs.
const OUTPUT_COLLECTORS: &[&str] = &["join_all", "try_join_all"];

/// Stream constructors, counted only behind a `stream` or `tokio_stream`
/// path segment (`stream::iter`, `futures::stream::once`,
/// `tokio_stream::iter`). A bare `iter(..)` or `once(..)` may be anything.
const STREAM_CONSTRUCTORS: &[&str] = &["iter", "once"];

/// Path segments that qualify a stream constructor.
const STREAM_MODULES: &[&str] = &["stream", "tokio_stream"];

/// Zero-argument future methods that hand back a variant around the output:
/// `FutureExt::now_or_never` (`Option`) and `FutureExt::catch_unwind`
/// (a future of `Result`).
const OUTPUT_WRAPPING_METHODS: &[&str] = &["now_or_never", "catch_unwind"];

/// Whether a call of `callee`, whose last segment is `name`, hands back a
/// container around its argument's output.
pub(super) fn call_wraps_output(callee: &ast::Path, name: &str) -> bool {
    let name = name.trim_start_matches("r#");
    if TASK_SPAWNERS.contains(&name) || OUTPUT_COLLECTORS.contains(&name) {
        return true;
    }
    STREAM_CONSTRUCTORS.contains(&name)
        && callee
            .qualifier()
            .and_then(|qualifier| qualifier.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|module| STREAM_MODULES.contains(&module.text().trim_start_matches("r#")))
}

/// Whether the zero-argument method `name` hands back a variant around the
/// output of the future it is called on.
pub(super) fn method_wraps_output(name: &str, argument_count: usize) -> bool {
    argument_count == 0 && OUTPUT_WRAPPING_METHODS.contains(&name.trim_start_matches("r#"))
}

/// Future methods that hand their closure the output and answer with what the
/// closure returns.
const OUTPUT_MAPPING_METHODS: &[&str] = &["map", "then"];

/// The body of `|_| ..` in an awaited `future.map(|_| ..)`: what the await
/// yields in place of the output. Only an awaited call is asked, since `map` on
/// an `Option` keeps the variant.
pub(super) fn discarding_body(call: &ast::MethodCallExpr) -> Option<ast::Expr> {
    let name = call.name_ref()?;
    if !OUTPUT_MAPPING_METHODS.contains(&name.text().trim_start_matches("r#")) {
        return None;
    }
    let mut arguments = call.arg_list()?.args();
    let (Some(ast::Expr::ClosureExpr(closure)), None) = (arguments.next(), arguments.next()) else {
        return None;
    };
    let mut parameters = closure.param_list()?.params();
    let (Some(only), None) = (parameters.next(), parameters.next()) else {
        return None;
    };
    matches!(only.pat(), Some(ast::Pat::WildcardPat(_))).then(|| closure.body())?
}
