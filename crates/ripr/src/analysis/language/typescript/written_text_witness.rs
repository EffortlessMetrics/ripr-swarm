//! RIPR-SPEC-0243, changed-line shapes: a changed piece of text that only one
//! line of the module can write (#21009).
//!
//! ```js
//! if (opts.path) {
//!   str += "; Path=" + opts.path; // changed to "; path="
//! }
//! ```
//!
//! `expect(serialize("a", "b", { path: "/x" })).toBe("a=b; Path=/x")` passes
//! on the old code, so the result held `; Path=`. No other text of the module
//! holds it and neither does the test outside its expected values, so the
//! changed line wrote it. After the edit nothing writes it, and the exact
//! assertion fails. The same holds the other way round when the test was
//! updated with the code and expects the new text: the old code never wrote
//! it. Where the line sits (branch, loop, `switch`) and how the
//! text reaches the result do not matter: the expected value shows both.
//!
//! An edited condition is read the same way through the text its arm writes
//! (`guarded_arm`).
//!
//! Fail-closed: the literal must be a piece of a written, declared or
//! returned value (never a comparison, a call argument or a key), the rest of
//! the line must be unchanged, and the literal's other version must not hold
//! the text in any letter case.

pub(super) mod guarded_arm;
pub(crate) mod one_side;

use super::returned_value_witness::strict_primitive_equality;
use super::*;
use oxc_ast::ast::{BinaryOperator, StringLiteral, TemplateElement};
use oxc_ast::ast_kind::AstKind;
use oxc_ast_visit::Visit;

/// Shorter text (`/`, `, `) is too likely to be written some other way.
const MIN_TEXT: usize = 3;

/// The index in `candidates` of the first test with an exact assertion that
/// can only pass on the version of the line that writes the text it expects.
pub(super) fn observer(
    owner: &TypeScriptOwner,
    edit: (usize, &str, &str),
    candidates: &[TypeScriptRelatedCandidate<'_>],
    source: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<usize> {
    let (line, old, new) = edit;
    let texts = changed_texts(owner, source, line, old, new)?;
    texts
        .iter()
        .find_map(|text| shown_by(text, owner, candidates, alias_map, workspace_root))
}

fn shown_by(
    text: &str,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<usize> {
    candidates.iter().position(|candidate| {
        let test = candidate.test;
        if !candidate.relation.uses_oracle()
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        {
            return false;
        }
        // The test must not hand the text in: it stands only in values its
        // assertions expect.
        let expected_mentions: usize = test
            .assertions
            .iter()
            .filter_map(|assertion| assertion.expected_value_or_variant.as_deref())
            .map(|expected| expected.matches(text).count())
            .sum();
        if expected_mentions == 0 || test.body_text.matches(text).count() > expected_mentions {
            return false;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        test.assertions.iter().any(|assertion| {
            assertion.oracle_kind == OracleKind::ExactValue
                && assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                && strict_primitive_equality(assertion)
                && assertion.mock_payload.is_none()
                && assertion.error_payload.is_none()
                && assertion
                    .expected_value_or_variant
                    .as_deref()
                    .is_some_and(|expected| expected.contains(text))
                && ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
                    .is_some()
        })
    })
}

/// The texts that exactly one version of the line can write: the old and the
/// new text of the one literal the edit changed, or the texts of an arm whose
/// condition the edit switched. Each only when nothing else of either version
/// of the module holds it.
pub(super) fn changed_texts(
    owner: &TypeScriptOwner,
    source: &str,
    line: usize,
    old: &str,
    new: &str,
) -> Option<Vec<String>> {
    let (start, current) = row(source, line)?;
    let old = old.trim();
    if current != new.trim() || current == old {
        return None;
    }
    let old = old.to_string();
    let name = owner.name.clone();
    let end = start + current.len();
    parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut texts = Texts::default();
        texts.visit_program(&parsed.program);
        let current = source.get(start..end)?;
        let mut changed = None;
        for piece in &texts.written {
            let (from, to) = (piece.start as usize, piece.end as usize);
            if from < start || to > end {
                continue;
            }
            let (before, after) = (&current[..from - start], &current[to - start..]);
            let Some(was) = old
                .strip_prefix(before)
                .and_then(|rest| rest.strip_suffix(after))
            else {
                continue;
            };
            // Quotes, escapes and `${` would end the literal or change how
            // the text reads.
            if was.contains(['"', '\'', '`', '\\', '$']) || changed.is_some() {
                return None;
            }
            changed = Some((*piece, was.to_string()));
        }
        let only_here = |text: &str, piece: oxc_span::Span, other_version: &str| {
            !other_version.to_lowercase().contains(&text.to_lowercase())
                && only_literal(&texts, source, text, piece)
        };
        let Some((piece, was)) = changed else {
            let line = guarded_arm::Line {
                source,
                start,
                end,
                old: &old,
            };
            let arms = guarded_arm::switched_arms(&parsed.program, &line, &name);
            let found: Vec<String> = texts
                .written
                .iter()
                .filter(|piece| {
                    arms.iter()
                        .any(|arm| arm.start <= piece.start && piece.end <= arm.end)
                })
                .filter_map(|piece| {
                    let text = source.get(piece.start as usize..piece.end as usize)?;
                    only_here(text, *piece, &old).then(|| text.to_string())
                })
                .collect();
            return (!found.is_empty()).then_some(found);
        };
        let now = source.get(piece.start as usize..piece.end as usize)?;
        if now.contains('\\') {
            return None;
        }
        let found: Vec<String> = [(was.as_str(), now), (now, was.as_str())]
            .into_iter()
            .filter(|(text, other)| only_here(text, piece, other))
            .map(|(text, _)| text.to_string())
            .collect();
        (!found.is_empty()).then_some(found)
    })
    .ok()
    .flatten()
}

/// The trimmed text of a line of the module, and where it starts.
fn row(source: &str, line: usize) -> Option<(usize, &str)> {
    let start = match line.checked_sub(1)? {
        0 => 0,
        before => source.match_indices('\n').nth(before - 1)?.0 + 1,
    };
    let current = source.get(start..)?.lines().next()?;
    let indent = current.len() - current.trim_start().len();
    Some((start + indent, current.trim()))
}

/// Whether `piece` holds `text` and no other literal of the module does.
/// Whatever holds it in another letter case could still write it, so the
/// search ignores case.
fn only_literal(texts: &Texts, source: &str, text: &str, piece: oxc_span::Span) -> bool {
    let text = text.to_lowercase();
    text.trim().chars().count() >= MIN_TEXT
        && !text.contains('\\')
        && texts
            .all
            .iter()
            .filter(|other| **other != piece)
            .all(|other| {
                source
                    .get(other.start as usize..other.end as usize)
                    .is_some_and(|held| !held.to_lowercase().contains(&text))
            })
}

/// The text between the quotes of every string literal, and of every chunk
/// of a template literal.
#[derive(Default)]
struct Texts {
    all: Vec<oxc_span::Span>,
    /// The ones that are a piece of a written, declared or returned value.
    written: Vec<oxc_span::Span>,
}

impl Texts {
    fn write(&mut self, value: &Expression<'_>) {
        match value {
            Expression::StringLiteral(literal) => self.written.push(inside_quotes(literal)),
            Expression::TemplateLiteral(template) => {
                self.written
                    .extend(template.quasis.iter().map(|quasi| quasi.span));
                for part in &template.expressions {
                    self.write(part);
                }
            }
            Expression::ParenthesizedExpression(inner) => self.write(&inner.expression),
            Expression::TSAsExpression(inner) => self.write(&inner.expression),
            Expression::BinaryExpression(binary) if binary.operator == BinaryOperator::Addition => {
                self.write(&binary.left);
                self.write(&binary.right);
            }
            Expression::ConditionalExpression(choice) => {
                self.write(&choice.consequent);
                self.write(&choice.alternate);
            }
            Expression::LogicalExpression(logical) => {
                self.write(&logical.left);
                self.write(&logical.right);
            }
            _ => {}
        }
    }
}

fn inside_quotes(literal: &StringLiteral<'_>) -> oxc_span::Span {
    oxc_span::Span::new(literal.span.start + 1, literal.span.end - 1)
}

impl<'a> Visit<'a> for Texts {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        use oxc_ast::ast::AssignmentOperator;
        match kind {
            AstKind::AssignmentExpression(assign)
                if matches!(
                    assign.operator,
                    AssignmentOperator::Assign | AssignmentOperator::Addition
                ) =>
            {
                self.write(&assign.right);
            }
            AstKind::VariableDeclarator(declarator) => {
                if let Some(init) = &declarator.init {
                    self.write(init);
                }
            }
            AstKind::ReturnStatement(statement) => {
                if let Some(value) = &statement.argument {
                    self.write(value);
                }
            }
            _ => {}
        }
    }

    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        self.all.push(inside_quotes(literal));
    }

    fn visit_template_element(&mut self, quasi: &TemplateElement<'a>) {
        self.all.push(quasi.span);
    }

    fn visit_jsx_text(&mut self, text: &oxc_ast::ast::JSXText<'a>) {
        self.all.push(text.span);
    }
}
