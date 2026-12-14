//! Client response bindings for the route-response credit (#13869).

use super::*;

/// Local names that hold the response of a call to one of the owner's routes
/// through a client built over the owner's own application (#13869): the
/// name is bound once, to that call, in the test body. Only these names let a
/// bound response assertion stand for the handler's returned value; an
/// unidentified or rival application or a rebound name yields nothing. An
/// inline call in the assertion itself is handled separately by
/// [`identified_route_response_inline_prefixes`].
pub(in super::super) fn identified_route_response_names(
    test: &PythonTest,
    owner: &PythonOwner,
) -> Vec<String> {
    if owner.route_paths.is_empty() {
        return Vec::new();
    }
    let receivers = super::super::route_client::client_receivers(&test.body_text);
    let mut names = Vec::new();
    // The names bound once to a call of each receiver and verb, computed once
    // per lookup rather than once per route or assignment.
    let mut bound_once: HashMap<(String, String), Vec<String>> = HashMap::new();
    for (index, route) in owner.route_paths.iter().enumerate() {
        let verbs = owner
            .route_methods
            .get(index)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for receiver in &receivers {
            if !body_calls_api_client_route(&test.body_text, receiver, route, verbs)
                || client_app_identity(
                    test,
                    owner,
                    receiver,
                    owner.route_receivers.get(index).map(String::as_str),
                ) != ClientApp::Own
            {
                continue;
            }
            for (name, verb, path) in route_response_assignments(test, receiver) {
                let http_verb = ["get", "post", "put", "patch", "delete", "options", "head"]
                    .contains(&verb.as_str());
                if !http_verb
                    || !(verbs.is_empty() || verbs.contains(&verb))
                    || !python_route_matches_call_path(route, &path)
                    || names.contains(&name)
                {
                    continue;
                }
                let key = (receiver.clone(), verb.clone());
                let bound = bound_once.entry(key).or_insert_with(|| {
                    super::super::route_client::single_call_bindings(
                        &test.body_text,
                        &format!("{receiver}.{verb}"),
                    )
                    .into_iter()
                    .map(|(bound, _)| bound)
                    .collect()
                });
                if bound.contains(&name) && name_only_read_through(&test.body_text, &name) {
                    names.push(name);
                }
            }
        }
    }
    names
}

/// The exact inline route-call prefixes (`client.get("/items")`) in an
/// assertion whose response the route-response credit may read (#14141):
/// the call is made in the assertion itself through a client identified as
/// built over the owner's own application, with a verb and path that match
/// one of the owner's routes. An unidentified or rival application, a
/// rebound receiver, or a body that may patch the `json` read yields
/// nothing, exactly as for a bound response name.
pub(in super::super) fn identified_route_response_inline_prefixes(
    test: &PythonTest,
    owner: &PythonOwner,
    assertion_text: &str,
) -> Vec<String> {
    if owner.route_paths.is_empty() || json_read_may_be_patched(&test.body_text) {
        return Vec::new();
    }
    let receivers = super::super::route_client::client_receivers(&test.body_text);
    let mut prefixes = Vec::new();
    for (index, route) in owner.route_paths.iter().enumerate() {
        let verbs = owner
            .route_methods
            .get(index)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for receiver in &receivers {
            if client_app_identity(
                test,
                owner,
                receiver,
                owner.route_receivers.get(index).map(String::as_str),
            ) != ClientApp::Own
            {
                continue;
            }
            for verb in ["get", "post", "put", "patch", "delete", "options", "head"] {
                if !(verbs.is_empty() || verbs.contains(&verb.to_string())) {
                    continue;
                }
                let needle = format!("{receiver}.{verb}(");
                for (idx, _) in assertion_text.match_indices(&needle) {
                    if !python_callee_start_has_boundary(assertion_text, idx)
                        || python_prefix_hides_code(line_prefix_before(assertion_text, idx))
                    {
                        continue;
                    }
                    let call_start = idx + needle.len() - 1;
                    let Some(argument) = assertion_text
                        .get(call_start..)
                        .and_then(first_parenthesized_string_argument)
                    else {
                        continue;
                    };
                    if !python_route_matches_call_path(route, &argument) {
                        continue;
                    }
                    let Some(close) = closing_paren(assertion_text, call_start) else {
                        continue;
                    };
                    let prefix = assertion_text[idx..=close].to_string();
                    if !prefixes.contains(&prefix) {
                        prefixes.push(prefix);
                    }
                }
            }
        }
    }
    prefixes
}

/// The byte index of the `)` closing the call whose `(` is at `open`, with
/// quoted strings skipped, or `None` when it never closes.
fn closing_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in text.char_indices().skip_while(|(idx, _)| *idx < open) {
        match quote {
            Some(active) => {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == active {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '(' | '[' | '{' => depth += 1,
                ')' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(idx);
                    }
                }
                ']' | '}' => depth = depth.checked_sub(1)?,
                _ => {}
            },
        }
    }
    None
}

/// Whether the test body may replace the `json` read a route-response
/// assertion calls: a walrus or `match` capture can rebind a name without an
/// assignment statement, and an assignment to `.json` (any `.json` not
/// called at once, as in a tuple target, or any `setattr`) replaces the
/// method itself, so each refuses the read (fail closed, #13869).
fn json_read_may_be_patched(body: &str) -> bool {
    let compact: String = body.chars().filter(|ch| !ch.is_whitespace()).collect();
    body.contains(":=")
        || compact
            .match_indices(".json")
            .any(|(at, _)| !compact[at + ".json".len()..].starts_with('('))
        || compact.contains("setattr")
        || compact.contains("._content")
        || compact.contains("\"json\"")
        || compact.contains("'json'")
        || body.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("match ") || line.starts_with("match(") || line.starts_with("case ")
        })
}

/// Whether every use of `name` in the test body other than its one
/// assignment reads an attribute of it (`name.json()`, `name.status_code`)
/// and none assigns one (#13869). Any other use (a loop or `with` target in
/// any spacing, `del`, an argument, a nested `def`, a second assignment, an
/// attribute write such as `name._content = ...`) refuses the read, so a
/// rebinding the bound-once count misses cannot pose as the route call.
fn name_only_read_through(body: &str, name: &str) -> bool {
    let chars: Vec<char> = body.chars().collect();
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let name_chars: Vec<char> = name.chars().collect();
    let mut assignments = 0usize;
    let mut at = 0;
    while at + name_chars.len() <= chars.len() {
        let end = at + name_chars.len();
        if chars[at..end] != name_chars[..]
            || (at > 0 && (word(chars[at - 1]) || chars[at - 1] == '.'))
            || chars.get(end).is_some_and(|&ch| word(ch))
        {
            at += 1;
            continue;
        }
        let mut next = end;
        while chars.get(next).is_some_and(|&ch| ch == ' ' || ch == '\t') {
            next += 1;
        }
        match chars.get(next) {
            Some('.') => {
                // An attribute read; an attribute write (`name.x = ...`) is
                // refused.
                let mut after = next + 1;
                while chars.get(after).is_some_and(|&ch| word(ch)) {
                    after += 1;
                }
                while chars.get(after).is_some_and(|&ch| ch == ' ' || ch == '\t') {
                    after += 1;
                }
                if chars.get(after) == Some(&'=') && chars.get(after + 1) != Some(&'=') {
                    return false;
                }
            }
            Some('=') if chars.get(next + 1) != Some(&'=') => assignments += 1,
            Some(':') => assignments += 1,
            _ => return false,
        }
        at = end;
    }
    assignments == 1
}

/// `(name, verb, path)` of each top-level statement of the test function
/// that assigns one plain name to `receiver.<verb>("<path>", ...)`, read from
/// the parsed body so text inside strings or comments cannot pose as the
/// binding (#13869). The caller still requires the name to be bound once.
fn route_response_assignments(test: &PythonTest, receiver: &str) -> Vec<(String, String, String)> {
    use rustpython_parser::ast::{Constant, Expr, Mod, Stmt};
    let Ok(Mod::Module(module)) =
        super::super::source_facts::parse_module_result(&test.file, &test.body_text)
    else {
        return Vec::new();
    };
    let body = match module.body.as_slice() {
        [Stmt::FunctionDef(function)] => &function.body,
        [Stmt::AsyncFunctionDef(function)] => &function.body,
        _ => return Vec::new(),
    };
    if json_read_may_be_patched(&test.body_text) {
        return Vec::new();
    }
    body.iter()
        .filter_map(|statement| {
            let (target, value) = match statement {
                Stmt::Assign(assign) => match assign.targets.as_slice() {
                    [target] => (target, assign.value.as_ref()),
                    _ => return None,
                },
                Stmt::AnnAssign(assign) => (assign.target.as_ref(), assign.value.as_deref()?),
                _ => return None,
            };
            let Expr::Name(name) = target else {
                return None;
            };
            let Expr::Call(call) = value else {
                return None;
            };
            let Expr::Attribute(method) = call.func.as_ref() else {
                return None;
            };
            if !matches!(method.value.as_ref(), Expr::Name(client) if client.id.as_str() == receiver)
            {
                return None;
            }
            let Some(Expr::Constant(first)) = call.args.first() else {
                return None;
            };
            let Constant::Str(path) = &first.value else {
                return None;
            };
            Some((
                name.id.to_string(),
                method.attr.to_string(),
                path.clone(),
            ))
        })
        .collect()
}
