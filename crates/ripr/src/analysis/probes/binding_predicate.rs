//! Bounded changed-binding → predicate-operand relation (#3294, P2 of
//! #3215).
//!
//! A diff that changes a `let` initializer changes the value later
//! predicates branch on, but the lexical probe scanner cannot see that
//! link: a changed `let end = …;` line lands in the catch-all
//! static-unknown family with a generic "changed syntax is not mapped"
//! finding even when the same function contains the exact `end == start`
//! predicate the tests discriminate.
//!
//! This module resolves that link producer-side, under narrow rules:
//!
//! - one simple `let <ident> = <init>;` line (no destructuring, no
//!   pattern);
//! - uses searched only within the owning function's body (sibling
//!   functions never relate);
//! - the binding must reach the use without a re-binding (shadowing,
//!   including a destructuring re-bind) or a reassignment between the
//!   changed declaration and the use — any such event ends the live
//!   span at that point;
//! - the use must be a direct identifier operand of a comparison
//!   (`==`, `!=`, `<`, `<=`, `>`, `>=`), a direct boolean test
//!   (`if ident`, `while ident`), or a `match` scrutinee, with comment
//!   and string text masked;
//! - a use line that is a macro invocation or carries closure pipes
//!   fails closed: it is recorded as the explicit blocker, never
//!   related.
//!
//! The relation never evaluates the initializer. It names the earliest
//! unsupported initializer operation when one is present, so the finding
//! can state the exact predicate and the exact unresolved edge instead
//! of a generic syntax limitation.

use crate::analysis::language::{changed_let_binding, mask_rust_comments_and_strings};

mod resolution_memo;

/// Which operand position the binding occupies at the predicate use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PredicateOperandSide {
    Left,
    Right,
    /// Direct boolean test (`if ident`, `while ident`).
    Boolean,
    /// Direct `match` scrutinee.
    MatchScrutinee,
}

/// Why the relation did not reach a direct use. Retained on the typed
/// relation (and asserted in tests) so the scope decision is explicit
/// instead of a silent drop (#3294: shadowing, closure capture,
/// mutation, and macro ambiguity are named limitations).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BindingUseScope {
    /// A later `let` re-bound the identifier before any predicate use.
    ShadowedBeforeUse,
    /// The identifier was reassigned between the changed binding and
    /// the predicate use.
    ReassignedBeforeUse,
    /// The only candidate use sits inside a closure body; ripr does not
    /// model capture or call timing.
    ClosureCaptureUnsupported,
    /// The only candidate use sits inside a macro invocation; ripr does
    /// not expand macros.
    MacroExpansionUnsupported,
    /// The changed declaration's block ended before any predicate use;
    /// a later same-named binding is a different binding.
    ScopeExitedBeforeUse,
    /// Binding patterns cannot be parsed, so declaration identity is unread.
    BindingSyntaxUnsupported,
    /// No direct predicate use of the binding exists in the function.
    NoPredicateUse,
}

/// Whether the changed initializer's operand value can be named without
/// evaluating anything. A bare literal or identifier copy is textual;
/// anything else is unresolved and names its earliest operation (the
/// leftmost operation token in the initializer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BindingValueResolution {
    ResolvedToText(String),
    Unresolved { earliest_operation: String },
}

/// One direct `changed_binding -> predicate_operand` use (#3294).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangedBindingPredicateUse {
    pub(crate) binding: String,
    /// Absolute (new-file) line of the changed `let` declaration, so a
    /// finding retargeted onto an unchanged predicate line can name the
    /// changed binding's own line (#12118).
    pub(crate) binding_line: usize,
    /// The changed initializer text (the `…` of `let ident = …;`).
    pub(crate) initializer: String,
    /// The exact predicate line text at the use site.
    pub(crate) predicate_expression: String,
    /// Absolute (new-file) line of the predicate use.
    pub(crate) predicate_line: usize,
    pub(crate) operand_side: PredicateOperandSide,
    pub(crate) value_resolution: BindingValueResolution,
}

/// The relation outcome for one changed binding: every direct use that
/// survives the scope rules, or the first blocker when none does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BindingPredicateResolution {
    DirectUses(Vec<ChangedBindingPredicateUse>),
    NoDirectUse { scope: BindingUseScope },
}

/// Comparison operators the relation supports. Two-character operators
/// must be checked before their one-character prefixes.
const COMPARISON_OPERATORS: [&str; 6] = ["==", "!=", "<=", ">=", "<", ">"];

/// Resolve the relation for a changed `let` line against the owning
/// function body. `body_start_line` is the function's absolute start
/// line (body line offset 0 sits on it), and `changed_line` is the
/// changed declaration's absolute line: only uses after that line, with
/// no intervening shadow or reassignment, relate.
///
/// Region tracking keeps the scan inside the owning function's own
/// scope (review-hardened #3294): braces opened by a closure or a
/// nested item are no-use regions (their bodies are separate binding
/// scopes or unmodeled capture), and lines inside an unclosed foreign
/// expression (running parentheses from a previous line) are
/// continuations, not use sites.
///
/// Every seam of an owner asks this about the same owner body, so the
/// answer is memoized per thread by the exact question (#15189).
pub(crate) fn resolve_changed_binding_uses(
    binding: &str,
    initializer: &str,
    body: &str,
    body_start_line: usize,
    changed_line: usize,
) -> BindingPredicateResolution {
    resolution_memo::resolved(
        resolution_memo::Question {
            binding,
            initializer,
            body,
            body_start_line,
            changed_line,
        },
        scan_changed_binding_uses,
    )
}

/// The uncached reading behind [`resolve_changed_binding_uses`].
fn scan_changed_binding_uses(
    binding: &str,
    initializer: &str,
    body: &str,
    body_start_line: usize,
    changed_line: usize,
) -> BindingPredicateResolution {
    resolve_binding_uses(
        binding,
        initializer,
        body,
        body_start_line,
        changed_line,
        false,
    )
}

/// The same liveness/scope authority for an exact `binding.len()` comparison.
/// This relation establishes only the receiver binding, never its type or value.
/// It is not memoized: the memo question does not carry the length form.
pub(crate) fn resolve_changed_binding_length_uses(
    binding: &str,
    initializer: &str,
    body: &str,
    body_start_line: usize,
    changed_line: usize,
) -> BindingPredicateResolution {
    resolve_binding_uses(
        binding,
        initializer,
        body,
        body_start_line,
        changed_line,
        true,
    )
}

fn resolve_binding_uses(
    binding: &str,
    initializer: &str,
    body: &str,
    body_start_line: usize,
    changed_line: usize,
    length: bool,
) -> BindingPredicateResolution {
    let Some(declarations) = binding_declaration_sites(body, binding, body_start_line) else {
        return BindingPredicateResolution::NoDirectUse {
            scope: BindingUseScope::BindingSyntaxUnsupported,
        };
    };
    let direct_operand = |line: &str| {
        if length {
            // Strip only the exact suffix for the existing whole-operand
            // matcher. A field, longer receiver, call/index interior,
            // arithmetic or subsequent method remains a non-direct operand.
            let receiver = format!("{binding}.len()");
            line.contains(&receiver)
                .then(|| direct_predicate_operand(&line.replace(&receiver, binding), binding))
                .flatten()
        } else {
            direct_predicate_operand(line, binding)
        }
    };
    let masked = mask_rust_comments_and_strings(body);
    let mut uses = Vec::new();
    let mut live = false;
    let mut blocker: Option<BindingUseScope> = None;
    let mut brace_regions: Vec<bool> = Vec::new();
    let mut open_parens: isize = 0;
    let mut pending_item_signature = false;
    // The brace depth at the changed declaration: when the scan leaves
    // that depth, the declaration's scope has ended and the binding no
    // longer exists — a same-named outer binding's later uses belong to
    // that outer binding, never to this one (#3294 review).
    let mut declaration_depth: Option<usize> = None;
    for (offset, (raw_line, masked_line)) in body.lines().zip(masked.lines()).enumerate() {
        let absolute = body_start_line + offset;
        let masked_trimmed = masked_line.trim();
        let leading_closes = masked_trimmed.chars().take_while(|ch| *ch == '}').count();
        for _ in 0..leading_closes {
            brace_regions.pop();
        }
        if live && declaration_depth.is_some_and(|depth| brace_regions.len() < depth) {
            live = false;
            // The function's own closing brace empties the region
            // stack — that is the end of the scan, not a scope event.
            if !brace_regions.is_empty() {
                blocker.get_or_insert(BindingUseScope::ScopeExitedBeforeUse);
            }
        }
        let opens = masked_line.matches('{').count();
        let closes = masked_line.matches('}').count();
        let in_continuation = open_parens > 0;
        let inside_no_use = brace_regions.iter().any(|no_use| *no_use);

        // A nested item's multi-line signature: skip until its body
        // brace opens (a no-use region) or a `;` ends the bodyless
        // item.
        if pending_item_signature {
            let opens_here = masked_line.contains('{');
            reconcile_braces(&mut brace_regions, opens, closes, leading_closes, true);
            if opens_here || masked_trimmed.ends_with(';') {
                pending_item_signature = false;
            }
            open_parens = (open_parens + paren_delta(masked_line)).max(0);
            continue;
        }
        // Nested items (and the owner's own signature line) are never
        // use sites; a nested item's parameters and locals are a
        // separate binding scope, so its whole body is a no-use region.
        // The owner's own signature (offset 0) opens the body the scan
        // lives in, so its brace stays a plain region.
        if is_item_line(masked_trimmed) {
            let item_no_use = offset > 0;
            if !masked_line.contains('{') && !masked_trimmed.ends_with(';') {
                pending_item_signature = true;
            }
            reconcile_braces(
                &mut brace_regions,
                opens,
                closes,
                leading_closes,
                item_no_use,
            );
            open_parens = (open_parens + paren_delta(masked_line)).max(0);
            continue;
        }
        if !inside_no_use {
            // The parsed pattern, not a `let ` prefix or the last word before
            // `=`, identifies shadows. This includes typed/multiline bindings.
            let declarations_here = declarations.get(&absolute).copied().unwrap_or(0);
            if live && absolute > changed_line && declarations_here > 0 {
                live = false;
                blocker.get_or_insert(BindingUseScope::ShadowedBeforeUse);
            }
            if masked_trimmed.starts_with("let ") {
                if let Some((declared, _)) = changed_let_binding(masked_trimmed) {
                    if declared == binding {
                        if absolute == changed_line {
                            if declarations_here > 1 {
                                live = false;
                                blocker.get_or_insert(BindingUseScope::ShadowedBeforeUse);
                            } else {
                                live = true;
                                declaration_depth = Some(brace_regions.len());
                            }
                        } else if live {
                            live = false;
                            blocker.get_or_insert(BindingUseScope::ShadowedBeforeUse);
                        }
                    } else if live && direct_operand(masked_trimmed).is_some() {
                        // Another binding's `let` initializer may still
                        // carry a closure capture or macro use of ours.
                        // V1 relates no predicate inside a foreign
                        // initializer, but the closure/macro ambiguity
                        // is recorded as the explicit blocker rather
                        // than silently dropped.
                        if has_closure_pipes(masked_trimmed) {
                            blocker.get_or_insert(BindingUseScope::ClosureCaptureUnsupported);
                        } else if is_macro_invocation_line(masked_trimmed) {
                            blocker.get_or_insert(BindingUseScope::MacroExpansionUnsupported);
                        }
                    }
                    reconcile_braces(
                        &mut brace_regions,
                        opens,
                        closes,
                        leading_closes,
                        has_closure_pipes(masked_trimmed),
                    );
                    open_parens = (open_parens + paren_delta(masked_line)).max(0);
                    continue;
                }
                // Parsed patterns above already adjudicate non-simple lets;
                // a type name or initializer mention is not a new binding.
                reconcile_braces(
                    &mut brace_regions,
                    opens,
                    closes,
                    leading_closes,
                    has_closure_pipes(masked_trimmed),
                );
                open_parens = (open_parens + paren_delta(masked_line)).max(0);
                continue;
            }
            // `if let`/`while let`/`for` bind their own pattern
            // variable: a same-named binding there is a re-bind, and
            // the control line is never a predicate use of ours.
            if live && pattern_control_rebinds(masked_trimmed, binding) {
                live = false;
                blocker.get_or_insert(BindingUseScope::ShadowedBeforeUse);
            } else if live && is_reassignment(masked_trimmed, binding) {
                live = false;
                blocker.get_or_insert(BindingUseScope::ReassignedBeforeUse);
            } else if live && !in_continuation {
                let side = direct_operand(masked_trimmed);
                if let Some(side) = side {
                    if is_macro_invocation_line(masked_trimmed) {
                        blocker.get_or_insert(BindingUseScope::MacroExpansionUnsupported);
                    } else if has_closure_pipes(masked_trimmed) {
                        blocker.get_or_insert(BindingUseScope::ClosureCaptureUnsupported);
                    } else {
                        uses.push(ChangedBindingPredicateUse {
                            binding: binding.to_string(),
                            binding_line: changed_line,
                            initializer: initializer.to_string(),
                            predicate_expression: raw_line.trim().to_string(),
                            predicate_line: absolute,
                            operand_side: side,
                            value_resolution: value_resolution(initializer),
                        });
                    }
                }
            }
        }
        reconcile_braces(
            &mut brace_regions,
            opens,
            closes,
            leading_closes,
            has_closure_pipes(masked_line),
        );
        open_parens = (open_parens + paren_delta(masked_line)).max(0);
    }
    if uses.is_empty() {
        BindingPredicateResolution::NoDirectUse {
            scope: blocker.unwrap_or(BindingUseScope::NoPredicateUse),
        }
    } else {
        BindingPredicateResolution::DirectUses(uses)
    }
}

/// Actual declaration sites for this value name in the owning function.
/// Nested functions, closures and const/static initializers have other scopes.
/// The bounded syntax memo retains the complete source text as its identity.
fn binding_declaration_sites(
    body: &str,
    binding: &str,
    body_start_line: usize,
) -> Option<std::collections::BTreeMap<usize, usize>> {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    let parsed = crate::analysis::syntax::parse_clean_source_file_memoized(body)?;
    let owner = parsed.tree().syntax().children().find_map(ast::Fn::cast)?;
    let mut sites = std::collections::BTreeMap::new();
    for node in owner.syntax().descendants() {
        let mut in_owner = false;
        for ancestor in node.ancestors().skip(1) {
            if ancestor == *owner.syntax() {
                in_owner = true;
                break;
            }
            if ast::Fn::can_cast(ancestor.kind())
                || ast::ClosureExpr::can_cast(ancestor.kind())
                || ast::Const::can_cast(ancestor.kind())
                || ast::Static::can_cast(ancestor.kind())
            {
                break;
            }
        }
        if !in_owner {
            continue;
        }
        let (pattern, start) = if let Some(local) = ast::LetStmt::cast(node.clone()) {
            (local.pat()?, local.let_token()?.text_range().start())
        } else if let Some(local) = ast::LetExpr::cast(node.clone()) {
            (local.pat()?, local.let_token()?.text_range().start())
        } else if let Some(loop_) = ast::ForExpr::cast(node.clone()) {
            (loop_.pat()?, loop_.for_token()?.text_range().start())
        } else if let Some(arm) = ast::MatchArm::cast(node) {
            let pattern = arm.pat()?;
            let start = pattern.syntax().text_range().start();
            (pattern, start)
        } else {
            continue;
        };
        let binds = pattern
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .any(|pattern| {
                pattern.name().is_some_and(|name| {
                    let text = name.text();
                    text.strip_prefix("r#").unwrap_or(text) == binding
                })
            });
        if binds {
            let line = body_start_line
                + body
                    .get(..usize::from(start))?
                    .bytes()
                    .filter(|byte| *byte == b'\n')
                    .count();
            *sites.entry(line).or_insert(0) += 1;
        }
    }
    Some(sites)
}

/// Apply a line's net brace effect to the region stack. Braces the line
/// opens become no-use regions when `no_use` is set (closure bodies,
/// item bodies); braces it closes beyond any already-popped leading
/// closes pop from the stack.
fn reconcile_braces(
    brace_regions: &mut Vec<bool>,
    opens: usize,
    closes: usize,
    leading_closes: usize,
    no_use: bool,
) {
    let net = opens as isize - closes as isize + leading_closes as isize;
    if net > 0 {
        for _ in 0..net {
            brace_regions.push(no_use);
        }
    } else {
        for _ in 0..(-net).min(brace_regions.len() as isize) {
            brace_regions.pop();
        }
    }
}

fn paren_delta(line: &str) -> isize {
    line.matches('(').count() as isize - line.matches(')').count() as isize
}

/// Net parenthesis balance of a changed `let` line with comment/string
/// text masked, so a literal `"("` cannot fake balance. A non-zero
/// delta means the declaration continues on the next line.
pub(crate) fn masked_paren_delta(line: &str) -> isize {
    paren_delta(&mask_rust_comments_and_strings(line))
}

/// Net brace balance of a changed `let` line with comment/string text
/// masked. A non-zero delta means the initializer's block continues on
/// the next line.
pub(crate) fn masked_brace_delta(line: &str) -> isize {
    let masked = mask_rust_comments_and_strings(line);
    masked.matches('{').count() as isize - masked.matches('}').count() as isize
}

/// A nested (or the owner's own) item line: separate binding scope,
/// never a use site.
fn is_item_line(line: &str) -> bool {
    [
        "fn ",
        "pub ",
        "pub(",
        "async ",
        "impl ",
        "struct ",
        "enum ",
        "trait ",
        "mod ",
        "const ",
        "static ",
        "macro_rules!",
        "unsafe ",
        "extern ",
    ]
    .iter()
    .any(|prefix| line.starts_with(prefix))
}

/// An `if let`/`while let`/`for` line whose pattern binds the
/// identifier (e.g. `if let Some(end) = opt {`, `for end in items {`)
/// re-binds it; the control line is a pattern, never a predicate use.
fn pattern_control_rebinds(line: &str, binding: &str) -> bool {
    // Normalize the rustfmt shape `} else if let …` before matching.
    let line = strip_leading_closing_and_else(line);
    let pattern = if let Some(rest) = line
        .strip_prefix("if let ")
        .or_else(|| line.strip_prefix("while let "))
    {
        rest.split_once('=').map_or(rest, |(pattern, _)| pattern)
    } else if let Some(rest) = line.strip_prefix("for ") {
        rest.split_once(" in ").map_or(rest, |(pattern, _)| pattern)
    } else {
        return false;
    };
    pattern
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .any(|token| token == binding)
}

/// `<ident> = …` / `<ident> += …` (and friends) on a live binding —
/// but never `==`, `!=`, `<=`, `>=`, or a `let`.
fn is_reassignment(line: &str, binding: &str) -> bool {
    for operator in ["+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>="] {
        if let Some((lhs, _)) = line.split_once(operator)
            && binding_is_plain_operand(lhs, binding)
        {
            return true;
        }
    }
    if let Some((lhs, rhs)) = line.split_once('=') {
        return binding_is_plain_operand(lhs, binding) && !rhs.trim_start().starts_with('=');
    }
    false
}

/// Whether `text` ends with `binding` as a standalone identifier (not a
/// field path like `self.end`, not a longer identifier).
fn binding_is_plain_operand(text: &str, binding: &str) -> bool {
    let trimmed = text.trim_end();
    let Some(rest) = trimmed.strip_suffix(binding) else {
        return false;
    };
    match rest.chars().next_back() {
        None => true,
        Some(ch) => !(ch == '_' || ch.is_ascii_alphanumeric() || ch == '.'),
    }
}

/// Whether `binding` is a **direct identifier operand** of a supported
/// comparison, boolean test, or `match` scrutinee on this (masked)
/// line. Direct means the operand position holds exactly the binding,
/// optionally behind `&`/`*` — never a method receiver
/// (`end.is_empty()`), a call or index interior (`map.get(&end)`), a
/// composite expression (`end + 1`), a field path (`self.end`), or a
/// longer identifier (`endpoint`).
fn direct_predicate_operand(line: &str, binding: &str) -> Option<PredicateOperandSide> {
    let base = strip_leading_closing_and_else(line);
    let is_boolean_control = ["if ", "while "]
        .iter()
        .any(|prefix| base.starts_with(prefix));
    let is_match_control = base.starts_with("match ");
    let head = strip_control_keywords(base);
    for operator in COMPARISON_OPERATORS {
        let mut search = 0;
        // Operator offsets only grow within one pass, so both operand
        // scans keep their place instead of re-reading the line for every
        // operator (#14096).
        let mut left_scan = LeftOperandScan::new(head);
        let mut right_scan = RightOperandScan::new(head);
        while let Some(offset) = head[search..].find(operator) {
            let at = search + offset;
            // A `<`/`>` that is half of a shift operator is not a
            // comparison: `sink(flags << end)` must never read as a
            // predicate use of `end` (#3294 review).
            if is_shift_operator_half(head, at, operator) {
                search = at + operator.len();
                continue;
            }
            // An operator inside unclosed parentheses/brackets sits in
            // a call or index argument, not at statement level.
            left_scan.advance_to(at);
            if left_scan.has_unclosed_group() {
                search = at + operator.len();
                continue;
            }
            let left = left_scan.operand_before();
            let right = right_scan.operand_after(at + operator.len());
            if operand_is_binding(left, binding) {
                return Some(PredicateOperandSide::Left);
            }
            if operand_is_binding(right, binding) {
                return Some(PredicateOperandSide::Right);
            }
            search = at + operator.len();
        }
    }
    if is_boolean_control {
        let condition_text = head.split('{').next().unwrap_or(head);
        // `if let`/`while let` conditions bind a pattern, they do
        // not test our binding (pattern re-binds are handled by
        // `pattern_control_rebinds`); otherwise the binding must be
        // a whole `&&`/`||` term of the condition.
        if !condition_text.trim_start().starts_with("let ")
            && condition_terms(condition_text).any(|term| operand_is_binding(Some(term), binding))
        {
            return Some(PredicateOperandSide::Boolean);
        }
    }
    if is_match_control {
        let scrutinee = head.split('{').next().unwrap_or(head);
        if operand_is_binding(Some(scrutinee), binding) {
            return Some(PredicateOperandSide::MatchScrutinee);
        }
    }
    None
}

/// Strip leading closing braces and `else` so `} else if …` shapes read
/// as their control form.
fn strip_leading_closing_and_else(line: &str) -> &str {
    let mut base = line.trim_start();
    loop {
        let next = base
            .strip_prefix('}')
            .map(str::trim_start)
            .or_else(|| base.strip_prefix("else ").map(str::trim_start));
        match next {
            Some(stripped) if stripped != base => base = stripped,
            _ => return base,
        }
    }
}

/// Strip a leading control keyword (`if `, `while `, `match `) so the
/// operand scan sees the statement's expression head.
fn strip_control_keywords(base: &str) -> &str {
    ["if ", "while ", "match "]
        .iter()
        .find_map(|prefix| base.strip_prefix(prefix))
        .unwrap_or(base)
}

/// What lies left of an operator, read once per line.
///
/// `advance_to(at)` extends the scanned prefix to `head[..at]`; offsets only
/// grow within one operator pass, so a line is read once however many
/// operators it holds. Re-reading the prefix for every operator made a
/// 500 KB one-line body take 18 seconds (#14096).
struct LeftOperandScan<'a> {
    head: &'a str,
    scanned: usize,
    /// Open `(`/`[` minus closed `)`/`]` in the scanned prefix.
    depth: isize,
    /// End offset of the rightmost `&&` in the scanned prefix.
    last_and_end: usize,
    /// End offset of the rightmost `||` in the scanned prefix.
    last_or_end: usize,
    /// Rightmost `(`/`[`/`{`/`,` in the scanned prefix.
    last_boundary: Option<(usize, u8)>,
    /// Rightmost `)`/`]` in the scanned prefix.
    last_close: Option<usize>,
}

impl<'a> LeftOperandScan<'a> {
    fn new(head: &'a str) -> Self {
        Self {
            head,
            scanned: 0,
            depth: 0,
            last_and_end: 0,
            last_or_end: 0,
            last_boundary: None,
            last_close: None,
        }
    }

    fn advance_to(&mut self, at: usize) {
        let bytes = self.head.as_bytes();
        let at = at.min(bytes.len());
        for index in self.scanned..at {
            let byte = bytes[index];
            match byte {
                b'(' | b'[' => {
                    self.depth += 1;
                    self.last_boundary = Some((index, byte));
                }
                b')' | b']' => {
                    self.depth -= 1;
                    self.last_close = Some(index);
                }
                b'{' | b',' => self.last_boundary = Some((index, byte)),
                b'&' if index > 0 && bytes[index - 1] == b'&' => self.last_and_end = index + 1,
                b'|' if index > 0 && bytes[index - 1] == b'|' => self.last_or_end = index + 1,
                _ => {}
            }
        }
        self.scanned = self.scanned.max(at);
    }

    /// Whether the scanned prefix leaves a `(`/`[` unclosed at the operator
    /// itself: the operator sits inside a call or index argument. A fully
    /// closed group before the operator is fine — the operator is still at
    /// statement level.
    fn has_unclosed_group(&self) -> bool {
        self.depth > 0
    }

    /// The operand text immediately left of the operator: the segment
    /// since the nearest `&&`/`||`/`(`/`[`/`{`/`,` boundary. `None` when
    /// that boundary was a group opener or the segment still holds a group
    /// character — both mean the operand position is a call/index interior
    /// or a composite.
    fn operand_before(&self) -> Option<&'a str> {
        // A `||` counts only when it follows the last `&&`.
        let term_start = self.last_and_end.max(self.last_or_end);
        let start = match self.last_boundary {
            Some((at, _)) if at < term_start => term_start,
            Some((_, b'(' | b'[')) => return None,
            Some((at, _)) => at + 1,
            None => term_start,
        };
        if self.last_close.is_some_and(|close| close >= start) {
            return None;
        }
        self.head.get(start..self.scanned)
    }
}

/// What lies right of an operator, read once per line: the next `&&`,
/// `||` and group character at or after a start offset that only grows
/// within one operator pass.
struct RightOperandScan<'a> {
    head: &'a str,
    next_and: NextOccurrence,
    next_or: NextOccurrence,
    next_group: NextOccurrence,
}

impl<'a> RightOperandScan<'a> {
    fn new(head: &'a str) -> Self {
        Self {
            head,
            next_and: NextOccurrence::default(),
            next_or: NextOccurrence::default(),
            next_group: NextOccurrence::default(),
        }
    }

    /// The operand text immediately right of an operator that ends at
    /// `start`: the segment up to the nearest
    /// `&&`/`||`/`(`/`[`/`)`/`]`/`{`/`,` boundary.
    fn operand_after(&mut self, start: usize) -> Option<&'a str> {
        let head = self.head;
        let and = self
            .next_and
            .at_or_after(head, start, |rest| rest.find("&&"));
        let or = self
            .next_or
            .at_or_after(head, start, |rest| rest.find("||"));
        let group = self.next_group.at_or_after(head, start, |rest| {
            rest.find(['(', '[', ')', ']', '{', ','])
        });
        let end = [and, or, group]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(head.len());
        head.get(start..end)
    }
}

/// The leftmost occurrence of one pattern at or after a growing start
/// offset. A cached answer stays the answer until the start passes it, so
/// the line is searched once across all queries.
#[derive(Default)]
struct NextOccurrence {
    searched: bool,
    found: Option<usize>,
}

impl NextOccurrence {
    fn at_or_after(
        &mut self,
        head: &str,
        start: usize,
        find: impl Fn(&str) -> Option<usize>,
    ) -> Option<usize> {
        let stale = match self.found {
            Some(found) => found < start,
            // Nothing from an earlier start means nothing from a later one.
            None => !self.searched,
        };
        if stale {
            self.searched = true;
            self.found = head
                .get(start..)
                .and_then(find)
                .map(|offset| start + offset);
        }
        self.found
    }
}

/// The `&&`/`||`-separated terms of a boolean condition.
fn condition_terms(condition: &str) -> impl Iterator<Item = &str> {
    condition
        .split("&&")
        .flat_map(|part| part.split("||"))
        .map(str::trim)
}

/// Whether an operand segment is exactly `binding`, behind any number
/// of `&`/`*` references and dereferences.
fn operand_is_binding(operand: Option<&str>, binding: &str) -> bool {
    let Some(operand) = operand else {
        return false;
    };
    let mut operand = operand.trim();
    loop {
        let stripped = operand
            .strip_prefix('&')
            .or_else(|| operand.strip_prefix('*'))
            .map(str::trim_start);
        match stripped {
            Some(next) => operand = next,
            None => break,
        }
    }
    operand == binding
}

/// Whether the `<`/`>` at `at` is one character of a `<<`/`>>` shift
/// operator rather than a comparison.
fn is_shift_operator_half(line: &str, at: usize, operator: &str) -> bool {
    if operator != "<" && operator != ">" {
        return false;
    }
    let before = line[..at].chars().next_back();
    let after = line[at + 1..].chars().next();
    matches!(before, Some('<') | Some('>')) || matches!(after, Some('<') | Some('>'))
}

/// A use line that invokes a macro (`ensure!(…)`, `debug_assert!(…)`):
/// ripr does not expand macros, so the use fails closed. `!(`
/// negation is not a macro — the `!` must follow an identifier.
fn is_macro_invocation_line(line: &str) -> bool {
    line.char_indices().any(|(at, character)| {
        character == '!'
            && line[at + 1..].starts_with('(')
            && line[..at]
                .chars()
                .next_back()
                .is_some_and(|prev| prev.is_ascii_alphanumeric() || prev == '_')
    })
}

/// A use line carrying closure pipes (`|x| …`, `move |x|`): the capture
/// and call timing are not modeled, so the use fails closed. `||` in a
/// boolean condition is explicitly not a closure pipe, and a single `|`
/// between operands is a bitwise OR, not a pipe — a pipe counts only in
/// an argument position (line start, or after `=`, `(`, `,`, `;`, `{`).
fn has_closure_pipes(line: &str) -> bool {
    let without_boolean_ops = line.replace("||", "");
    without_boolean_ops.char_indices().any(|(at, character)| {
        if character != '|' {
            return false;
        }
        let before = without_boolean_ops[..at].trim_end().chars().next_back();
        matches!(
            before,
            None | Some('=') | Some('(') | Some(',') | Some(';') | Some('{')
        )
    })
}

/// The earliest (leftmost) unresolved operation in the initializer, or
/// `None` when the initializer is a bare literal/identifier copy. Any
/// call or arithmetic is unresolved — ripr never pretends to know an
/// operand value it did not evaluate. Operation characters inside a
/// string literal never count: the scan runs over masked text.
fn value_resolution(initializer: &str) -> BindingValueResolution {
    let trimmed = initializer.trim();
    let masked = mask_rust_comments_and_strings(trimmed);
    match earliest_operation(&masked) {
        Some(earliest_operation) => BindingValueResolution::Unresolved { earliest_operation },
        None => BindingValueResolution::ResolvedToText(trimmed.to_string()),
    }
}

fn earliest_operation(trimmed: &str) -> Option<String> {
    const STD_OPERATION_TOKENS: [&str; 5] =
        [".find(", ".rfind(", ".len_utf8(", ".chars(", ".map_or("];
    let mut best: Option<(usize, String)> = None;
    let mut consider = |at: usize, operation: String| {
        if best.as_ref().is_none_or(|(pos, _)| at < *pos) {
            best = Some((at, operation));
        }
    };
    for token in STD_OPERATION_TOKENS {
        if let Some(at) = trimmed.find(token) {
            consider(at, token.to_string());
        }
    }
    for token in ["<<", ">>"] {
        if let Some(at) = trimmed.find(token) {
            consider(at, token.to_string());
        }
    }
    if let Some(at) = trimmed.find('(') {
        consider(at, trimmed[..=at].to_string());
    }
    for (at, character) in trimmed.char_indices() {
        match character {
            '+' | '*' | '/' | '%' | '&' | '|' | '^' | '<' | '>' => {
                consider(at, character.to_string());
            }
            // A `-` is an operation only between operands; a leading or
            // post-operator `-` is a literal sign, not an operation.
            '-' if at > 0
                && trimmed[..at]
                    .trim_end()
                    .chars()
                    .next_back()
                    .is_some_and(|prev| {
                        prev.is_ascii_alphanumeric() || prev == '_' || prev == ')' || prev == ']'
                    }) =>
            {
                consider(at, character.to_string());
            }
            _ => {}
        }
    }
    best.map(|(_, operation)| operation)
}

#[cfg(test)]
mod tests;
