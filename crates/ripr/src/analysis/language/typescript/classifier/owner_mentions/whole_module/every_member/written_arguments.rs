//! The values of the names in an argument (`const input = 5; lib[key](input)`),
//! as far as the file writes them down.

use std::collections::{BTreeMap, BTreeSet};

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;

use super::{Callable, MOST_TEXTS, bound, callable, declared_by, member, plain};

/// How often a value may name another one.
const MOST_NAMES: usize = 4;

/// What a file says about its names.
#[derive(Default)]
pub(super) struct Written {
    /// How often the file binds each name, at any depth.
    bound: BTreeMap<String, usize>,
    /// The texts a name may hold: of a `const`, or of a loop over a written list.
    values: BTreeMap<String, Vec<Text>>,
}

/// A text of the file, with the names it reads.
#[derive(Clone)]
struct Text {
    text: String,
    names: Vec<Name>,
}

/// Where a text reads a name, counted from its start.
#[derive(Clone)]
struct Name {
    name: String,
    at: usize,
    /// `{ input }` is both the key and the value.
    is_key: bool,
}

impl Written {
    pub(super) fn read(program: &Program<'_>, source: &str) -> Self {
        let mut names = Names {
            source,
            written: Self::default(),
        };
        names.visit_program(program);
        names.written
    }

    /// The texts of `argument` with every name in it replaced by what it
    /// holds, by `given` first. None when a name of this file is not read. A
    /// name the file does not bind is a global and stays.
    pub(super) fn texts(
        &self,
        argument: &Argument<'_>,
        source: &str,
        given: &BTreeMap<String, Vec<String>>,
    ) -> Vec<String> {
        let mut reads = Reads::default();
        reads.visit_argument(argument);
        reads
            .text(argument, source)
            .map(|text| self.filled(&text, given, 0))
            .unwrap_or_default()
    }

    fn filled(
        &self,
        text: &Text,
        given: &BTreeMap<String, Vec<String>>,
        depth: usize,
    ) -> Vec<String> {
        let mut texts = vec![text.text.clone()];
        // From the last to the first, so that the places before stay right.
        for name in text.names.iter().rev() {
            let values = match given.get(&name.name) {
                Some(values) => values.clone(),
                None => match self.bound.get(&name.name) {
                    None => continue,
                    Some(1) if depth < MOST_NAMES => self
                        .values
                        .get(&name.name)
                        .into_iter()
                        .flatten()
                        .flat_map(|value| self.filled(value, given, depth + 1))
                        .collect(),
                    Some(_) => return Vec::new(),
                },
            };
            let end = name.at.saturating_add(name.name.len());
            texts = texts
                .iter()
                .filter_map(|text| Some((text.get(..name.at)?, text.get(end..)?)))
                .flat_map(|(before, after)| {
                    values.iter().map(move |value| {
                        if name.is_key {
                            format!("{before}{}: ({value}){after}", name.name)
                        } else if before.is_empty() && after.is_empty() {
                            value.clone()
                        } else {
                            format!("{before}({value}){after}")
                        }
                    })
                })
                .take(MOST_TEXTS)
                .collect();
        }
        texts
    }
}

/// The names that an expression reads and does not bind itself.
#[derive(Default)]
struct Reads {
    names: Vec<(String, u32, bool)>,
    bound: BTreeSet<String>,
}

impl Reads {
    fn text(self, whole: &impl GetSpan, source: &str) -> Option<Text> {
        let span = whole.span();
        let text = source.get(span.start as usize..span.end as usize)?;
        let mut names: Vec<Name> = self
            .names
            .into_iter()
            .filter(|(name, _, _)| !self.bound.contains(name))
            .map(|(name, at, is_key)| Name {
                name,
                at: at.saturating_sub(span.start) as usize,
                is_key,
            })
            .collect();
        names.sort_unstable_by_key(|name| name.at);
        Some(Text {
            text: text.to_string(),
            names,
        })
    }
}

impl<'a> Visit<'a> for Reads {
    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if property.shorthand
            && let Expression::Identifier(name) = &property.value
        {
            let name = (name.name.to_string(), name.span.start, true);
            self.names.push(name);
            return;
        }
        walk::walk_object_property(self, property);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        let name = (name.name.to_string(), name.span.start, false);
        self.names.push(name);
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.bound.insert(name.name.to_string());
    }

    // `x as Input` reads no value.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}

struct Names<'s> {
    source: &'s str,
    written: Written,
}

impl Names<'_> {
    fn holds<'a>(&mut self, pattern: &BindingPattern<'a>, value: &Expression<'a>) {
        let mut reads = Reads::default();
        reads.visit_expression(value);
        if let (Some(name), Some(text)) = (bound(pattern), reads.text(value, self.source)) {
            let values = self.written.values.entry(name.to_string()).or_default();
            values.push(text);
        }
    }

    /// `it.each([0, 5])("..", (input) => ..)`, and `[[0, false], [5, true]]`
    fn holds_rows(&mut self, function: &Callable<'_, '_>, rows: &Expression<'_>) {
        let parameters = &function.parameters.items;
        let Expression::ArrayExpression(list) = plain(rows) else {
            return;
        };
        for row in &list.elements {
            let Some(row) = row.as_expression() else {
                continue;
            };
            if let Expression::ArrayExpression(cells) = plain(row) {
                for (one, cell) in parameters.iter().zip(&cells.elements) {
                    if let Some(cell) = cell.as_expression() {
                        self.holds(&one.pattern, cell);
                    }
                }
            } else if let Some(one) = parameters.first() {
                self.holds(&one.pattern, row);
            }
        }
    }

    /// `for (const input of [0, 5])`
    fn holds_each<'a>(&mut self, pattern: &BindingPattern<'a>, list: &Expression<'a>) {
        let Expression::ArrayExpression(list) = plain(list) else {
            return;
        };
        let items: Option<Vec<_>> = list
            .elements
            .iter()
            .map(ArrayExpressionElement::as_expression)
            .collect();
        for item in items.into_iter().flatten() {
            self.holds(pattern, item);
        }
    }
}

impl<'a> Visit<'a> for Names<'_> {
    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        let times = self.written.bound.entry(name.name.to_string()).or_default();
        *times = times.saturating_add(1);
    }

    fn visit_variable_declaration(&mut self, declared: &VariableDeclaration<'a>) {
        if declared.kind.is_const() {
            for one in &declared.declarations {
                if let Some(init) = &one.init {
                    self.holds(&one.id, init);
                }
            }
        }
        walk::walk_variable_declaration(self, declared);
    }

    fn visit_for_of_statement(&mut self, each: &ForOfStatement<'a>) {
        if let Some(pattern) = declared_by(&each.left) {
            self.holds_each(pattern, &each.right);
        }
        walk::walk_for_of_statement(self, each);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::CallExpression(table) = plain(&call.callee)
            && let Some((_, "each")) = member(&table.callee)
            && let Some(rows) = table.arguments.first().and_then(Argument::as_expression)
            && let Some(function) = call
                .arguments
                .get(1)
                .and_then(Argument::as_expression)
                .and_then(callable)
        {
            self.holds_rows(&function, rows);
        }
        walk::walk_call_expression(self, call);
    }
}
