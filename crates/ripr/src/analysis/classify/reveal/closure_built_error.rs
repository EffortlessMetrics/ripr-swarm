//! #21938: an error a changed `map_err` / `ok_or_else` closure builds, as in
//! `.map_err(|e| E::Io(code(e)))?`.
//!
//! The changed text is a bare `E::Io(..)`, with no `Err(..)` or `?` for the
//! RIPR-SPEC-0106 variant reader, so an assertion that pins `E::Other` shared
//! the enum name with the change and confirmed it. This reader only withholds
//! on positive proof: the owner returns `E`, the built value leaves the owner
//! unchanged, the edit stays inside the constructor, and the assertion's
//! compared value is another declared variant, of a result that cannot pass
//! through a conversion of the owner's error.

use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, ast, ast::HasArgList, ast::HasName};

use super::{contains_as_whole_word, group_end, macro_arguments};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::{Probe, ProbeFamily};

/// The most functions the helper walk reads before it keeps the assertion.
const MAX_CALLEES: usize = 200;

pub(in crate::analysis) struct ClosureBuiltError {
    owner: String,
    owner_type: Option<String>,
    owner_body: String,
    enum_name: String,
    variants: Vec<String>,
    /// The variants the changed constructor builds, before and after.
    built: Vec<String>,
}

impl ClosureBuiltError {
    pub(in crate::analysis) fn read(
        probe: &Probe,
        owner: &FunctionSummary,
        old_line: &str,
        index: &RustIndex,
    ) -> Option<Self> {
        if !matches!(
            probe.family,
            ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
        ) || crate::analysis::classify::changed_error_variant(&probe.expression).is_some()
        {
            return None;
        }
        let old_line = old_line.trim();
        let line = probe.location.line.checked_sub(owner.start_line)?;
        let parse = parse_clean_source_file(&owner.body)?;
        let root = parse.tree();
        let line_start = match line.checked_sub(1) {
            Some(previous) => owner.body.match_indices('\n').nth(previous)?.0 + 1,
            None => 0,
        };
        let line_text = owner.body.get(line_start..)?.lines().next()?;
        let (call, built, variant, qualifier) = root
            .syntax()
            .descendants()
            .filter_map(ast::MethodCallExpr::cast)
            .find_map(|call| {
                let (built, variant, qualifier) = closure_built_value(&call)?;
                let start = usize::from(built.text_range().start());
                let end = usize::from(built.text_range().end());
                (start >= line_start && end <= line_start + line_text.len())
                    .then_some((call, built, variant, qualifier))
            })?;
        if !probe.expression.contains(&variant) || !leaves_owner_unchanged(&call) {
            return None;
        }
        // The edit stays inside the constructor: the old line differs from the
        // new one only there. A changed receiver can reach other variants.
        let built_at = usize::from(built.text_range().start()) - line_start;
        let built_end = usize::from(built.text_range().end()) - line_start;
        let old_built = old_line
            .strip_prefix(line_text[..built_at].trim_start())?
            .strip_suffix(line_text[built_end..].trim_end())?;
        let enum_name = qualifier.clone();
        let mut built_variants = vec![variant];
        let old_paths = qualified_segments(&mask_comments_and_strings(old_built), &qualifier);
        if old_paths.is_empty() || group_unbalanced(old_built) {
            return None;
        }
        built_variants.extend(old_paths);
        let variants = declared_variants(index, &enum_name)?;
        let returns = root.syntax().descendants().find_map(ast::Fn::cast)?;
        let returns = returns.ret_type()?.ty()?.syntax().text().to_string();
        if !built_variants.iter().all(|v| variants.contains(v))
            || !returns_error(index, &returns, &enum_name)
        {
            return None;
        }
        Some(Self {
            owner: owner.name.clone(),
            owner_type: crate::analysis::classify::impl_self_type_name(&owner.id.0),
            owner_body: owner.body.to_string(),
            enum_name,
            variants,
            built: built_variants,
        })
    }

    /// Whether `assertion` passes only on a value the changed closure did not
    /// build. Every shape not read here is `false`, which keeps the reading
    /// the assertion has without this check.
    pub(super) fn pins_another_value(
        &self,
        test: &TestSummary,
        assertion: &str,
        callee_bodies: &dyn Fn(&str) -> Vec<String>,
    ) -> bool {
        let masked = mask_comments_and_strings(assertion);
        let spelled = qualified_segments(&masked, &self.enum_name);
        if self
            .built
            .iter()
            .any(|v| contains_as_whole_word(&masked, v) || quotes_debug(assertion, v))
            || spelled.iter().any(|v| !self.variants.contains(v))
        {
            return false;
        }
        let statement = masked.trim().trim_end_matches(';').trim_end();
        if let Some(rest) = statement.strip_prefix("assert_eq!") {
            let [left, right, ..] = macro_arguments(rest)[..] else {
                return false;
            };
            return [(left, right), (right, left)]
                .into_iter()
                .any(|(value, result)| {
                    self.is_other_variant(value)
                        && self.reads_owner_error(test, result, callee_bodies)
                });
        }
        let Some(rest) = statement.strip_prefix("assert!") else {
            return false;
        };
        let Some(matches) = macro_arguments(rest)
            .first()
            .and_then(|condition| condition.strip_prefix("matches!"))
        else {
            return false;
        };
        let [scrutinee, pattern] = macro_arguments(matches)[..] else {
            return false;
        };
        pattern.split('|').all(|alternative| {
            let alternative = alternative.trim();
            !alternative.is_empty() && self.is_other_variant(alternative)
        }) && self.reads_owner_error(test, scrutinee, callee_bodies)
    }

    /// A call spelled with the owner's name may run another type's function,
    /// which can convert the owner's error before the assertion sees it.
    fn same_named_call_keeps_error(
        &self,
        test_body: &str,
        call: &str,
        callee_bodies: &dyn Fn(&str) -> Vec<String>,
    ) -> bool {
        let converts =
            |body: &String| *body != self.owner_body && converts_result_of(body, &self.owner);
        if !callee_bodies(&self.owner).iter().any(converts) {
            return true;
        }
        let Some(receiver) = receiver_type(test_body, call, &self.owner) else {
            return false;
        };
        let head = receiver.split(['<', ':']).next().unwrap_or_default().trim();
        if self.owner_type.as_deref() == Some(head) {
            return true;
        }
        head.starts_with(|ch: char| ch.is_ascii_uppercase())
            && (!callee_bodies(&format!("{head}::{}", self.owner))
                .iter()
                .any(converts)
                || self
                    .owner_type
                    .as_deref()
                    .is_some_and(|owner| !contains_as_whole_word(receiver, owner)))
    }

    /// `E::Other`, `E::Other(..)`, `E::Other { .. }`, alone or in `Err(..)`.
    fn is_other_variant(&self, value: &str) -> bool {
        let mut value = value.trim();
        if let Some(inner) = value
            .strip_prefix("Err(")
            .or_else(|| value.strip_prefix("Some("))
            .and_then(|inner| inner.strip_suffix(')'))
        {
            value = inner.trim();
        }
        let path_end = value.find(['(', '{', ' ']).unwrap_or(value.len());
        let (path, payload) = value.split_at(path_end);
        let mut segments = path.rsplit("::");
        let variant = segments.next().unwrap_or_default();
        let payload = payload.trim();
        segments.next() == Some(self.enum_name.as_str())
            && self.variants.iter().any(|v| v == variant)
            && (payload.is_empty() || group_end(payload, 0) == Some(payload.len() - 1))
    }

    /// Whether `result` is the owner's own error, or a value that no function
    /// reaching the owner produced. A helper or adaptor that reaches the owner
    /// may turn the built error into the pinned one.
    fn reads_owner_error(
        &self,
        test: &TestSummary,
        result: &str,
        callee_bodies: &dyn Fn(&str) -> Vec<String>,
    ) -> bool {
        let body = mask_comments_and_strings(&test.body);
        let mut result = result.trim().trim_start_matches(['&', '*']).trim();
        if !result.is_empty() && result.chars().all(is_ident) {
            let Some(bound) = let_initializer(&body, result) else {
                return false;
            };
            result = bound;
        }
        let Some((call, name, arguments)) = trailing_call(result) else {
            return false;
        };
        if name == self.owner {
            return self.same_named_call_keeps_error(&body, call, callee_bodies);
        }
        let calls_owner = |text: &str| contains_as_whole_word(text, &self.owner);
        if calls_owner(result)
            || arguments
                .split(|ch: char| !is_ident(ch))
                .filter_map(|word| let_initializer(&body, word))
                .any(calls_owner)
        {
            return false;
        }
        let mut queue = vec![name.to_string()];
        let mut seen = std::collections::BTreeSet::new();
        let mut known = false;
        while let Some(name) = queue.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            if seen.len() > MAX_CALLEES {
                return false;
            }
            for body in callee_bodies(&name) {
                known = true;
                // Skip the signature, so a function is not its own callee.
                let masked = mask_comments_and_strings(&body);
                let inner = masked.find('{').map_or("", |open| &masked[open..]);
                // A mention, not only a call: `let f = owner;`, `owner::<T>(..)`.
                if calls_owner(inner) {
                    return false;
                }
                queue.extend(called_names(inner).map(str::to_string));
            }
        }
        known
    }
}

/// The constructor a `map_err` / `ok_or_else` closure yields, with its last
/// two path segments.
fn closure_built_value(call: &ast::MethodCallExpr) -> Option<(SyntaxNode, String, String)> {
    let method = call.name_ref()?.text().to_string();
    if !matches!(method.as_str(), "map_err" | "ok_or_else") {
        return None;
    }
    let mut arguments = call.arg_list()?.args();
    let (Some(ast::Expr::ClosureExpr(closure)), None) = (arguments.next(), arguments.next()) else {
        return None;
    };
    let mut body = closure.body()?;
    while let ast::Expr::BlockExpr(block) = body {
        body = block.stmt_list()?.tail_expr()?;
    }
    // An early `return` or `?` in the closure yields another value.
    if closure.syntax().descendants().any(|node| {
        matches!(
            node.kind(),
            SyntaxKind::RETURN_EXPR | SyntaxKind::TRY_EXPR | SyntaxKind::MACRO_EXPR
        ) && !body.syntax().text_range().contains_range(node.text_range())
    }) {
        return None;
    }
    let path = match &body {
        ast::Expr::CallExpr(call) => match call.expr()? {
            ast::Expr::PathExpr(path) => path.path()?,
            _ => return None,
        },
        ast::Expr::PathExpr(path) => path.path()?,
        ast::Expr::RecordExpr(record) => record.path()?,
        _ => return None,
    };
    let variant = path.segment()?.name_ref()?.text().to_string();
    let qualifier = path.qualifier()?.segment()?.syntax().text().to_string();
    variant
        .starts_with(|ch: char| ch.is_ascii_uppercase())
        .then_some((body.syntax().clone(), variant, qualifier))
}

/// Whether the call's error is the owner's: `?`, `return` or the body's tail,
/// outside any closure or block that would keep it inside the owner.
fn leaves_owner_unchanged(call: &ast::MethodCallExpr) -> bool {
    let node = call.syntax();
    if node.ancestors().any(|ancestor| {
        ast::ClosureExpr::can_cast(ancestor.kind())
            || ast::BlockExpr::cast(ancestor).is_some_and(|block| {
                block.async_token().is_some() || block.try_block_modifier().is_some()
            })
    }) {
        return false;
    }
    let Some(parent) = node.parent() else {
        return false;
    };
    match parent.kind() {
        SyntaxKind::TRY_EXPR | SyntaxKind::RETURN_EXPR => true,
        SyntaxKind::STMT_LIST => {
            parent
                .parent()
                .and_then(|block| block.parent())
                .is_some_and(|owner| owner.kind() == SyntaxKind::FN)
                && ast::StmtList::cast(parent)
                    .and_then(|list| list.tail_expr())
                    .is_some_and(|tail| tail.syntax() == node)
        }
        _ => false,
    }
}

/// The variants of the one enum named `name` in the index.
fn declared_variants(index: &RustIndex, name: &str) -> Option<Vec<String>> {
    let mut found = None;
    for file in index.files().values() {
        let source = &file.data().source;
        if !source.contains("enum ") || !source.contains(name) {
            continue;
        }
        let parse = parse_clean_source_file(source)?;
        for item in parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Enum::cast)
        {
            if item.name().is_none_or(|n| n.text() != name) {
                continue;
            }
            if found.is_some() {
                return None;
            }
            found = Some(
                item.variant_list()?
                    .variants()
                    .filter_map(|variant| Some(variant.name()?.text().to_string()))
                    .collect(),
            );
        }
    }
    found
}

/// Whether a function returning `returns` returns `error` as its error:
/// `Result<_, E>`, or the one alias of it in the index.
fn returns_error(index: &RustIndex, returns: &str, error: &str) -> bool {
    if result_error(returns).is_some_and(|found| found == error) {
        return true;
    }
    let head = returns.split('<').next().unwrap_or_default().trim();
    let alias = head.rsplit("::").next().unwrap_or_default();
    if alias.is_empty() {
        return false;
    }
    let mut targets = Vec::new();
    for file in index.files().values() {
        let source = &file.data().source;
        if !source.contains("type ") || !source.contains(alias) {
            continue;
        }
        let Some(parse) = parse_clean_source_file(source) else {
            return false;
        };
        targets.extend(
            parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::TypeAlias::cast)
                .filter(|item| item.name().is_some_and(|n| n.text() == alias))
                // An associated `type Error = ..;` is not the alias.
                .filter(|item| {
                    item.syntax()
                        .parent()
                        .is_none_or(|p| p.kind() != SyntaxKind::ASSOC_ITEM_LIST)
                })
                .map(|item| item.ty().map(|ty| ty.syntax().text().to_string())),
        );
    }
    matches!(&targets[..], [Some(target)] if result_error(target).is_some_and(|e| e == error))
}

/// `E` of a `Result<T, E>` type, by its last path segment.
fn result_error(ty: &str) -> Option<&str> {
    let (head, arguments) = ty.trim().split_once('<')?;
    if head.rsplit("::").next()?.trim() != "Result" {
        return None;
    }
    let arguments = arguments.strip_suffix('>')?;
    let mut depth = 0_i32;
    let comma = arguments.char_indices().find_map(|(at, ch)| {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => return Some(at),
            _ => {}
        }
        None
    })?;
    let error = arguments[comma + 1..].trim().trim_end_matches(',').trim();
    error.rsplit("::").next()
}

/// The segment after each `qualifier::` in `masked`.
fn qualified_segments(masked: &str, qualifier: &str) -> Vec<String> {
    masked
        .match_indices(qualifier)
        .filter(|(at, _)| !masked[..*at].ends_with(is_ident))
        .filter_map(|(at, _)| {
            let rest = masked[at + qualifier.len()..].trim_start();
            let rest = rest.strip_prefix("::")?.trim_start();
            let end = rest.find(|ch| !is_ident(ch)).unwrap_or(rest.len());
            (end > 0).then(|| rest[..end].to_string())
        })
        .collect()
}

/// Whether the text quotes `variant`'s `Debug` rendering (`"Io(0)"`), which a
/// wrapper that formats the owner's error into its own would produce.
fn quotes_debug(text: &str, variant: &str) -> bool {
    text.match_indices(variant).any(|(at, _)| {
        text[at + variant.len()..]
            .strip_prefix('(')
            .is_some_and(|rest| {
                rest.starts_with(|ch: char| ch.is_ascii_digit() || "-\\')".contains(ch))
            })
    })
}

fn group_unbalanced(text: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    let mut depth = 0_i32;
    for byte in masked.bytes() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return true;
        }
    }
    depth != 0
}

/// Whether some call of `name` in `body` is not handed on as it is, by `?` or
/// as the body's tail.
fn converts_result_of(body: &str, name: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    let Some(open) = masked.find('{') else {
        return false;
    };
    let inner = masked[open..].trim_end();
    inner.match_indices(name).any(|(at, _)| {
        if inner[..at].ends_with(is_ident) {
            return false;
        }
        let mut rest = &inner[at + name.len()..];
        if let Some(turbofish) = rest.strip_prefix("::<") {
            rest = turbofish.find(">(").map_or("", |end| &turbofish[end + 1..]);
        }
        let Some(end) = rest.starts_with('(').then(|| group_end(rest, 0)).flatten() else {
            return false;
        };
        let after = rest[end + 1..].trim_start();
        !(after.starts_with('?') || after == "}")
    })
}

/// The type text a call of `name` is made on: `<T as Tr>::name`, `T::name`,
/// or the receiver of `.name` when it or its `let` spells the type.
fn receiver_type<'a>(test_body: &'a str, call: &'a str, name: &str) -> Option<&'a str> {
    let at = call.rfind(&format!("{name}("))?;
    let head = call[..at].trim_end();
    if let Some(path) = head.strip_suffix("::") {
        let path = path.trim();
        return match path.strip_prefix('<') {
            Some(qualified) => {
                let qualified = qualified.strip_suffix('>')?;
                Some(qualified.split(" as ").next()?.trim())
            }
            None => Some(path),
        };
    }
    let mut receiver = head.strip_suffix('.')?.trim();
    if receiver.chars().all(is_ident) {
        receiver = let_initializer(test_body, receiver)?;
    }
    if receiver.starts_with("vec!") {
        return Some("Vec");
    }
    receiver
        .starts_with(|ch: char| ch.is_ascii_uppercase())
        .then_some(receiver)
        .map(|text| text.split('{').next().unwrap_or(text).trim())
        .map(|text| text.split("::").next().unwrap_or(text))
}

/// The function and arguments of the call `value` ends in, reading past
/// `.unwrap_err()` and `.expect_err(..)`, which hand the error over as is.
fn trailing_call(value: &str) -> Option<(&str, &str, &str)> {
    let mut value = value.trim();
    loop {
        if !value.ends_with(')') {
            return None;
        }
        let mut depth = 0_i32;
        let open = value.bytes().enumerate().rev().find_map(|(at, byte)| {
            match byte {
                b')' => depth += 1,
                b'(' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(at)
        })?;
        let mut head = value[..open].trim_end();
        // `name::<T>(..)`.
        if head.ends_with('>') {
            head = &head[..head.rfind("::<")?];
        }
        let name = &head[head.trim_end_matches(is_ident).len()..];
        if matches!(name, "unwrap_err" | "expect_err") {
            value = head[..head.len() - name.len()]
                .trim_end()
                .strip_suffix('.')?
                .trim_end();
            continue;
        }
        return (!name.is_empty()).then(|| (value, name, &value[open..]));
    }
}

/// The initializer of the one `let` that binds `name` alone.
fn let_initializer<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    if name.is_empty() {
        return None;
    }
    let mut bound = body.match_indices("let ").filter_map(|(at, _)| {
        let rest = body[at + 4..].trim_start();
        let rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
        let rest = rest.strip_prefix(name)?;
        if rest.starts_with(is_ident) {
            return None;
        }
        let mut depth = 0_i32;
        let end = rest.char_indices().find_map(|(at, ch)| {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ';' if depth == 0 => return Some(at),
                _ => {}
            }
            None
        })?;
        Some(rest[..end].split_once('=')?.1.trim())
    });
    let first = bound.next()?;
    bound.next().is_none().then_some(first)
}

/// Each identifier that a `(` follows.
fn called_names(masked: &str) -> impl Iterator<Item = &str> {
    masked.match_indices('(').filter_map(|(at, _)| {
        let head = masked[..at].trim_end();
        let name = &head[head.trim_end_matches(is_ident).len()..];
        (!name.is_empty() && !matches!(name, "if" | "while" | "match" | "return" | "in"))
            .then_some(name)
    })
}

fn is_ident(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || ch == '_'
}
