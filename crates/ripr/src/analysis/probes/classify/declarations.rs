//! Parser-confirmed declarations stay unknown, not executable fields.

use super::super::lexical::classify_changed_line;
use super::{ParserProbeShape, source_line_byte_range};
use crate::analysis::facts::FileData;
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::ProbeFamily;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, ast};
use std::ops::Range;

/// One source-local preparation shared by the cancellation chunks. A failed
/// parse is retained as a refusal too, so it is not retried per chunk.
pub(super) struct TypeBoundLines<'a> {
    source: &'a str,
    syntax: Option<TypeBoundSyntax>,
}

struct TypeBoundSyntax {
    tokens: LineTokens,
    declarations: Vec<Range<usize>>,
    line_starts: Vec<usize>,
}

impl<'a> TypeBoundLines<'a> {
    pub(super) fn new(source: &'a str) -> Self {
        #[cfg(test)]
        TYPE_BOUND_PREPARATIONS.with(|count| count.set(count.get() + 1));
        let syntax = parse_clean_source_file(source).map(|parse| {
            let root = parse.tree();
            let tokens = LineTokens::new(root.syntax());
            let declarations = root
                .syntax()
                .descendants()
                .filter(supported_bound_declaration)
                .map(|node| {
                    let range = node.text_range();
                    u32::from(range.start()) as usize..u32::from(range.end()) as usize
                })
                .collect();
            let line_starts = std::iter::once(0)
                .chain(source.match_indices('\n').map(|(at, _)| at + 1))
                .collect();
            TypeBoundSyntax {
                tokens,
                declarations,
                line_starts,
            }
        });
        Self { source, syntax }
    }

    pub(super) fn verdicts(&self, lines: &[crate::analysis::diff::ChangedLine]) -> Vec<bool> {
        let Some(syntax) = &self.syntax else {
            return vec![false; lines.len()];
        };
        lines
            .iter()
            .map(|line| {
                let Some(range) = syntax.line_range(self.source.len(), line.line) else {
                    return false;
                };
                if self.source.get(range.clone()).map(str::trim) != Some(line.text.trim()) {
                    return false;
                }
                let Some(span) = syntax.tokens.declaration_span(range) else {
                    return false;
                };
                syntax
                    .declarations
                    .iter()
                    .any(|node| node.start <= span.start && span.end <= node.end)
            })
            .collect()
    }
}

impl TypeBoundSyntax {
    fn line_range(&self, source_len: usize, line: usize) -> Option<Range<usize>> {
        let start = *self.line_starts.get(line.checked_sub(1)?)?;
        // Exclude LF, retain CR, and keep the empty line after a final LF,
        // exactly as source_line_byte_range does for old-side coordinates.
        let end = self
            .line_starts
            .get(line)
            .map_or(source_len, |next| next - 1);
        Some(start..end)
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static TYPE_BOUND_PREPARATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn type_bound_lines(
    source: &str,
    lines: &[crate::analysis::diff::ChangedLine],
) -> Vec<bool> {
    TypeBoundLines::new(source).verdicts(lines)
}

/// Whether each line touches a type-bound construct, even when the line also
/// holds other code (`fn f<T: Clone>(`, `where T: Clone {`, `x: impl Clone,`).
/// Overlap, not containment: grouping a wrapped signature's lines must never
/// drop a bound that shares a line with parameters or the body opener. A
/// failed parse or unreadable line fails closed to `true` (#8999).
pub(super) fn header_bound_lines(
    source: &str,
    lines: &[crate::analysis::diff::ChangedLine],
) -> Vec<bool> {
    let Some(parse) = parse_clean_source_file(source) else {
        return vec![true; lines.len()];
    };
    let root = parse.tree();
    let bounds = root
        .syntax()
        .descendants()
        .filter(|node| {
            ast::WhereClause::can_cast(node.kind())
                || ast::WherePred::can_cast(node.kind())
                || ast::TypeBoundList::can_cast(node.kind())
        })
        .map(|node| {
            let range = node.text_range();
            u32::from(range.start()) as usize..u32::from(range.end()) as usize
        })
        .collect::<Vec<_>>();
    // Line start offsets once, so the pass stays linear in the file.
    let starts = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect::<Vec<_>>();
    lines
        .iter()
        .map(|line| {
            let Some(&start) = line
                .new_side_line
                .checked_sub(1)
                .and_then(|at| starts.get(at))
            else {
                return true;
            };
            let end = starts
                .get(line.new_side_line)
                .copied()
                .unwrap_or(source.len());
            let range = start..end;
            bounds
                .iter()
                .any(|bound| bound.start < range.end && range.start < bound.end)
        })
        .collect()
}

/// Removed struct and enum-variant field declarations (#9183), judged on the
/// reconstructed old source with the added side's owner and exact-line rule:
/// the line must equal the old source line, every nontrivia token of it must
/// sit inside one supported field declaration, and the lexer must currently
/// read it as `field_construction`. A failed parse, a mismatched line, a
/// discriminant, macro syntax, a body constructor or a shared line stays
/// `false` and keeps its existing probe.
pub(super) fn field_declaration_lines(
    source: &str,
    lines: &[crate::analysis::diff::ChangedLine],
) -> Vec<bool> {
    let Some(parse) = parse_clean_source_file(source) else {
        return vec![false; lines.len()];
    };
    let root = parse.tree();
    lines
        .iter()
        .map(|line| {
            if !classify_changed_line(line.text.trim()).contains(&ProbeFamily::FieldConstruction) {
                return false;
            }
            let Some(range) = source_line_byte_range(source, line.line) else {
                return false;
            };
            if source.get(range.clone()).map(str::trim) != Some(line.text.trim()) {
                return false;
            }
            let Some(span) = declaration_line_span(root.syntax(), range) else {
                return false;
            };
            root.syntax()
                .descendants()
                .filter(supported_field_declaration)
                .any(|node| {
                    let range = node.text_range();
                    u32::from(range.start()) as usize <= span.start
                        && span.end <= u32::from(range.end()) as usize
                })
                // #10268: the same conservative recognition for a field of a
                // struct declared inside an item macro in the old source.
                || macro_struct_field_line(root.syntax(), &span)
        })
        .collect()
}

/// This fallback is used only after ordinary parser-owned expressions have
/// been considered. It never promotes exposure or drops the changed source.
/// Exact current-line equality prevents borrowing new-side context for a
/// different removed/stale line. Shared declaration/expression lines are not
/// eligible. Record fields containing const expressions or macros remain with
/// the existing analysis rather than acquiring a declaration-only disposition.
pub(super) fn declaration_shape<'a>(
    facts: &'a FileData,
    line: usize,
    changed_text: &str,
) -> Option<ParserProbeShape<'a>> {
    if facts.used_lexical_fallback
        || !classify_changed_line(changed_text).contains(&ProbeFamily::FieldConstruction)
    {
        return None;
    }
    let line_range = source_line_byte_range(&facts.source, line)?;
    let source_line = facts.source.get(line_range.clone())?;
    let text = source_line.trim();
    if text.is_empty() || text != changed_text.trim() {
        return None;
    }

    // Reuse the existing parser, not a colon or comment-delimiter heuristic.
    // Real expression shapes take precedence and do not enter this fallback.
    let parse = parse_clean_source_file(&facts.source)?;
    let root = parse.tree();
    let declaration = declaration_line_span(root.syntax(), line_range)?;
    for node in root.syntax().descendants().filter(supported_declaration) {
        let range = node.text_range();
        let start = u32::from(range.start()) as usize;
        let end = u32::from(range.end()) as usize;
        if start <= declaration.start && declaration.end <= end {
            return Some(ParserProbeShape {
                family: ProbeFamily::StaticUnknown,
                start_line: line,
                start_byte: declaration.start,
                text,
                standalone_call: false,
                unsafe_boundary: None,
                unsafe_interior: false,
                removed_arm: None,
            });
        }
    }
    if macro_struct_field_line(root.syntax(), &declaration) {
        return Some(ParserProbeShape {
            family: ProbeFamily::StaticUnknown,
            start_line: line,
            start_byte: declaration.start,
            text,
            standalone_call: false,
            unsafe_boundary: None,
            unsafe_interior: false,
            removed_arm: None,
        });
    }
    None
}

/// A field line of a `struct` declared inside an item macro
/// (`pin_project! { pub struct X { buffered: Option<u8>, } }`). The macro body
/// is an opaque token tree, so no `RecordField` node exists; the line is a
/// declaration when every token sits directly in a `{ .. }` tree whose
/// preceding tokens in the same tree are a `struct` header (#10268). A
/// construction (`Self { a: 1 }`) has no `struct` keyword before its brace.
///
/// The line must read as pure type syntax, because a macro DSL could execute
/// an expression written where a type is expected. It is withheld for a
/// nested brace, a macro `!`, a paren group that is not a type (`compute()`:
/// only a `fn`/`Fn*`/`FnMut`/`FnOnce` argument list or a tuple type after
/// `: < , & * ( [ + ->` qualifies), and an array length that is anything but
/// a literal or a path (`[u8; N + 1]`). The header search runs to the
/// enclosing tree boundary and fails closed on a top-level `,`, so
/// `struct S(u8), T { a: 1 }` does not make `T { .. }` a declaration.
fn macro_struct_field_line(root: &SyntaxNode, span: &Range<usize>) -> bool {
    let Some(first) = root
        .token_at_offset((span.start as u32).into())
        .right_biased()
    else {
        return false;
    };
    // A struct body is a `{ .. }` tree; a fn parameter list is a `( .. )` tree
    // (#13983). Each has its own header and trailer rule below.
    let Some(body) = first
        .parent()
        .filter(|node| is_brace_token_tree(node) || is_paren_token_tree(node))
    else {
        return false;
    };
    let is_fn_params = is_paren_token_tree(&body);
    let in_span = |range: ra_ap_syntax::TextRange| {
        (u32::from(range.start()) as usize) >= span.start
            && (u32::from(range.end()) as usize) <= span.end
    };
    let tokens = body
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| in_span(token.text_range()))
        .filter(|token| !matches!(token.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT))
        .collect::<Vec<_>>();
    // One field per line: a top-level `,` before the last token means the line
    // holds a second field (`b: u8, c: u8,`) or something ambiguous, and a
    // top-level `=` is an initializer or discriminant, never a field type.
    let kind_at = |index: Option<usize>| {
        index
            .and_then(|at| tokens.get(at))
            .map(ra_ap_syntax::SyntaxToken::kind)
    };
    let mut angle_depth = 0usize;
    let mut top_level_colon = false;
    for (index, token) in tokens.iter().enumerate() {
        let top_level = angle_depth == 0 && token.parent().as_ref() == Some(&body);
        let previous = kind_at(index.checked_sub(1));
        let next = kind_at(Some(index + 1));
        // An allowlist: only tokens that can spell a field type are accepted,
        // so a literal, closure, operator, cast, `?`, range or member access
        // keeps its lexical probe (a bare path like `None` or `Foo` is
        // indistinguishable from a type and is the declared limit).
        let pure_type = match token.kind() {
            SyntaxKind::L_PAREN => type_paren_group(token),
            SyntaxKind::L_BRACK => literal_or_path_array_length(token),
            // `<` opens generic arguments only after a path (`Foo<..>`).
            SyntaxKind::L_ANGLE => {
                angle_depth += 1;
                matches!(
                    previous,
                    Some(
                        SyntaxKind::IDENT
                            | SyntaxKind::COLON2
                            | SyntaxKind::SELF_TYPE_KW
                            | SyntaxKind::CRATE_KW
                            | SyntaxKind::FOR_KW
                    )
                )
            }
            // `&` is a reference prefix, never a binary `a & b`/`a && b`.
            SyntaxKind::AMP => !matches!(
                previous,
                Some(
                    SyntaxKind::IDENT
                        | SyntaxKind::SELF_TYPE_KW
                        | SyntaxKind::SELF_KW
                        | SyntaxKind::CRATE_KW
                        | SyntaxKind::SUPER_KW
                        | SyntaxKind::R_PAREN
                        | SyntaxKind::R_BRACK
                        | SyntaxKind::INT_NUMBER
                )
            ),
            // `*` is a raw-pointer prefix: `*const T` / `*mut T`, never a product.
            SyntaxKind::STAR => matches!(next, Some(SyntaxKind::CONST_KW | SyntaxKind::MUT_KW)),
            // Inside a token tree `->` is `-` then `>`: the pair is an arrow.
            SyntaxKind::MINUS => next == Some(SyntaxKind::R_ANGLE),
            SyntaxKind::R_ANGLE if previous == Some(SyntaxKind::MINUS) => true,
            SyntaxKind::R_ANGLE => match angle_depth.checked_sub(1) {
                Some(depth) => {
                    angle_depth = depth;
                    true
                }
                None => false,
            },
            SyntaxKind::COLON => {
                top_level_colon |= top_level;
                true
            }
            SyntaxKind::COMMA => !top_level || index + 1 == tokens.len(),
            SyntaxKind::EQ => angle_depth > 0,
            SyntaxKind::SEMICOLON => !top_level,
            // A length literal belongs to `[T; 4]` only.
            SyntaxKind::INT_NUMBER => {
                previous == Some(SyntaxKind::SEMICOLON) && next == Some(SyntaxKind::R_BRACK)
            }
            // `+` joins bounds (`dyn Fn() + Send`), never arithmetic on a literal.
            SyntaxKind::PLUS => {
                matches!(
                    previous,
                    Some(
                        SyntaxKind::IDENT
                            | SyntaxKind::LIFETIME_IDENT
                            | SyntaxKind::R_ANGLE
                            | SyntaxKind::R_PAREN
                    )
                ) && matches!(
                    next,
                    Some(SyntaxKind::IDENT | SyntaxKind::LIFETIME_IDENT | SyntaxKind::DYN_KW)
                )
            }
            SyntaxKind::IDENT
            | SyntaxKind::LIFETIME_IDENT
            | SyntaxKind::SELF_TYPE_KW
            | SyntaxKind::SELF_KW
            | SyntaxKind::CRATE_KW
            | SyntaxKind::SUPER_KW
            | SyntaxKind::COLON2
            | SyntaxKind::R_PAREN
            | SyntaxKind::R_BRACK
            | SyntaxKind::THIN_ARROW
            | SyntaxKind::DYN_KW
            | SyntaxKind::MUT_KW
            | SyntaxKind::CONST_KW
            | SyntaxKind::IMPL_KW
            | SyntaxKind::FN_KW
            | SyntaxKind::UNSAFE_KW
            | SyntaxKind::EXTERN_KW
            | SyntaxKind::FOR_KW
            | SyntaxKind::PUB_KW
            | SyntaxKind::IN_KW
            | SyntaxKind::POUND
            | SyntaxKind::UNDERSCORE => true,
            _ => false,
        };
        if !pure_type {
            return false;
        }
    }
    if angle_depth != 0 || !top_level_colon {
        return false;
    }
    // A fn parameter list names itself (`fn name(..)`), so it may also sit in
    // a macro-wrapped `impl`/`trait` body or a nested item macro (#13983).
    if is_fn_params {
        return macro_fn_param_header(&body)
            && body.parent().is_some_and(|tree| macro_item_position(&tree));
    }
    // The struct must sit directly in the token tree of one macro call: a
    // macro nested inside another macro's input is opaque twice over.
    let direct_in_macro_call = body
        .parent()
        .filter(|tree| tree.kind() == SyntaxKind::TOKEN_TREE)
        .and_then(|tree| tree.parent())
        .is_some_and(|owner| owner.kind() == SyntaxKind::MACRO_CALL);
    if !direct_in_macro_call {
        return false;
    }
    // Whatever follows the struct body must be another item or the end of the
    // tree; stray tokens make the whole input ambiguous.
    let mut next = body.next_sibling_or_token();
    while let Some(element) = next {
        match element.kind() {
            SyntaxKind::WHITESPACE | SyntaxKind::COMMENT | SyntaxKind::R_CURLY => {}
            SyntaxKind::IMPL_KW
            | SyntaxKind::STRUCT_KW
            | SyntaxKind::ENUM_KW
            | SyntaxKind::FN_KW
            | SyntaxKind::TRAIT_KW
            | SyntaxKind::UNSAFE_KW
            | SyntaxKind::USE_KW
            | SyntaxKind::MOD_KW
            | SyntaxKind::CONST_KW
            | SyntaxKind::STATIC_KW
            | SyntaxKind::TYPE_KW
            | SyntaxKind::PUB_KW
            | SyntaxKind::POUND => break,
            _ => return false,
        }
        next = element.next_sibling_or_token();
    }
    let mut angle_depth = 0usize;
    let mut previous = body.prev_sibling_or_token();
    while let Some(element) = previous {
        match element.kind() {
            SyntaxKind::STRUCT_KW => return true,
            SyntaxKind::R_ANGLE => angle_depth += 1,
            SyntaxKind::L_ANGLE => match angle_depth.checked_sub(1) {
                Some(depth) => angle_depth = depth,
                None => return false,
            },
            SyntaxKind::COMMA if angle_depth == 0 => return false,
            SyntaxKind::SEMICOLON
            | SyntaxKind::EQ
            | SyntaxKind::FN_KW
            | SyntaxKind::IMPL_KW
            | SyntaxKind::ENUM_KW
            | SyntaxKind::TRAIT_KW
            | SyntaxKind::FAT_ARROW => return false,
            SyntaxKind::TOKEN_TREE if element.as_node().is_some_and(is_brace_token_tree) => {
                return false;
            }
            _ => {}
        }
        previous = element.prev_sibling_or_token();
    }
    false
}

fn previous_significant_token(
    token: &ra_ap_syntax::SyntaxToken,
) -> Option<ra_ap_syntax::SyntaxToken> {
    let mut previous = token.prev_token();
    while let Some(candidate) = previous {
        if !matches!(
            candidate.kind(),
            SyntaxKind::WHITESPACE | SyntaxKind::COMMENT
        ) {
            return Some(candidate);
        }
        previous = candidate.prev_token();
    }
    None
}

/// A `(` that opens type syntax: a `fn`/`Fn*` parameter list, or a tuple type
/// where a type may start. A `(` after any other identifier is a call.
fn type_paren_group(open: &ra_ap_syntax::SyntaxToken) -> bool {
    let Some(previous) = previous_significant_token(open) else {
        return false;
    };
    match previous.kind() {
        SyntaxKind::FN_KW
        | SyntaxKind::PUB_KW
        | SyntaxKind::COLON
        | SyntaxKind::L_ANGLE
        | SyntaxKind::COMMA
        | SyntaxKind::AMP
        | SyntaxKind::STAR
        | SyntaxKind::L_PAREN
        | SyntaxKind::L_BRACK
        | SyntaxKind::PLUS
        | SyntaxKind::THIN_ARROW => true,
        SyntaxKind::IDENT => matches!(previous.text(), "Fn" | "FnMut" | "FnOnce"),
        _ => false,
    }
}

/// A `[` that is a slice/array type: any length after its `;` must be a
/// literal or a plain path, never an expression (`N + 1`, `cap()`).
fn literal_or_path_array_length(open: &ra_ap_syntax::SyntaxToken) -> bool {
    let Some(tree) = open.parent() else {
        return false;
    };
    let mut after_semicolon = false;
    // A slice/array type holds exactly one element type: a comma outside any
    // `<..>` (`[A, B]`) makes it an element list, which keeps its probe.
    let mut angle_depth = 0usize;
    let mut previous = None;
    // `[]` and `[;3]` hold no element type, and `[T;]` no length: not types.
    let mut element_parts = 0usize;
    let mut length_parts = 0usize;
    for element in tree.children_with_tokens() {
        let Some(token) = element.as_token() else {
            if after_semicolon {
                return false;
            }
            element_parts += 1;
            continue;
        };
        let kind = token.kind();
        if !matches!(
            kind,
            SyntaxKind::L_BRACK
                | SyntaxKind::R_BRACK
                | SyntaxKind::WHITESPACE
                | SyntaxKind::COMMENT
                | SyntaxKind::SEMICOLON
        ) {
            if after_semicolon {
                length_parts += 1;
            } else {
                element_parts += 1;
            }
        }
        match kind {
            SyntaxKind::L_ANGLE => angle_depth += 1,
            // `->` inside a bracketed fn type is `-` then `>`, not a close.
            SyntaxKind::R_ANGLE if previous != Some(SyntaxKind::MINUS) => {
                angle_depth = angle_depth.saturating_sub(1);
            }
            SyntaxKind::COMMA if angle_depth == 0 => return false,
            _ => {}
        }
        if !matches!(kind, SyntaxKind::WHITESPACE | SyntaxKind::COMMENT) {
            previous = Some(kind);
        }
        match token.kind() {
            SyntaxKind::SEMICOLON => after_semicolon = true,
            SyntaxKind::WHITESPACE | SyntaxKind::COMMENT | SyntaxKind::R_BRACK => {}
            SyntaxKind::IDENT
            | SyntaxKind::SELF_TYPE_KW
            | SyntaxKind::CRATE_KW
            | SyntaxKind::INT_NUMBER
            | SyntaxKind::COLON
            | SyntaxKind::COLON2
                if after_semicolon => {}
            _ if after_semicolon => return false,
            _ => {}
        }
    }
    element_parts > 0 && (!after_semicolon || length_parts > 0)
}

fn is_paren_token_tree(node: &SyntaxNode) -> bool {
    node.kind() == SyntaxKind::TOKEN_TREE
        && node
            .first_token()
            .is_some_and(|token| token.kind() == SyntaxKind::L_PAREN)
}

/// Whether a paren token tree is the parameter list of a `fn` item written
/// in a macro call: `fn name (..)` or `fn name<..> (..)` immediately before
/// it, so a fn-pointer type (`fn(..)`), a call or a tuple never qualifies
/// (#13983). The generic list may hold `Item = u8` and `Fn() -> u8` bounds;
/// it fails closed on `;`, `=>` or an unbalanced `<`.
fn macro_fn_param_header(params: &SyntaxNode) -> bool {
    let mut previous = previous_significant_sibling(params.prev_sibling_or_token());
    // Optional generic parameters between the name and the list.
    if previous
        .as_ref()
        .is_some_and(|e| e.kind() == SyntaxKind::R_ANGLE)
    {
        let mut depth = 0usize;
        let mut opened = false;
        while let Some(element) = previous {
            let before = previous_significant_sibling(element.prev_sibling_or_token());
            match element.kind() {
                // Inside a token tree `->` is `-` then `>`: not a close.
                SyntaxKind::R_ANGLE => match before.as_ref().map(|e| e.kind()) {
                    Some(SyntaxKind::MINUS) => {}
                    Some(SyntaxKind::EQ) => return false,
                    _ => depth += 1,
                },
                SyntaxKind::L_ANGLE => match depth.checked_sub(1) {
                    Some(0) => {
                        previous = before;
                        opened = true;
                        break;
                    }
                    Some(rest) => depth = rest,
                    None => return false,
                },
                SyntaxKind::SEMICOLON => return false,
                _ => {}
            }
            previous = before;
        }
        if !opened {
            return false;
        }
    }
    let Some(name) = previous.filter(|e| e.kind() == SyntaxKind::IDENT) else {
        return false;
    };
    previous_significant_sibling(name.prev_sibling_or_token())
        .is_some_and(|e| e.kind() == SyntaxKind::FN_KW)
}

/// The nearest sibling at or before `element` that is not trivia.
fn previous_significant_sibling(
    mut element: Option<ra_ap_syntax::SyntaxElement>,
) -> Option<ra_ap_syntax::SyntaxElement> {
    while let Some(candidate) = element {
        if !matches!(
            candidate.kind(),
            SyntaxKind::WHITESPACE | SyntaxKind::COMMENT
        ) {
            return Some(candidate);
        }
        element = candidate.prev_sibling_or_token();
    }
    None
}

/// Whether a token tree is a place where items are written inside a macro
/// call: the call's own token tree, or below it only `{ .. }` trees that are
/// each an `impl`/`trait`/`mod` body or the body of a nested macro call. Any other
/// enclosing group (a fn body, a struct literal, a call) fails closed.
fn macro_item_position(tree: &SyntaxNode) -> bool {
    // Bounded: real item nesting is shallow, and the walk must terminate.
    const MAX_DEPTH: usize = 8;
    let mut tree = tree.clone();
    for _ in 0..MAX_DEPTH {
        if tree.kind() != SyntaxKind::TOKEN_TREE {
            return false;
        }
        let Some(parent) = tree.parent() else {
            return false;
        };
        if parent.kind() == SyntaxKind::MACRO_CALL {
            return true;
        }
        if !is_brace_token_tree(&tree)
            || !(item_container_header(&tree) || nested_macro_body(&tree))
        {
            return false;
        }
        tree = parent;
    }
    false
}

/// `name! { .. }` (or `path::name! { .. }`) written inside another macro's
/// token tree.
fn nested_macro_body(body: &SyntaxNode) -> bool {
    let Some(bang) = previous_significant_sibling(body.prev_sibling_or_token())
        .filter(|e| e.kind() == SyntaxKind::BANG)
    else {
        return false;
    };
    previous_significant_sibling(bang.prev_sibling_or_token())
        .is_some_and(|e| e.kind() == SyntaxKind::IDENT)
}

/// Whether the tokens before a `{ .. }` tree, back to the previous item, are
/// an `impl`, `trait` or `mod` header. Fails closed on anything that can end or start
/// another construct first: `;`, a top-level `=`, `=>`, a brace group, `!`, or
/// a `fn`/`struct`/`enum` keyword.
fn item_container_header(body: &SyntaxNode) -> bool {
    let mut angle_depth = 0usize;
    let mut previous = previous_significant_sibling(body.prev_sibling_or_token());
    while let Some(element) = previous {
        let before = previous_significant_sibling(element.prev_sibling_or_token());
        match element.kind() {
            SyntaxKind::IMPL_KW | SyntaxKind::TRAIT_KW | SyntaxKind::MOD_KW if angle_depth == 0 => {
                return true;
            }
            SyntaxKind::R_ANGLE => match before.as_ref().map(|e| e.kind()) {
                Some(SyntaxKind::MINUS) => {}
                Some(SyntaxKind::EQ) => return false,
                _ => angle_depth += 1,
            },
            SyntaxKind::L_ANGLE => match angle_depth.checked_sub(1) {
                Some(depth) => angle_depth = depth,
                None => return false,
            },
            SyntaxKind::EQ if angle_depth == 0 => return false,
            SyntaxKind::SEMICOLON
            | SyntaxKind::BANG
            | SyntaxKind::FN_KW
            | SyntaxKind::STRUCT_KW
            | SyntaxKind::ENUM_KW
            | SyntaxKind::FAT_ARROW => return false,
            SyntaxKind::TOKEN_TREE if element.as_node().is_some_and(is_brace_token_tree) => {
                return false;
            }
            _ => {}
        }
        previous = before;
    }
    false
}

fn is_brace_token_tree(node: &SyntaxNode) -> bool {
    node.kind() == SyntaxKind::TOKEN_TREE
        && node
            .first_token()
            .is_some_and(|token| token.kind() == SyntaxKind::L_CURLY)
}

fn supported_declaration(node: &SyntaxNode) -> bool {
    // Where predicates (including lifetime and higher-ranked bounds) and
    // generic parameters are type syntax. Admission still requires every
    // nontrivia token of this exact changed line to fit its declaration owner;
    // shared runtime bodies and macro token trees cannot borrow its authority.
    if supported_bound_declaration(node) {
        return true;
    }
    if ast::Param::can_cast(node.kind()) || ast::SelfParam::can_cast(node.kind()) {
        return node
            .parent()
            .and_then(ast::ParamList::cast)
            .and_then(|list| list.syntax().parent())
            .is_some_and(|parent| ast::Fn::can_cast(parent.kind()));
    }
    supported_field_declaration(node)
}

/// A named struct or enum-variant field declaration, or a whole one-line
/// variant with named fields (`Bad { offset: usize },`). Type syntax, never a
/// construction (#8999). Union, tuple and macro contexts have separate
/// contracts; a real `RecordExprField` never matches. A discriminant, macro
/// syntax or any expression inside the node withholds this authority.
fn supported_field_declaration(node: &SyntaxNode) -> bool {
    let holds_executable = |node: &SyntaxNode| {
        node.descendants().any(|child| {
            ast::Expr::can_cast(child.kind()) || ast::MacroCall::can_cast(child.kind())
        })
    };
    if ast::Variant::can_cast(node.kind()) {
        return node
            .children()
            .any(|child| ast::RecordFieldList::can_cast(child.kind()))
            && !holds_executable(node);
    }
    if !ast::RecordField::can_cast(node.kind()) {
        return false;
    }
    let owned_by_declaration = node
        .parent()
        .and_then(ast::RecordFieldList::cast)
        .and_then(|list| list.syntax().parent())
        .is_some_and(|parent| {
            ast::Struct::can_cast(parent.kind()) || ast::Variant::can_cast(parent.kind())
        });
    owned_by_declaration && !holds_executable(node)
}

fn supported_type_bound(node: &SyntaxNode) -> bool {
    (ast::WhereClause::can_cast(node.kind())
        || ast::WherePred::can_cast(node.kind())
        || ast::TypeParam::can_cast(node.kind())
        || ast::LifetimeParam::can_cast(node.kind()))
        && !node.descendants().any(|child| {
            ast::Expr::can_cast(child.kind()) || ast::MacroCall::can_cast(child.kind())
        })
}

fn supported_bound_declaration(node: &SyntaxNode) -> bool {
    if supported_type_bound(node) {
        return true;
    }
    // An inline bound occupies only part of its item. The complete item may
    // own a changed line only when it contains no executable or macro syntax.
    // Function bodies and code sharing the item line cannot borrow this range.
    (ast::Struct::can_cast(node.kind())
        || ast::Impl::can_cast(node.kind())
        || ast::TypeAlias::can_cast(node.kind()))
        && node.descendants().any(|child| supported_type_bound(&child))
        && !node.descendants().any(|child| {
            ast::Expr::can_cast(child.kind()) || ast::MacroCall::can_cast(child.kind())
        })
}

/// Bound the line by parser-owned nontrivia tokens, excluding its trailing
/// separator. Comment text is preserved in the shape, but cannot extend its
/// containment range. Real code after a comment remains in range.
fn declaration_line_span(root: &SyntaxNode, line: Range<usize>) -> Option<Range<usize>> {
    LineTokens::new(root).declaration_span(line)
}

/// The tree's tokens in source order, built once so a whole-file change
/// (an unsaved buffer) finds each line's tokens by binary search instead of
/// re-walking the tree from the top for every line.
struct LineTokens {
    tokens: Vec<(usize, usize, SyntaxKind)>,
}

impl LineTokens {
    fn new(root: &SyntaxNode) -> Self {
        let tokens = root
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .map(|token| {
                let range = token.text_range();
                (
                    u32::from(range.start()) as usize,
                    u32::from(range.end()) as usize,
                    token.kind(),
                )
            })
            .collect();
        Self { tokens }
    }

    fn declaration_span(&self, line: Range<usize>) -> Option<Range<usize>> {
        let mut start = None;
        let mut end = None;
        // Tokens tile the source, so ends are sorted; skip those wholly
        // before the line.
        let first = self
            .tokens
            .partition_point(|(_, token_end, _)| *token_end <= line.start);
        for (token_start, token_end, kind) in self.tokens.iter().skip(first).copied() {
            if token_start >= line.end {
                break;
            }
            if matches!(kind, SyntaxKind::WHITESPACE | SyntaxKind::COMMENT) {
                continue;
            }
            // A multiline nontrivia token cannot be a complete declaration-only line.
            if token_start < line.start || token_end > line.end {
                return None;
            }
            if start.is_none() {
                start = Some(token_start);
            }
            if kind != SyntaxKind::COMMA {
                end = Some(token_end);
            }
        }
        let start = start?;
        let end = end?;
        Some(start..end)
    }
}

#[cfg(test)]
mod tests;
