//! Closed syntax of the audited Bolero runner-to-property profile (#10758).
//!
//! This is not provider authority. The facts producer may register a receipt
//! only after a fresh resolved registry edge. Unmatched chains stay limited;
//! local `bolero`/`check`/`for_each` lookalikes acquire no property authority.

use super::parse_clean_source_file;
use ra_ap_syntax::ast::{self, HasAttrs, HasGenericArgs, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode, TextSize};

const MAX_CHAIN_BYTES: usize = 8 * 1024;

/// One `check!().with_type::<T>().for_each(..)` candidate in a test body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BoleroProfile {
    function_offset: TextSize,
    pub(crate) function_line: usize,
    pub(crate) function_name: String,
    pub(crate) for_each_line: usize,
    /// The single type argument of the qualified `with_type::<T>()` call.
    pub(crate) input_type: String,
    /// The chain reached a terminal `for_each` under a qualified check root.
    pub(crate) complete: bool,
}

/// Whether `closure` is the single argument of a qualified Bolero
/// `for_each` and the chain's terminal invocation sits on an eager path
/// candidate in `function`.
pub(crate) fn bolero_for_each_consumer(
    closure: &ast::ClosureExpr,
    function: &ast::Fn,
) -> Option<SyntaxNode> {
    let for_each = bolero_for_each_call(closure)?;
    let body = function.body()?;
    if !body
        .syntax()
        .text_range()
        .contains_range(for_each.syntax().text_range())
    {
        return None;
    }
    let file = function
        .syntax()
        .ancestors()
        .find(|node| ast::SourceFile::can_cast(node.kind()))?;
    let source = file.text().to_string();
    let bolero_bound = file_binds_bolero_check(&source);
    let (input_type, complete) = qualified_chain(for_each.clone(), bolero_bound)?;
    if !complete || input_type.is_empty() {
        return None;
    }
    let parent = for_each.syntax().parent()?;
    Some(parent)
}

pub(crate) fn bolero_profiles(source: &str) -> Vec<BoleroProfile> {
    let Some(parsed) = parse_clean_source_file(source) else {
        return Vec::new();
    };
    let bolero_bound = file_binds_bolero_check(source);
    let lines = super::ra::LineIndex::new(source);
    let mut profiles = Vec::new();
    for function in parsed
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(has_test_attribute)
    {
        let (Some(name), Some(token)) = (function.name(), function.fn_token()) else {
            continue;
        };
        let name = name.text().to_string();
        // TestFact identifies the declaration by its fn token. The syntax node
        // starts at the test attribute, which can be on an earlier line.
        let function_offset = token.text_range().start();
        let function_line = lines.line(function_offset);
        let Some(body) = function.body() else {
            continue;
        };
        for node in body.syntax().descendants() {
            let Some(for_each) = ast::MethodCallExpr::cast(node.clone()) else {
                continue;
            };
            if for_each
                .name_ref()
                .is_none_or(|name| name.text() != "for_each")
            {
                continue;
            }
            let Some((input_type, complete)) = qualified_chain(for_each.clone(), bolero_bound)
            else {
                continue;
            };
            if for_each
                .syntax()
                .ancestors()
                .find_map(ast::Fn::cast)
                .as_ref()
                != Some(&function)
            {
                continue;
            }
            profiles.push(BoleroProfile {
                function_offset,
                function_line,
                function_name: name.clone(),
                for_each_line: lines.line(for_each.syntax().text_range().start()),
                input_type,
                complete,
            });
        }
    }
    profiles
}

fn bolero_for_each_call(closure: &ast::ClosureExpr) -> Option<ast::MethodCallExpr> {
    if closure.async_token().is_some()
        || closure.const_token().is_some()
        || closure.gen_token().is_some()
        || closure
            .syntax()
            .children()
            .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    let params = closure.param_list()?.params().count();
    if params != 1 {
        return None;
    }
    let expression = unparenthesized(closure);
    let args = expression.parent().and_then(ast::ArgList::cast)?;
    if args.args().count() != 1 {
        return None;
    }
    if args
        .args()
        .next()
        .map(|first| first.syntax().clone())
        .as_ref()
        != Some(&expression)
    {
        return None;
    }
    let for_each = args.syntax().parent().and_then(ast::MethodCallExpr::cast)?;
    for_each
        .name_ref()
        .is_some_and(|name| name.text() == "for_each")
        .then_some(for_each)
}

fn has_test_attribute(function: &ast::Fn) -> bool {
    function.attrs().any(|attr| {
        attr.syntax()
            .text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .any(|ch| ch == '#')
            && attr
                .syntax()
                .text()
                .to_string()
                .replace([' ', '\n', '\t'], "")
                .starts_with("#[test")
    })
}

fn qualified_chain(for_each: ast::MethodCallExpr, bolero_bound: bool) -> Option<(String, bool)> {
    if usize::from(for_each.syntax().text_range().len()) > MAX_CHAIN_BYTES {
        return None;
    }
    let mut receiver = for_each.receiver()?;
    let mut input_type = None;
    loop {
        match receiver {
            ast::Expr::MethodCallExpr(call)
                if call
                    .name_ref()
                    .is_some_and(|name| name.text() == "with_type") =>
            {
                if input_type.is_some() {
                    return None;
                }
                input_type = Some(single_type_argument(&call)?);
                receiver = call.receiver()?;
            }
            ast::Expr::MethodCallExpr(_) => return None,
            ast::Expr::MacroExpr(expression) => {
                let macro_call = expression.macro_call()?;
                if !is_bolero_check(&macro_call, bolero_bound) {
                    return None;
                }
                let ty = input_type?;
                return Some((ty, true));
            }
            _ => return None,
        }
    }
}

fn single_type_argument(call: &ast::MethodCallExpr) -> Option<String> {
    let generics = call.generic_arg_list()?;
    let mut args = generics.generic_args();
    let first = args.next()?;
    if args.next().is_some() {
        return None;
    }
    match first {
        ast::GenericArg::TypeArg(type_arg) => Some(compact(&type_arg.syntax().text().to_string())),
        _ => None,
    }
}

fn is_bolero_check(call: &ast::MacroCall, bolero_bound: bool) -> bool {
    let Some(path) = call
        .path()
        .map(|path| compact(&path.syntax().text().to_string()))
    else {
        return false;
    };
    matches!(
        path.as_str(),
        "bolero::check" | "::bolero::check" | "bolero::check!" | "::bolero::check!"
    ) || (bolero_bound && matches!(path.as_str(), "check" | "check!"))
}

fn file_binds_bolero_check(source: &str) -> bool {
    #[cfg(test)]
    BINDING_SCANS.with(|scans| scans.set(scans.get() + 1));
    if source.contains("mod bolero") || source.contains("macro_rules! check") {
        return false;
    }
    source.lines().any(|line| {
        let line = line.split("//").next().unwrap_or(line);
        use_imports_bolero_check(line)
    })
}

#[cfg(test)]
thread_local! {
    /// File-wide `use bolero::check` scans run on this thread, so a test can
    /// prove an unrelated opaque macro does not pay for one.
    static BINDING_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn use_imports_bolero_check(line: &str) -> bool {
    let mut line = line.trim();
    if let Some(rest) = line.strip_prefix("pub(") {
        if let Some(idx) = rest.find(')') {
            line = rest[idx + 1..].trim_start();
        }
    } else if let Some(rest) = line.strip_prefix("pub ") {
        line = rest.trim_start();
    }
    let Some(rest) = line.strip_prefix("use ") else {
        return false;
    };
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("::").unwrap_or(rest);
    let Some(rest) = rest.strip_prefix("bolero::") else {
        return false;
    };
    let rest = rest.trim();
    if let Some(group) = rest.strip_prefix('{') {
        let group = group.split('}').next().unwrap_or(group);
        return group
            .split(',')
            .any(|item| matches!(item.trim(), "check" | "*"));
    }
    let item = rest.split(';').next().unwrap_or(rest).trim();
    matches!(item, "check" | "*")
}

/// A qualified terminal Bolero chain may keep `check!` opaque at function scope
/// while callback assertions are admitted through [`bolero_for_each_consumer`].
pub(crate) fn bolero_macro_escape_allowed(
    function: &ast::Fn,
    module_source: &str,
    macro_path: &str,
) -> bool {
    let path = compact(macro_path);
    // The file-wide `use bolero::check` scan only matters for a bare `check`
    // path, so every other opaque macro skips it. The owner-pin context check
    // asks once per test function with an opaque macro, and each ask rescanned
    // the whole module source line by line.
    let qualified_path = matches!(
        path.as_str(),
        "bolero::check" | "::bolero::check" | "bolero::check!" | "::bolero::check!"
    ) || (matches!(path.as_str(), "check" | "check!")
        && file_binds_bolero_check(module_source));
    if !qualified_path {
        return false;
    }
    let Some(token) = function.fn_token() else {
        return false;
    };
    let function_offset = token.text_range().start();
    bolero_profiles(module_source)
        .into_iter()
        .any(|profile| profile.complete && profile.function_offset == function_offset)
}

fn compact(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

fn unparenthesized(closure: &ast::ClosureExpr) -> SyntaxNode {
    let mut expression = closure.syntax().clone();
    while let Some(parent) = expression
        .parent()
        .filter(|node| ast::ParenExpr::can_cast(node.kind()))
    {
        expression = parent;
    }
    expression
}

#[cfg(test)]
mod tests;
