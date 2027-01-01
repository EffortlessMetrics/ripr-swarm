//! Changed predicate identity comes from parser-owned comparison spans (#10399).

use super::*;
use oxc_ast::ast::{
    CallExpression, IdentifierReference, NewExpression, PropertyKind, StaticMemberExpression,
    Super, TaggedTemplateExpression, ThisExpression,
};
use oxc_parser::config::TokensParserConfig;
use oxc_span::Span;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;

pub(super) const OWNER_WRAPPERS: [(&str, &str); 3] =
    [("", ""), ("class __ripr_owner__ { ", " }"), ("(", ");")];

struct BoundaryToken {
    text: String,
    start: usize,
    end: usize,
}

struct BoundarySite {
    first: usize,
    last: usize,
    text: String,
    /// Byte column when only trivia and grouping precede this comparison on a bare line.
    opening_column: Option<usize>,
}

struct BoundaryLine {
    tokens: Vec<BoundaryToken>,
    sites: Vec<BoundarySite>,
    returned_condition: Option<Vec<String>>,
    direct: bool,
    /// Token span `(first, last)` of the comparison that is the line's whole
    /// condition: the root expression, or the test of a root conditional,
    /// with only `!` and parentheses around it (#12281). `None` when any
    /// other operator (`&&`, `||`, a nested conditional) surrounds it.
    whole_condition: Option<(usize, usize)>,
}

/// The comparison that decides the whole condition of `root`, with only `!`
/// and parentheses stripped: the root itself, or the test of a root
/// conditional. Any logical, nested conditional or other wrapper fails
/// closed to `None` (#12281).
fn whole_condition_comparison<'a>(root: &'a Expression<'a>) -> Option<&'a Expression<'a>> {
    let mut expression = ungroup(root);
    if let Expression::ConditionalExpression(conditional) = expression {
        expression = ungroup(&conditional.test);
    }
    while let Expression::UnaryExpression(unary) = expression {
        if unary.operator.as_str() != "!" {
            return None;
        }
        expression = ungroup(&unary.argument);
    }
    comparison(expression).then_some(expression)
}

fn operand_delimiter(text: &str) -> bool {
    COMPARISON_OPERATORS.contains(&text)
        || matches!(
            text,
            "??" | "&&"
                | "||"
                | "=>"
                | "?"
                | ":"
                | "="
                | "("
                | ")"
                | "{"
                | "}"
                | "["
                | "]"
                | ","
                | ";"
                | "return"
                | "if"
                | "else"
                | "while"
                | "for"
                | "case"
                | "yield"
        )
}

fn ungroup<'a>(mut expression: &'a Expression<'a>) -> &'a Expression<'a> {
    while let Expression::ParenthesizedExpression(group) = expression {
        expression = &group.expression;
    }
    expression
}

fn comparison(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::BinaryExpression(binary) => {
            binary.operator.is_compare() || binary.operator.is_equality()
        }
        Expression::LogicalExpression(logical) => logical.operator.as_str() == "??",
        _ => false,
    }
}

fn token_text(tokens: &[BoundaryToken]) -> String {
    let mut text = String::new();
    let mut previous_end = None;
    for token in tokens {
        if previous_end.is_some_and(|end| end < token.start) {
            text.push(' ');
        }
        text.push_str(&token.text);
        previous_end = Some(token.end);
    }
    text
}

// Admit only operands the label reader can represent without truncation.
fn admitted_operand(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::Identifier(_)
        | Expression::ThisExpression(_)
        | Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_) => true,
        Expression::StaticMemberExpression(member) => admitted_operand(&member.object),
        Expression::ChainExpression(chain) => match &chain.expression {
            oxc_ast::ast::ChainElement::StaticMemberExpression(member) => {
                admitted_operand(&member.object)
            }
            _ => false,
        },
        Expression::UnaryExpression(unary) if matches!(unary.operator.as_str(), "+" | "-") => {
            matches!(&unary.argument, Expression::NumericLiteral(_))
        }
        // `typeof x === "function"` is the kind check main's whole-line
        // reader labeled (`typeof x == "function"`); the selector must keep
        // naming it instead of refusing the boundary (#10399 qualification
        // golden drift on typescript_typeof_kind_*).
        Expression::UnaryExpression(unary) if unary.operator.as_str() == "typeof" => {
            admitted_operand(&unary.argument)
        }
        _ => false,
    }
}

fn site_for(expression: &Expression<'_>, tokens: &[BoundaryToken]) -> Option<BoundarySite> {
    let span = expression.span();
    let first = tokens
        .iter()
        .position(|token| token.start >= span.start as usize)?;
    let last = tokens
        .iter()
        .rposition(|token| token.end <= span.end as usize)?;
    let text = token_text(tokens.get(first..=last)?);
    // The legacy label reader cannot interpret nested operands or operators
    // inside literal values. Do not turn such values into another comparison.
    let (left, right) = match expression {
        Expression::BinaryExpression(binary) => (&binary.left, &binary.right),
        Expression::LogicalExpression(logical) => (&logical.left, &logical.right),
        _ => return None,
    };
    let opaque_operator = |span: Span| {
        tokens
            .iter()
            .filter(|token| token.start >= span.start as usize && token.end <= span.end as usize)
            .any(|token| {
                COMPARISON_OPERATORS
                    .iter()
                    .any(|operator| token.text.contains(operator))
                    || token.text.contains("??")
            })
    };
    Some(BoundarySite {
        first,
        last,
        opening_column: None,
        text: if !admitted_operand(left)
            || !admitted_operand(right)
            || opaque_operator(left.span())
            || opaque_operator(right.span())
        {
            String::new()
        } else {
            text
        },
    })
}

fn parse_line(file: &Path, line: &str, allocator: &Allocator) -> Option<BoundaryLine> {
    let leading = line.trim_start().trim_start_matches('}').trim_start();
    let leading = leading.strip_prefix("else ").unwrap_or(leading);
    let returned = returned_expression(leading);
    let content = returned.unwrap_or(leading);
    // A declaration's concise arrow body and a return expression share one
    // expression wrapper. Control headers need only their missing block close.
    for suffix in ["", "\n}"] {
        let prefix = if returned.is_some() {
            "async function* __ripr_boundary__() {\nreturn "
        } else {
            "async function* __ripr_boundary__() {\n"
        };
        let source = format!("{prefix}{content}{suffix}\n}}");
        let parsed = Parser::new(allocator, &source, source_type_for(file))
            .with_config(TokensParserConfig)
            .parse();
        if parsed.panicked || !parsed.errors.is_empty() || parsed.program.body.len() != 1 {
            continue;
        }
        let Statement::FunctionDeclaration(wrapper) = &parsed.program.body[0] else {
            continue;
        };
        let statements = &wrapper.body.as_ref()?.statements;
        if statements.len() != 1 {
            continue;
        }
        let (expression, is_returned) = match &statements[0] {
            Statement::IfStatement(statement) => (&statement.test, false),
            Statement::WhileStatement(statement) => (&statement.test, false),
            Statement::ForStatement(statement) => (statement.test.as_ref()?, false),
            Statement::ReturnStatement(statement) => (statement.argument.as_ref()?, true),
            Statement::ExpressionStatement(statement) => match &statement.expression {
                Expression::YieldExpression(value) => (value.argument.as_ref()?, false),
                expression => (expression, false),
            },
            _ => return None,
        };
        let tokens: Vec<BoundaryToken> = parsed
            .tokens
            .iter()
            .filter_map(|token| {
                let start = token.start() as usize;
                let end = token.end() as usize;
                (start >= prefix.len() && end <= prefix.len() + content.len() && start < end).then(
                    || BoundaryToken {
                        text: source[start..end].to_string(),
                        start,
                        end,
                    },
                )
            })
            .collect();
        let root = ungroup(expression);
        let returned_condition = match root {
            Expression::ConditionalExpression(conditional) if is_returned => Some(
                tokens
                    .iter()
                    .filter(|token| {
                        token.start >= conditional.test.span().start as usize
                            && token.end <= conditional.test.span().end as usize
                    })
                    .map(|token| token.text.clone())
                    .collect(),
            ),
            _ => None,
        };
        let whole_condition = whole_condition_comparison(root).and_then(|expression| {
            let span = expression.span();
            let first = tokens
                .iter()
                .position(|token| token.start >= span.start as usize)?;
            let last = tokens
                .iter()
                .rposition(|token| token.end <= span.end as usize)?;
            Some((first, last))
        });
        let mut pending = vec![root];
        let mut sites = Vec::new();
        while let Some(expression) = pending.pop() {
            let expression = ungroup(expression);
            if comparison(expression) {
                let mut site = site_for(expression, &tokens)?;
                if !site.text.is_empty()
                    && returned.is_none()
                    && matches!(statements[0], Statement::ExpressionStatement(_))
                    && tokens[..site.first].iter().all(|token| token.text == "(")
                {
                    site.opening_column =
                        Some(line.len() - content.len() + tokens[site.first].start - prefix.len());
                }
                sites.push(site);
                continue;
            }
            match expression {
                Expression::LogicalExpression(logical) => {
                    pending.push(&logical.right);
                    pending.push(&logical.left);
                }
                Expression::ConditionalExpression(conditional) => pending.push(&conditional.test),
                Expression::UnaryExpression(unary) if unary.operator.as_str() == "!" => {
                    pending.push(&unary.argument)
                }
                // Calls, callbacks, arrays, computed members and type syntax
                // own their nested expressions; they are not this predicate.
                _ => {}
            }
        }
        return Some(BoundaryLine {
            tokens,
            sites,
            returned_condition,
            direct: comparison(root),
            whole_condition,
        });
    }
    None
}

/// Lines [`read_line`] keeps on each thread: the two sides of one changed line,
/// with room for the caller's own pair in between.
const READ_LINES_KEPT: usize = 4;

/// A file, a line of it, and what [`parse_line`] read there.
type ReadLine = (PathBuf, String, Option<Rc<BoundaryLine>>);

thread_local! {
    /// The last lines read on this thread, oldest first. One gap asks for its
    /// old and new line three times each; the answer depends on the file name
    /// and the line alone, so a kept one is what a new parse would give.
    static READ_LINES: RefCell<VecDeque<ReadLine>> = const { RefCell::new(VecDeque::new()) };
}

/// [`parse_line`] on a parse worker, for the first statement of `line`. A parse
/// that did not finish is not kept.
fn read_line(file: &Path, line: &str) -> Option<Rc<BoundaryLine>> {
    let line = one_line_function_first_statement(line);
    let kept = READ_LINES.with_borrow(|lines| {
        lines
            .iter()
            .find(|(kept_file, kept_line, _)| kept_line == line && kept_file == file)
            .map(|(_, _, read)| read.clone())
    });
    if let Some(read) = kept {
        return read;
    }
    let read = parse_on_worker(file, line, |file, line, allocator| {
        parse_line(file, line, allocator)
    })
    .ok()?
    .map(Rc::new);
    READ_LINES.with_borrow_mut(|lines| {
        if lines.len() == READ_LINES_KEPT {
            lines.pop_front();
        }
        lines.push_back((file.to_path_buf(), line.to_string(), read.clone()));
    });
    read
}

fn mirrored_operator(operator: &str) -> Option<&'static str> {
    Some(match operator {
        ">" => "<",
        "<" => ">",
        ">=" => "<=",
        "<=" => ">=",
        "==" => "==",
        "===" => "===",
        "!=" => "!=",
        "!==" => "!==",
        _ => return None,
    })
}

fn swap_parts<'a>(
    line: &'a BoundaryLine,
    site: &BoundarySite,
) -> Option<(Vec<&'a str>, &'a str, Vec<&'a str>)> {
    let tokens = &line.tokens[site.first..=site.last];
    let mut operators = tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| COMPARISON_OPERATORS.contains(&token.text.as_str()));
    let (index, operator) = operators.next()?;
    if operators.next().is_some() {
        return None;
    }
    let left: Vec<&str> = tokens[..index].iter().map(|t| t.text.as_str()).collect();
    let right: Vec<&str> = tokens[index + 1..]
        .iter()
        .map(|t| t.text.as_str())
        .collect();
    Some((left, operator.text.as_str(), right))
}

/// A pure operand swap: the site's operands exchange places around its single
/// comparison operator, which becomes its mirror (unchanged for equality), so
/// the predicate is the same boundary written the other way round. Anything
/// else (`a > b` -> `b > a`, a swap plus another edit) is not a swap.
fn operand_swap(new: &BoundaryLine, old: &BoundaryLine, site: &BoundarySite) -> bool {
    if new.tokens.len() != old.tokens.len() {
        return false;
    }
    let Some(prior) = old
        .sites
        .iter()
        .find(|prior| prior.first == site.first && prior.last == site.last)
    else {
        return false;
    };
    // The swap must be the whole edit: every token outside the swapped site
    // is identical at the same index.
    let outside_identical = (0..new.tokens.len())
        .filter(|i| !(site.first..=site.last).contains(i))
        .all(|i| new.tokens[i].text == old.tokens[i].text);
    if !outside_identical {
        return false;
    }
    let (Some((new_left, new_op, new_right)), Some((old_left, old_op, old_right))) =
        (swap_parts(new, site), swap_parts(old, prior))
    else {
        return false;
    };
    !new_left.is_empty()
        && !new_right.is_empty()
        && new_left == old_right
        && new_right == old_left
        && mirrored_operator(old_op) == Some(new_op)
}

fn selected_site<'a>(
    new: &'a BoundaryLine,
    old: Option<&BoundaryLine>,
) -> Option<&'a BoundarySite> {
    let touched: Vec<&BoundarySite> = if let Some(old) = old {
        let shared = new.tokens.len().min(old.tokens.len());
        let prefix = (0..shared)
            .take_while(|&i| new.tokens[i].text == old.tokens[i].text)
            .count();
        if prefix == new.tokens.len() && new.tokens.len() == old.tokens.len() {
            return None;
        }
        let suffix = (0..shared - prefix)
            .take_while(|&back| {
                new.tokens[new.tokens.len() - 1 - back].text
                    == old.tokens[old.tokens.len() - 1 - back].text
            })
            .count();
        let end = new.tokens.len() - suffix;
        // #11442: an added comparison clause may not be independently
        // steerable, so it names no boundary.
        if new.sites.len() > old.sites.len() {
            return None;
        }
        // #11442: more than one token replaced by more than zero tokens inside
        // one clause is not a single discriminator, unless it is a pure
        // operand swap of one comparison.
        let replaced_old = old.tokens.len() - suffix - prefix;
        let replaced_new = end - prefix;
        let multi_token_replacement =
            replaced_old > 0 && replaced_new > 0 && replaced_old.max(replaced_new) > 1;
        let removed_delimiter = old.tokens[prefix..old.tokens.len() - suffix]
            .iter()
            .any(|token| operand_delimiter(&token.text));
        new.sites
            .iter()
            .filter(|site| {
                // Two edits may surround an unchanged comparison. The edit
                // envelope alone cannot claim that middle comparison changed.
                if multi_token_replacement && !operand_swap(new, old, site) {
                    return false;
                }
                let site_tokens = &new.tokens[site.first..=site.last];
                let unchanged_inside_edit = old.tokens[prefix..old.tokens.len() - suffix]
                    .windows(site_tokens.len())
                    .any(|window| {
                        window
                            .iter()
                            .zip(site_tokens)
                            .all(|(old, new)| old.text == new.text)
                    });
                if unchanged_inside_edit {
                    return false;
                }
                if prefix == end {
                    if removed_delimiter {
                        site.first < prefix && prefix <= site.last
                    } else {
                        site.first <= prefix && prefix <= site.last + 1
                    }
                } else {
                    prefix <= site.last && end > site.first
                }
            })
            .collect()
    } else {
        new.sites.iter().collect()
    };
    match touched.as_slice() {
        [site] => Some(*site),
        [] if new.sites.len() == 1
            && new.returned_condition.is_some()
            && old.is_some_and(|old| old.returned_condition == new.returned_condition) =>
        {
            Some(&new.sites[0])
        }
        _ => None,
    }
}

/// `true` when `line` is a complete, self-contained `if (...)`,
/// `} else if (...)`, `while (...)` header or a `return ...;` statement:
/// parentheses and brackets balance on the line (outside string literals),
/// a `return` ends with `;`, and the line ends in no operator or opener that
/// would continue the expression on the next line (#12281 review). Any other
/// line (a bare expression, a continuation, a declaration, a one-line
/// function) fails closed to `false`.
fn self_contained_condition_line(line: &str) -> bool {
    let text = line.trim();
    let head = text.trim_start_matches('}').trim_start();
    let head = head.strip_prefix("else").map_or(head, str::trim_start);
    let keyword = ["if (", "if(", "while (", "while(", "return "]
        .into_iter()
        .find(|keyword| head.starts_with(keyword));
    let Some(keyword) = keyword else {
        return false;
    };
    if keyword == "return " && !text.ends_with(';') {
        return false;
    }
    const CONTINUATIONS: [&str; 17] = [
        "&&", "||", "??", "?", ":", ",", "(", "[", "+", "-", "*", "/", "%", "=", "!", "<", ">",
    ];
    if CONTINUATIONS.iter().any(|end| text.ends_with(end)) || text.ends_with(['|', '&']) {
        return false;
    }
    let mut depth_paren = 0_i64;
    let mut depth_bracket = 0_i64;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in text.chars() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' => depth_paren += 1,
            ')' => depth_paren -= 1,
            '[' => depth_bracket += 1,
            ']' => depth_bracket -= 1,
            _ => {}
        }
        if depth_paren < 0 || depth_bracket < 0 {
            return false;
        }
    }
    quote.is_none() && depth_paren == 0 && depth_bracket == 0
}

/// The negated form of an equality operator: `===` and `!==`, `==` and `!=`.
fn negated_equality(operator: &str) -> Option<&'static str> {
    Some(match operator {
        "===" => "!==",
        "!==" => "===",
        "==" => "!=",
        "!=" => "==",
        _ => return None,
    })
}

/// `true` when the whole edit replaces exactly one equality operator of one
/// admitted comparison with its negation (`typeof input === "function"` to
/// `typeof input !== "function"`) and changes nothing else (#12281). Every
/// input that evaluates such a comparison gets the opposite result, so the
/// branch it takes flips for an input on either side of the comparison, not
/// only for the value or kind the comparison names. The comparison must be
/// the line's whole condition, with only `!` and parentheses around it: a
/// clause joined by `&&` / `||` or nested in another conditional may never be
/// evaluated, or its flip may not change the outcome, for a given input. A
/// failed parse, a multi-token edit, an added or removed clause, a compound
/// condition, or a site the boundary reader refuses all fail closed to
/// `false`.
pub(crate) fn typescript_changed_boundary_is_equality_negation(
    file: &Path,
    family: &ProbeFamily,
    old_line: Option<&str>,
    new_line: &str,
) -> bool {
    if *family != ProbeFamily::Predicate {
        return false;
    }
    let Some(old_line) = old_line else {
        return false;
    };
    // The changed line alone is parsed, so a continuation line of a
    // multi-line condition (`flag &&` above, `typeof input !== "function"`
    // here) would read as a whole condition. Only a self-contained header
    // line can carry the whole condition (#12281 review).
    if !self_contained_condition_line(old_line) || !self_contained_condition_line(new_line) {
        return false;
    }
    let parse = |line: &str| read_line(file, line);
    let (Some(new), Some(old)) = (parse(new_line), parse(old_line)) else {
        return false;
    };
    if new.tokens.len() != old.tokens.len() || new.sites.len() != old.sites.len() {
        return false;
    }
    let mut changed = new
        .tokens
        .iter()
        .zip(&old.tokens)
        .enumerate()
        .filter(|(_, (new, old))| new.text != old.text);
    let Some((index, (new_token, old_token))) = changed.next() else {
        return false;
    };
    if changed.next().is_some()
        || negated_equality(&old_token.text) != Some(new_token.text.as_str())
    {
        return false;
    }
    // The flipped operator must be the single operator of one comparison the
    // boundary reader admits, never an operator nested inside another site.
    let mut owning = new
        .sites
        .iter()
        .filter(|site| site.first <= index && index <= site.last);
    match (owning.next(), owning.next()) {
        (Some(site), None) => {
            !site.text.is_empty()
                && new.whole_condition == Some((site.first, site.last))
                && old.whole_condition == Some((site.first, site.last))
                && swap_parts(&new, site).is_some_and(|(_, operator, _)| operator == new_token.text)
        }
        _ => false,
    }
}

/// One changed comparison, never a literal, nested expression or unchanged
/// neighbour. The opening column identifies a bare comparison whose left
/// operand needs checking against the enclosing source.
pub(super) fn changed_boundary<'a>(
    file: &Path,
    family: &ProbeFamily,
    old_line: Option<&str>,
    new_line: &'a str,
) -> (Cow<'a, str>, Option<usize>) {
    if *family != ProbeFamily::Predicate {
        return (Cow::Borrowed(new_line), None);
    }
    let parse = |line: &str| read_line(file, line);
    let Some(parsed_new) = parse(new_line) else {
        return (Cow::Borrowed(""), None);
    };
    let parsed_old = match old_line {
        Some(old) => match parse(old) {
            Some(parsed) => Some(parsed),
            None => return (Cow::Borrowed(""), None),
        },
        None => None,
    };
    let Some(selected) = selected_site(&parsed_new, parsed_old.as_deref()) else {
        return (Cow::Borrowed(""), None);
    };
    // Preserve whole-line source provenance for the existing module-bound
    // input reader only when the sole root comparison yields the same label.
    let boundary = typescript_boundary_discriminator_with_shape(&selected.text);
    let text = if parsed_new.direct
        && boundary.is_some()
        && typescript_boundary_discriminator_with_shape(new_line) == boundary
    {
        Cow::Borrowed(new_line)
    } else {
        Cow::Owned(selected.text.clone())
    };
    (text, selected.opening_column)
}

/// The text of [`changed_boundary`] alone, for readers that need no column.
pub(crate) fn typescript_changed_boundary_text<'a>(
    file: &Path,
    family: &ProbeFamily,
    old_line: Option<&str>,
    new_line: &'a str,
) -> Cow<'a, str> {
    changed_boundary(file, family, old_line, new_line).0
}

/// Whether an owner's masked body uses the owner's own name as a value, called
/// or passed on (`rows.map(f)`), or as a method through `this.f`. A
/// property key (`{ size: a }`) is not a use, and neither are two mentions
/// that run nothing (#20486):
///
/// - a function in the body that is declared under the same name
///   (`return async function bodyLimit(c, next) { .. }`);
/// - the argument of Angular's `assertInInjectionContext(injectUser)`, which
///   reads only the function's name for its error text.
pub(super) fn names_itself(body: &str, name: &str, imports: &[TypeScriptImport]) -> bool {
    let through_this = format!("this.{name}");
    if !super::mock_payload_guard::identifier_offsets(body, &through_this).is_empty() {
        return true;
    }
    super::mock_payload_guard::identifier_offsets(body, name)
        .into_iter()
        .any(|at| {
            let (before, after) = (body[..at].trim_end(), body[at + name.len()..].trim_start());
            let key = after.starts_with(':') && before.ends_with(['{', ',']);
            let declares = last_word(before.trim_end_matches('*').trim_end()) == "function";
            !key && !declares && !is_angular_context_check(before, after, imports)
        })
}

/// The identifier `text` ends in, or nothing.
fn last_word(text: &str) -> &str {
    let word = |ch: char| ch == '_' || ch == '$' || ch.is_alphanumeric();
    &text[text.trim_end_matches(word).len()..]
}

/// Whether `before` and `after` are the two sides of the only argument of
/// `assertInInjectionContext(..)`, imported from `@angular/core`.
fn is_angular_context_check(before: &str, after: &str, imports: &[TypeScriptImport]) -> bool {
    let Some(callee) = before.strip_suffix('(').map(str::trim_end) else {
        return false;
    };
    let local = last_word(callee);
    after.starts_with(')')
        && !callee[..callee.len() - local.len()]
            .trim_end()
            .ends_with('.')
        && imports.iter().any(|import| {
            import.local == local
                && import.source == "@angular/core"
                && import.imported.as_deref() == Some("assertInInjectionContext")
        })
}

/// The property names under which a function owner only stores itself (#20486):
/// `return { reference: minLength, ... }`. `Some` means every value use of
/// `name` is such a value and the owner body has no way to read it back, so no
/// call of it starts inside the owner. The returned literal is never bound to a
/// name, so only `this` reaches it; `this` must stay the object of a member
/// that is neither one of these keys, `name`, nor the callee of a call. Any
/// other shape is `None` and keeps the recursive reading.
pub(super) fn stored_self_reference_keys(
    owner: &TypeScriptOwner,
    name: &str,
) -> Option<Vec<String>> {
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    OWNER_WRAPPERS.iter().find_map(|(prefix, suffix)| {
        let wrapped = format!("{prefix}{source}{suffix}");
        let name = name.to_string();
        parse_on_worker(&owner.file, &wrapped, move |file, text, allocator| {
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut returned = ReturnedSelfValues {
                name: &name,
                seen_owner: false,
                values: Vec::new(),
            };
            oxc_ast_visit::Visit::visit_program(&mut returned, &parsed.program);
            let mut uses = SelfReadBack {
                name: &name,
                values: &returned.values,
                stored: 0,
                refused: false,
            };
            oxc_ast_visit::Visit::visit_program(&mut uses, &parsed.program);
            (!uses.refused && uses.stored > 0 && uses.stored == returned.values.len())
                .then(|| returned.values.into_iter().map(|(_, key)| key).collect())
        })
        .ok()
        .flatten()
    })
}

/// Finds `key: name` values of object literals the owner itself returns.
struct ReturnedSelfValues<'n> {
    name: &'n str,
    seen_owner: bool,
    /// Start offset of the stored identifier and its property name.
    values: Vec<(u32, String)>,
}

impl ReturnedSelfValues<'_> {
    fn returned(&mut self, expr: &Expression<'_>) {
        let Expression::ObjectExpression(object) = expr.get_inner_expression() else {
            return;
        };
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                continue;
            };
            if property.kind != PropertyKind::Init || property.method || property.computed {
                continue;
            }
            let key = match &property.key {
                PropertyKey::StaticIdentifier(key) => key.name.as_str(),
                PropertyKey::StringLiteral(key) => key.value.as_str(),
                _ => continue,
            };
            // `then` is called by `await`, `__proto__` sets the prototype.
            if key == "then" || key == "__proto__" {
                continue;
            }
            if let Expression::Identifier(value) = &property.value
                && value.name == self.name
            {
                self.values.push((value.span.start, key.to_string()));
            }
        }
    }

    /// Returns of the owner body, not of functions nested in it.
    fn statement(&mut self, statement: &Statement<'_>) {
        match statement {
            Statement::ReturnStatement(ret) => {
                if let Some(argument) = &ret.argument {
                    self.returned(argument);
                }
            }
            Statement::BlockStatement(block) => {
                for statement in &block.body {
                    self.statement(statement);
                }
            }
            Statement::IfStatement(branch) => {
                self.statement(&branch.consequent);
                if let Some(alternate) = &branch.alternate {
                    self.statement(alternate);
                }
            }
            _ => {}
        }
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for ReturnedSelfValues<'_> {
    fn visit_function(&mut self, function: &Function<'a>, _flags: oxc_syntax::scope::ScopeFlags) {
        if std::mem::replace(&mut self.seen_owner, true) || function.r#async || function.generator {
            return;
        }
        for statement in function.body.iter().flat_map(|body| &body.statements) {
            self.statement(statement);
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if std::mem::replace(&mut self.seen_owner, true) || arrow.r#async {
            return;
        }
        if let Some(expression) = arrow.get_expression() {
            self.returned(expression);
        } else {
            for statement in &arrow.body.statements {
                self.statement(statement);
            }
        }
    }
}

/// Refuses any use of the name or of `this` that could read a stored self
/// reference back.
struct SelfReadBack<'n> {
    name: &'n str,
    values: &'n [(u32, String)],
    stored: usize,
    refused: bool,
}

impl SelfReadBack<'_> {
    fn refuse_this_callee(&mut self, callee: &Expression<'_>) {
        if let Some(member) = callee.get_inner_expression().as_member_expression()
            && matches!(
                member.object().get_inner_expression(),
                Expression::ThisExpression(_)
            )
        {
            self.refused = true;
        }
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for SelfReadBack<'_> {
    fn visit_identifier_reference(&mut self, ident: &IdentifierReference<'a>) {
        if ident.name == self.name {
            if self.values.iter().any(|(at, _)| *at == ident.span.start) {
                self.stored += 1;
            } else {
                self.refused = true;
            }
        } else if ident.name == "eval" {
            self.refused = true;
        }
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if matches!(member.object, Expression::ThisExpression(_)) {
            let property = member.property.name.as_str();
            self.refused |=
                property == self.name || self.values.iter().any(|(_, key)| key == property);
        } else {
            oxc_ast_visit::walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_this_expression(&mut self, _this: &ThisExpression) {
        self.refused = true;
    }

    fn visit_super(&mut self, _super: &Super) {
        self.refused = true;
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.refuse_this_callee(&call.callee);
        oxc_ast_visit::walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, call: &NewExpression<'a>) {
        self.refuse_this_callee(&call.callee);
        oxc_ast_visit::walk::walk_new_expression(self, call);
    }

    fn visit_tagged_template_expression(&mut self, tagged: &TaggedTemplateExpression<'a>) {
        self.refuse_this_callee(&tagged.tag);
        oxc_ast_visit::walk::walk_tagged_template_expression(self, tagged);
    }
}

/// Whether a test could read one of the stored self references and call the
/// owner with another input. The only mentions of a key that are allowed are
/// an expected `key: name` property and, when the key is the owner's name, the
/// name itself; a `.key` member, a quoted key or a renaming destructure is
/// read as a possible call.
pub(super) fn test_reads_stored_reference(body: &str, keys: &[String], name: &str) -> bool {
    keys.iter().any(|key| {
        let quoted = ['\'', '"', '`'].iter().any(|quote| {
            body.match_indices(&format!("{quote}{key}{quote}"))
                // The owner's name is often a test title, so only an index
                // access counts for it.
                .any(|(at, _)| key != name || body[..at].trim_end().ends_with('['))
        });
        quoted
            || body.match_indices(key.as_str()).any(|(at, _)| {
                let before = &body[..at];
                let after = &body[at + key.len()..];
                if before.chars().next_back().is_some_and(is_identifier_part)
                    || after.starts_with(is_identifier_part)
                    || before.ends_with(['\'', '"', '`'])
                {
                    return false;
                }
                let before = before.trim_end();
                if before.ends_with('.') && !before.ends_with("...") {
                    return true;
                }
                match after.trim_start().strip_prefix(':') {
                    Some(value) => !value
                        .trim_start()
                        .strip_prefix(name)
                        .is_some_and(|rest| !rest.starts_with(is_identifier_part)),
                    None => key != name,
                }
            })
    })
}

/// A line starting with a comparison may actually finish an operand from the
/// previous line (`return base +\n a > 60`). Confirm the parser's comparison
/// still starts at the selected token in the complete owner.
pub(super) fn comparison_starts_at_column(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    column: usize,
) -> bool {
    if line <= owner.source_start_line() {
        return true;
    }
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    let offset = line - owner.source_start_line() - 1;
    let Some((newline, _)) = source.match_indices('\n').nth(offset) else {
        return false;
    };
    let line_start = newline + 1;
    let line_text = line_text.trim_end_matches('\r');
    let owner_line = match source[line_start..].split_once('\n') {
        Some((owner_line, _)) => owner_line.trim_end_matches('\r') == line_text,
        // The owner can end before its last line does: the `;` after an arrow
        // function's expression body belongs to the enclosing declaration.
        None => line_text.starts_with(&source[line_start..]),
    };
    if !owner_line {
        return false;
    }
    let start = line_start + column;

    struct ComparisonStart {
        offset: usize,
        found: bool,
    }
    impl<'a> oxc_ast_visit::Visit<'a> for ComparisonStart {
        fn visit_expression(&mut self, expr: &Expression<'a>) {
            self.found |= comparison(expr) && expr.span().start as usize == self.offset;
            if !self.found {
                oxc_ast_visit::walk::walk_expression(self, expr);
            }
        }
    }
    for (prefix, suffix) in OWNER_WRAPPERS {
        let wrapped = format!("{prefix}{source}{suffix}");
        let result = parse_on_worker(&owner.file, &wrapped, move |file, text, allocator| {
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut visitor = ComparisonStart {
                offset: prefix.len() + start,
                found: false,
            };
            oxc_ast_visit::Visit::visit_program(&mut visitor, &parsed.program);
            Some(visitor.found)
        });
        if let Ok(Some(confirmed)) = result {
            return confirmed;
        }
    }
    false
}

/// The source offset of the first statement of the outermost function body
/// in `program`, or `None` when no body exists or the outermost body is
/// empty. Parameter default values are walked before the body, so a default
/// that holds its own function makes this the default's body: the caller
/// then sees a statement on another line and fails closed.
fn first_body_statement_start(program: &oxc_ast::ast::Program<'_>) -> Option<usize> {
    struct First {
        seen: bool,
        start: Option<usize>,
    }
    impl<'a> oxc_ast_visit::Visit<'a> for First {
        fn visit_function_body(&mut self, it: &oxc_ast::ast::FunctionBody<'a>) {
            if self.seen {
                return;
            }
            self.seen = true;
            self.start = if it.directives.is_empty() {
                it.statements
                    .first()
                    .map(|statement| statement.span().start as usize)
            } else {
                None
            };
        }
    }
    let mut first = First {
        seen: false,
        start: None,
    };
    oxc_ast_visit::Visit::visit_program(&mut first, program);
    first.start
}

/// `true` when the changed source `line` (1-based, module coordinates) is
/// where the first statement of `owner`'s own body starts (#12281 re-review).
/// A guard only flips the outcome for every test input when every call
/// evaluates it: an earlier statement may return, throw, branch or loop
/// first, and a guard nested in a block, loop or callback may never run. The
/// owner's recorded source is parsed as a function, a class member or an
/// expression; anything that does not parse, an empty body, a body with
/// directives, or a first statement on another line fails closed to `false`.
pub(crate) fn typescript_changed_line_is_first_body_statement(
    owner: &TypeScriptOwner,
    line: usize,
) -> bool {
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    if line < owner.start_line {
        return false;
    }
    for (prefix, suffix) in OWNER_WRAPPERS {
        let wrapped = format!("{prefix}{source}{suffix}");
        let start = parse_on_worker(&owner.file, &wrapped, move |file, text, allocator| {
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            Some(first_body_statement_start(&parsed.program))
        });
        let Ok(Some(start)) = start else {
            continue;
        };
        let Some(start) = start.and_then(|start| start.checked_sub(prefix.len())) else {
            return false;
        };
        let Some(before) = source.get(..start) else {
            return false;
        };
        return owner.start_line + before.matches('\n').count() == line;
    }
    false
}

#[cfg(test)]
mod tests;
