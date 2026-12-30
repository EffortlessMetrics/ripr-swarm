//! Parser-owned regex and JSX spans for the shared literal masker (#9936).

use super::parse::{is_worker_unavailable, parse_on_worker};
use super::{GetSpan, Parser, SourceType};
use oxc_ast::ast::{
    JSXAttributeItem, JSXAttributeValue, JSXClosingElement, JSXElement, JSXFragment,
    JSXOpeningElement, JSXText, RegExpLiteral,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::Span;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub(super) struct Prepared {
    pub(super) code: String,
    pub(super) operand_ends: BTreeSet<usize>,
    pub(super) regex_known: bool,
}

#[derive(PartialEq, Eq, Debug)]
struct Plan {
    blank: Vec<bool>,
    rendered_children: Vec<(Span, Span)>,
    operand_ends: BTreeSet<usize>,
}

impl Plan {
    fn set(&mut self, span: Span, blank: bool) {
        if let Some(bytes) = self.blank.get_mut(span.start as usize..span.end as usize) {
            bytes.fill(blank);
        }
    }

    fn finish_operand(&mut self, span: Span) {
        if span.end > span.start {
            self.operand_ends.insert(span.end as usize - 1);
        }
    }
}

impl<'a> Visit<'a> for Plan {
    fn visit_reg_exp_literal(&mut self, node: &RegExpLiteral<'a>) {
        let close = node.span.start + 1 + node.regex.pattern.text.len() as u32;
        self.set(Span::new(node.span.start + 1, close), true);
        // The closing slash is blanked too so the division-only lexer cannot
        // read it with a following `*` or `/` as a comment start.
        self.set(Span::new(close, node.span.end), true);
        self.finish_operand(node.span);
    }

    fn visit_jsx_element(&mut self, node: &JSXElement<'a>) {
        self.finish_operand(node.span);
        walk::walk_jsx_element(self, node);
    }

    fn visit_jsx_opening_element(&mut self, node: &JSXOpeningElement<'a>) {
        self.set(node.span, true);
        self.set(node.name.span(), false);
        for attribute in &node.attributes {
            match attribute {
                JSXAttributeItem::Attribute(attribute) => {
                    if let Some(value) = &attribute.value
                        && !matches!(value, JSXAttributeValue::StringLiteral(_))
                    {
                        self.set(value.span(), false);
                    }
                }
                JSXAttributeItem::SpreadAttribute(attribute) => self.set(attribute.span, false),
            }
        }
        // Restore executable containers before walking them: nested JSX and
        // regex masks must override the enclosing attribute's restoration.
        walk::walk_jsx_opening_element(self, node);
    }

    fn visit_jsx_closing_element(&mut self, node: &JSXClosingElement<'a>) {
        self.set(node.span, true);
        self.set(node.name.span(), false);
    }

    fn visit_jsx_fragment(&mut self, node: &JSXFragment<'a>) {
        self.set(node.opening_fragment.span, true);
        self.set(node.closing_fragment.span, true);
        self.finish_operand(node.span);
        walk::walk_jsx_fragment(self, node);
    }

    fn visit_jsx_text(&mut self, node: &JSXText<'a>) {
        self.set(node.span, true);
    }
}

/// One parse of `prefix + text + suffix`. `Err(())` means the worker thread
/// could not run, an environment failure that must not be remembered as the
/// text's answer; `Ok(None)` is the deterministic "no plan" (syntax error,
/// nesting refusal or a worker panic).
fn parse_plan(
    text: &str,
    source_type: SourceType,
    prefix: &str,
    suffix: &str,
) -> Result<Option<Plan>, ()> {
    #[cfg(test)]
    PLAN_PARSES.with(|count| count.set(count.get() + 1));
    let source = format!("{prefix}{text}{suffix}");
    // Parse on the large-stack worker behind the nesting budget: this scan
    // runs on the analysis thread, where a deep JSX or template tree
    // overflowed the stack (hostile-input hardening). A refused or failed
    // parse leaves the text unmodeled, like a syntax error.
    let file = Path::new(if source_type.is_jsx() {
        "literal_mask.tsx"
    } else {
        "literal_mask.ts"
    });
    let (start, text_len) = (prefix.len(), text.len());
    match parse_on_worker(file, &source, move |_, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type).parse();
        if !parsed.errors.is_empty() {
            return None;
        }
        let mut plan = Plan {
            blank: vec![false; source.len()],
            rendered_children: Vec::new(),
            operand_ends: BTreeSet::new(),
        };
        plan.visit_program(&parsed.program);
        let end = start + text_len;
        Some(Plan {
            blank: plan.blank[start..end].to_vec(),
            rendered_children: if source_type.is_jsx() && start == 0 {
                super::jsx_render::rendered_child_calls(&parsed.program)
            } else {
                Vec::new()
            },
            operand_ends: plan
                .operand_ends
                .range(start..end)
                .map(|at| at - start)
                .collect(),
        })
    }) {
        Ok(plan) => Ok(plan),
        Err(reason) if is_worker_unavailable(&reason) => Err(()),
        Err(_) => Ok(None),
    }
}

fn plan_for_uncached(text: &str, source_type: Option<SourceType>) -> Result<Option<Plan>, ()> {
    for (prefix, suffix) in [
        ("", ""),
        ("async function* __ripr_mask_body__() {\n", "\n}"),
        ("class __RiprMaskOwner__ {\n", "\n}"),
    ] {
        if let Some(source_type) = source_type {
            if let Some(plan) = parse_plan(text, source_type, prefix, suffix)? {
                return Ok(Some(plan));
            }
        } else {
            match (
                parse_plan(text, SourceType::ts(), prefix, suffix)?,
                parse_plan(text, SourceType::tsx(), prefix, suffix)?,
            ) {
                (Some(ts), Some(tsx)) => return Ok((ts == tsx).then_some(ts)),
                (Some(plan), None) | (None, Some(plan)) => return Ok(Some(plan)),
                (None, None) => {}
            }
        }
    }
    Ok(None)
}

/// Estimated bytes the memo may hold before it is dropped whole: each entry is
/// charged its key text, its `blank` vector (one byte per source byte), its
/// operand ends, child spans and a fixed per-entry overhead. Even many
/// tiny texts cannot grow it past the budget.
const PLAN_MEMO_TEXT_BUDGET: usize = 16 * 1024 * 1024;

/// Fixed bytes charged per memo entry (String, vectors, set, `Arc` and hash slot).
const PLAN_MEMO_ENTRY_OVERHEAD: usize = 184;

/// Memoized plans of one source type, keyed by exact text.
type PlansByText = HashMap<String, Arc<Option<Plan>>>;

#[derive(Default)]
struct PlanMemo {
    by_source_type: Vec<(Option<SourceType>, PlansByText)>,
    charged_bytes: usize,
}

static PLAN_MEMO: Mutex<Option<PlanMemo>> = Mutex::new(None);

#[cfg(test)]
thread_local! {
    /// Parses actually run by [`parse_plan`] on this thread (scan counter).
    static PLAN_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The literal-mask plan of `text`, memoized by exact text and source type.
/// The plan is a pure function of both, and one test body is masked once per
/// owner, import and gate (24 call sites), so a large TypeScript diff
/// re-parsed identical bodies tens of thousands of times, each on a fresh
/// 256 MiB-stack worker thread.
fn plan_for(text: &str, source_type: Option<SourceType>) -> Option<Arc<Option<Plan>>> {
    if let Ok(guard) = PLAN_MEMO.lock()
        && let Some(memo) = guard.as_ref()
        && let Some((_, texts)) = memo
            .by_source_type
            .iter()
            .find(|(kind, _)| *kind == source_type)
        && let Some(hit) = texts.get(text)
    {
        return Some(Arc::clone(hit));
    }
    let plan = Arc::new(plan_for_uncached(text, source_type).ok()?);
    if text.len() <= PLAN_MEMO_TEXT_BUDGET / 16
        && let Ok(mut guard) = PLAN_MEMO.lock()
    {
        let charge = 2 * text.len()
            + plan.as_ref().as_ref().map_or(0, |plan| {
                plan.operand_ends.len() * std::mem::size_of::<usize>()
                    + plan.rendered_children.capacity() * std::mem::size_of::<(Span, Span)>()
            })
            + PLAN_MEMO_ENTRY_OVERHEAD;
        let memo = guard.get_or_insert_with(PlanMemo::default);
        if memo.charged_bytes + charge > PLAN_MEMO_TEXT_BUDGET {
            *memo = PlanMemo::default();
        }
        memo.charged_bytes += charge;
        let position = memo
            .by_source_type
            .iter()
            .position(|(kind, _)| *kind == source_type)
            .unwrap_or_else(|| {
                memo.by_source_type.push((source_type, HashMap::new()));
                memo.by_source_type.len() - 1
            });
        memo.by_source_type[position]
            .1
            .insert(text.to_string(), Arc::clone(&plan));
    }
    Some(plan)
}

pub(super) fn has_rendered_child_call(
    text: &str,
    source_type: SourceType,
    name: &str,
    helpers: &[String],
) -> bool {
    !helpers.is_empty()
        && text.contains("</")
        && text.contains(name)
        && plan_for(text, Some(source_type))
            .as_deref()
            .and_then(Option::as_ref)
            .is_some_and(|plan| {
                plan.rendered_children.iter().any(|(wrapper, child)| {
                    child.source_text(text) == name
                        && helpers
                            .iter()
                            .any(|helper| helper == wrapper.source_text(text))
                })
            })
}

pub(super) fn prepare(text: &str, source_type: Option<SourceType>) -> Prepared {
    let plan =
        (text.contains('`') || text.contains("</") || text.contains("/>") || text.contains("<>"))
            .then(|| plan_for(text, source_type))
            .flatten();
    let Some(plan) = plan.as_deref().and_then(Option::as_ref) else {
        return Prepared {
            code: text.to_string(),
            operand_ends: BTreeSet::new(),
            regex_known: false,
        };
    };
    let mut prepared = Prepared {
        code: String::with_capacity(text.len()),
        operand_ends: BTreeSet::new(),
        regex_known: true,
    };
    for (at, c) in text.char_indices() {
        if plan.operand_ends.contains(&at) {
            prepared.operand_ends.insert(prepared.code.len());
        }
        // A no-break space in JSX text is text, not a space of the code.
        prepared
            .code
            .push(if plan.blank[at] && !c.is_ascii_whitespace() {
                ' '
            } else {
                c
            });
    }
    prepared
}

#[cfg(test)]
#[path = "literal_mask_tests.rs"]
mod tests;
