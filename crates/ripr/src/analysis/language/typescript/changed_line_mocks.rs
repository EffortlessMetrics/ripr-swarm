//! Whether a mocked module can bear on one changed line (#21731,
//! RIPR-SPEC-0243 "Static limits").
//!
//! [`super::offpath_mocks`] keeps the mock of every module on the owner's
//! path. That is a fact about the owner, not about the edit: a hook that takes
//! an id from a mocked `generateId` and returns `{ id, l: on ? 'yes' : 'no' }`
//! runs its own ternary for real, and the mock stands in for nothing the edit
//! changed. This module reads the owner's file and drops the `mocked_module`
//! limit for such a line.
//!
//! It fails closed: the limit stays unless every step below is read.
//!
//! 1. The import specifiers that can bring the mocked module into the file
//!    come from the import graph ([`super::offpath_mocks::mock_carriers`]).
//! 2. A name is *carried* when it can hold something from such an import: the
//!    imported local, a local, function or class whose code names a carried
//!    name, anything passed to a call beside one, and the parameters of a
//!    function or component this file hands one to
//!    (`kinds.map(normalize).filter(isRemote)`). Names compare by text over
//!    the whole file, so shadowing only adds names.
//! 3. The changed expression and its old text name nothing carried. Its value
//!    then goes only to the owner's result: through operators and calls that
//!    name nothing carried, beside carried siblings of an object, array or JSX
//!    element, or into a local all of whose uses do the same. A value that is
//!    dropped, stored on a member or passed to a statement-level call is not
//!    followed.
//! 4. No branch on a carried value can skip the changed line or leave the
//!    owner early.

use super::*;
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use std::collections::BTreeSet;
use std::path::Path;

/// `true` when the edit from `old_line` to `new_line` at 1-based `line` of
/// `source` is shown to depend on none of the modules `carriers` imports.
pub(crate) fn changed_line_is_free_of_mocks(
    file: &Path,
    source: &str,
    line: usize,
    old_line: &str,
    new_line: &str,
    carriers: &[String],
) -> bool {
    let Some(edit) = Edit::locate(source, line, old_line, new_line) else {
        return false;
    };
    // One reading serves every changed line of the file in this run.
    super::related_tests::run_cached_mock_reader(file, source, carriers, || {
        read_file(file, source, carriers).map(std::rc::Rc::new)
    })
    .is_some_and(|reader| reader.edit_is_free(&edit))
}

fn read_file(file: &Path, source: &str, carriers: &[String]) -> Option<Reader> {
    let carriers = carriers.to_vec();
    parse_on_worker(file, source, move |file, source, allocator: &Allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut tree = Tree::default();
        tree.visit_program(&parsed.program);
        Some(Reader::new(tree, &carriers))
    })
    .ok()
    .flatten()
}

/// The changed text of one line: where it sits in the new file, and what it
/// replaced.
struct Edit {
    span: Span,
    old_names: Vec<String>,
}

impl Edit {
    fn locate(source: &str, line: usize, old_line: &str, new_line: &str) -> Option<Self> {
        let start: usize = source
            .split_inclusive('\n')
            .take(line.checked_sub(1)?)
            .map(str::len)
            .sum();
        let text = source.get(start..)?.lines().next()?;
        if text.trim() != new_line.trim() {
            return None;
        }
        let indent = text.len() - text.trim_start().len();
        let (new, old) = (new_line.trim(), old_line.trim());
        let shared = |pairs: &mut dyn Iterator<Item = (char, char)>| -> usize {
            pairs
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a.len_utf8())
                .sum()
        };
        let mut from = shared(&mut new.chars().zip(old.chars()));
        if from == new.len() && from == old.len() {
            return None;
        }
        let tail = shared(&mut new[from..].chars().rev().zip(old[from..].chars().rev()));
        let (mut new_to, mut old_to) = (new.len() - tail, old.len() - tail);
        // Whole words: `price` to `prices` changes a name, not one letter.
        let word = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
        while let Some(ch) = new[..from].chars().next_back().filter(|ch| word(*ch)) {
            from -= ch.len_utf8();
        }
        while let Some(ch) = new[new_to..].chars().next().filter(|ch| word(*ch)) {
            new_to += ch.len_utf8();
            old_to += ch.len_utf8();
        }
        let old_names = old[from..old_to]
            .split(|ch| !word(ch))
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect();
        // A pure deletion has no new text; read the two sides of the gap.
        if new[from..new_to].trim().is_empty() {
            from -= new[..from].chars().next_back()?.len_utf8();
            new_to += new[new_to..].chars().next()?.len_utf8();
        }
        let base = start + indent;
        Some(Self {
            span: Span::new(
                u32::try_from(base + from).ok()?,
                u32::try_from(base + new_to).ok()?,
            ),
            old_names,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Shape {
    /// A read or write of a name, or `this`.
    Name(String),
    /// A declaration of a name.
    Binding(String),
    /// `require(..)`, `import(..)`: brings in a module outside the imports.
    Loader,
    /// One `import .. from "source"` declaration.
    Import(String),
    /// An object, array or JSX element, whose parts do not change each other, or
    /// brackets or a type around one value.
    Aggregate,
    /// `...value` inside an aggregate, which can overwrite its parts.
    Spread,
    /// A JSX opening tag, with the span of its name.
    Tag(Span),
    /// An operator, call argument list or any other expression or part.
    Expression,
    /// A call or `new`, with the span of its callee.
    Call(Span),
    /// A function: the span of its own name, and whether it is an arrow whose
    /// body is one expression.
    Function(Option<Span>, bool),
    /// A class: the span of its own name.
    Class(Option<Span>),
    ClassMember,
    /// `id = init`, declared or assigned: the spans of both sides, and
    /// whether the target is made of plain names.
    Store {
        target: Span,
        value: Option<Span>,
        plain: bool,
    },
    /// `if`, a loop, `switch`: the spans that choose what runs.
    Branch(Vec<Span>),
    Try,
    /// `return`, `throw`, `break`, `continue`.
    Exit,
    /// The one expression an arrow function returns without `return`.
    ArrowValue,
    /// A block or another statement that only holds others.
    Container,
    /// A statement that drops its value.
    Discard,
}

struct Node {
    shape: Shape,
    span: Span,
    parent: Option<usize>,
}

#[derive(Default)]
struct Tree {
    nodes: Vec<Node>,
    open: Vec<usize>,
}

impl<'a> Visit<'a> for Tree {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        self.open.push(self.nodes.len());
        let parent = self.open.len().checked_sub(2).map(|at| self.open[at]);
        // An arrow's bare expression body is parsed as a function body that
        // holds one expression statement.
        let arrow_value = matches!(kind, AstKind::ExpressionStatement(_))
            && parent
                .and_then(|body| self.nodes[body].parent)
                .is_some_and(|arrow| matches!(self.nodes[arrow].shape, Shape::Function(_, true)));
        self.nodes.push(Node {
            shape: if arrow_value {
                Shape::ArrowValue
            } else {
                shape_of(kind)
            },
            span: kind.span(),
            parent,
        });
    }

    fn leave_node(&mut self, _kind: AstKind<'a>) {
        self.open.pop();
    }
}

fn shape_of(kind: AstKind<'_>) -> Shape {
    let store = |target: Span, value: Option<Span>, plain: bool| Shape::Store {
        target,
        value,
        plain,
    };
    match kind {
        AstKind::IdentifierReference(name) => Shape::Name(name.name.to_string()),
        AstKind::ThisExpression(_) | AstKind::Super(_) => Shape::Name("this".to_string()),
        AstKind::BindingIdentifier(name) => Shape::Binding(name.name.to_string()),
        AstKind::ImportExpression(_) => Shape::Loader,
        AstKind::ImportDeclaration(import) => Shape::Import(import.source.value.to_string()),
        AstKind::ObjectExpression(_)
        | AstKind::ArrayExpression(_)
        | AstKind::JSXElement(_)
        | AstKind::JSXFragment(_)
        // Passes the one value it holds through unchanged.
        | AstKind::ParenthesizedExpression(_)
        | AstKind::TSAsExpression(_)
        | AstKind::TSSatisfiesExpression(_) => Shape::Aggregate,
        AstKind::SpreadElement(_) | AstKind::JSXSpreadAttribute(_) | AstKind::JSXSpreadChild(_) => {
            Shape::Spread
        }
        AstKind::JSXOpeningElement(tag) => Shape::Tag(tag.name.span()),
        AstKind::CallExpression(call) => {
            if matches!(&call.callee, oxc_ast::ast::Expression::Identifier(name) if name.name == "require")
            {
                Shape::Loader
            } else {
                Shape::Call(call.callee.span())
            }
        }
        AstKind::NewExpression(call) => Shape::Call(call.callee.span()),
        AstKind::TaggedTemplateExpression(call) => Shape::Call(call.tag.span()),
        AstKind::Function(function) => {
            Shape::Function(function.id.as_ref().map(|id| id.span), false)
        }
        AstKind::ArrowFunctionExpression(arrow) => Shape::Function(None, arrow.expression),
        AstKind::Class(class) => Shape::Class(class.id.as_ref().map(|id| id.span)),
        AstKind::MethodDefinition(_)
        | AstKind::PropertyDefinition(_)
        | AstKind::AccessorProperty(_)
        | AstKind::StaticBlock(_) => Shape::ClassMember,
        AstKind::VariableDeclarator(declarator) => store(
            declarator.id.span(),
            declarator.init.as_ref().map(GetSpan::span),
            true,
        ),
        AstKind::AssignmentExpression(assignment) => store(
            assignment.left.span(),
            Some(assignment.right.span()),
            matches!(
                assignment.left,
                oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(_)
            ),
        ),
        AstKind::TSImportEqualsDeclaration(import) => {
            store(import.id.span, Some(import.module_reference.span()), true)
        }
        AstKind::TSExternalModuleReference(_) => Shape::Loader,
        AstKind::UpdateExpression(update) => store(update.argument.span(), None, false),
        AstKind::IfStatement(branch) => Shape::Branch(vec![branch.test.span()]),
        AstKind::WhileStatement(branch) => Shape::Branch(vec![branch.test.span()]),
        AstKind::DoWhileStatement(branch) => Shape::Branch(vec![branch.test.span()]),
        AstKind::ForStatement(branch) => Shape::Branch(
            [
                branch.init.as_ref().map(GetSpan::span),
                branch.test.as_ref().map(GetSpan::span),
                branch.update.as_ref().map(GetSpan::span),
            ]
            .into_iter()
            .flatten()
            .collect(),
        ),
        AstKind::ForOfStatement(branch) => {
            Shape::Branch(vec![branch.left.span(), branch.right.span()])
        }
        AstKind::ForInStatement(branch) => {
            Shape::Branch(vec![branch.left.span(), branch.right.span()])
        }
        AstKind::SwitchStatement(branch) => Shape::Branch(
            std::iter::once(branch.discriminant.span())
                .chain(
                    branch
                        .cases
                        .iter()
                        .filter_map(|case| case.test.as_ref().map(GetSpan::span)),
                )
                .collect(),
        ),
        AstKind::TryStatement(_) => Shape::Try,
        AstKind::ReturnStatement(_)
        | AstKind::ThrowStatement(_)
        | AstKind::BreakStatement(_)
        | AstKind::ContinueStatement(_) => Shape::Exit,
        AstKind::ExpressionStatement(_) => Shape::Discard,
        AstKind::Program(_)
        | AstKind::BlockStatement(_)
        | AstKind::FunctionBody(_)
        | AstKind::SwitchCase(_)
        | AstKind::CatchClause(_)
        | AstKind::LabeledStatement(_)
        | AstKind::VariableDeclaration(_)
        | AstKind::ClassBody(_)
        | AstKind::ExportNamedDeclaration(_)
        | AstKind::ExportDefaultDeclaration(_) => Shape::Container,
        _ => Shape::Expression,
    }
}

fn holds(outer: Span, inner: Span) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

pub(super) struct Reader {
    nodes: Vec<Node>,
    /// The nodes in the order they start in.
    by_start: Vec<usize>,
    /// The names this file declares other than by an import.
    local: BTreeSet<String>,
    carried: BTreeSet<String>,
}

impl Reader {
    fn new(tree: Tree, carriers: &[String]) -> Self {
        let mut by_start: Vec<usize> = (0..tree.nodes.len()).collect();
        by_start.sort_by_key(|at| tree.nodes[*at].span.start);
        let mut reader = Self {
            nodes: tree.nodes,
            by_start,
            local: BTreeSet::new(),
            carried: BTreeSet::new(),
        };
        reader.local = reader.declared_here();
        let imports: Vec<Span> = reader
            .nodes
            .iter()
            .filter(
                |node| matches!(&node.shape, Shape::Import(source) if carriers.contains(source)),
            )
            .map(|node| node.span)
            .collect();
        for import in imports {
            reader.carry(import);
        }
        // Each round adds at least one name of a finite set, or stops.
        loop {
            let before = reader.carried.len();
            reader.spread_once();
            if reader.carried.len() == before {
                return reader;
            }
        }
    }

    /// Marks every name the file itself binds inside `span`.
    fn carry(&mut self, span: Span) {
        let names: Vec<String> = self
            .within(span)
            .filter_map(|node| match &node.shape {
                Shape::Binding(name) => Some(name.clone()),
                Shape::Name(name) if name == "this" || self.is_local(name) => Some(name.clone()),
                _ => None,
            })
            .collect();
        self.carried.extend(names);
    }

    /// Declared in this file other than by an import. A global or another
    /// import is not changed by the value it is called with.
    fn is_local(&self, name: &str) -> bool {
        self.local.contains(name)
    }

    fn declared_here(&self) -> BTreeSet<String> {
        self.nodes
            .iter()
            .filter(|node| {
                !self
                    .ancestors(node)
                    .any(|above| matches!(above.shape, Shape::Import(_)))
            })
            .filter_map(|node| match &node.shape {
                Shape::Binding(name) => Some(name.clone()),
                _ => None,
            })
            .collect()
    }

    /// The nodes that lie inside `span`.
    fn within(&self, span: Span) -> impl Iterator<Item = &Node> {
        self.places_within(span).map(|at| &self.nodes[at])
    }

    fn places_within(&self, span: Span) -> impl Iterator<Item = usize> {
        let from = self
            .by_start
            .partition_point(|at| self.nodes[*at].span.start < span.start);
        self.by_start[from..]
            .iter()
            .copied()
            .take_while(move |at| self.nodes[*at].span.start <= span.end)
            .filter(move |at| self.nodes[*at].span.end <= span.end)
    }

    fn ancestors<'t>(&'t self, node: &'t Node) -> impl Iterator<Item = &'t Node> {
        std::iter::successors(node.parent.map(|at| &self.nodes[at]), |above| {
            above.parent.map(|at| &self.nodes[at])
        })
    }

    fn names_carried(&self, span: Span) -> bool {
        self.within(span).any(|node| match &node.shape {
            Shape::Name(name) => self.carried.contains(name),
            Shape::Loader => true,
            _ => false,
        })
    }

    /// A carried name in `span` outside the functions it holds: a closure
    /// passed to a call hands over no value until its own statements run.
    fn hands_over_carried(&self, span: Span) -> bool {
        self.within(span).any(|node| {
            let carried = match &node.shape {
                Shape::Name(name) => self.carried.contains(name),
                Shape::Loader => true,
                _ => false,
            };
            carried
                && !self.ancestors(node).any(|above| {
                    holds(span, above.span) && matches!(above.shape, Shape::Function(..))
                })
        })
    }

    fn spread_once(&mut self) {
        let mut spans: Vec<Span> = self.fed_parameters();
        for node in &self.nodes {
            match &node.shape {
                Shape::Store {
                    target,
                    value: Some(value),
                    ..
                } if self.names_carried(*value) => spans.push(*target),
                Shape::Function(Some(name), _) | Shape::Class(Some(name))
                    if self.names_carried(node.span) =>
                {
                    spans.push(*name);
                }
                Shape::Call(callee)
                    if self.names_carried(*callee) || self.hands_over_carried(node.span) =>
                {
                    spans.push(node.span);
                }
                Shape::Branch(tests) if tests.iter().any(|test| self.names_carried(*test)) => {
                    spans.extend(tests.iter().copied());
                    spans.extend(self.targets_in(node.span));
                }
                _ => {}
            }
        }
        // `this.label()` runs a member of the same class or object.
        let member_carries = self
            .nodes
            .iter()
            .any(|node| matches!(node.shape, Shape::ClassMember) && self.names_carried(node.span));
        for span in spans {
            self.carry(span);
        }
        if member_carries {
            self.carried.insert("this".to_string());
        }
    }

    /// The parameters of the functions this file calls with, or passes beside,
    /// a carried value. A call that names a carried function and nothing else
    /// carried, such as the owner's own, hands it nothing.
    fn fed_parameters(&self) -> Vec<Span> {
        let mut fed: BTreeSet<&str> = BTreeSet::new();
        for node in &self.nodes {
            let (span, callee, tag_only) = match (&node.shape, node.parent) {
                (Shape::Call(callee), _) => (node.span, *callee, false),
                (Shape::Tag(tag), Some(element)) => (self.nodes[element].span, *tag, true),
                _ => continue,
            };
            let hands_over = self.within(span).any(|inner| {
                inner.span != callee
                    && match &inner.shape {
                        Shape::Name(name) => self.carried.contains(name),
                        Shape::Loader => true,
                        _ => false,
                    }
            });
            if hands_over {
                let reach = if tag_only { callee } else { span };
                fed.extend(self.within(reach).filter_map(|inner| match &inner.shape {
                    Shape::Name(name) => Some(name.as_str()),
                    _ => None,
                }));
            }
        }
        let is_fed = |target: Span| {
            self.within(target).any(|node| {
                matches!(&node.shape, Shape::Binding(name) | Shape::Name(name)
                        if fed.contains(name.as_str()))
            })
        };
        let functions: Vec<Span> = self
            .nodes
            .iter()
            .filter_map(|node| match &node.shape {
                Shape::Function(Some(name), _) if is_fed(*name) => Some(node.span),
                // `const isRemote = (kind) => ..`, wrapped or not.
                Shape::Store {
                    target,
                    value: Some(value),
                    ..
                } if is_fed(*target) => Some(*value),
                _ => None,
            })
            .collect();
        self.nodes
            .iter()
            .filter(|node| matches!(node.shape, Shape::Binding(_)))
            .filter(|node| {
                // A parameter meets its function before any body.
                self.ancestors(node)
                    .find(|above| matches!(above.shape, Shape::Function(..) | Shape::Container))
                    .is_some_and(|above| {
                        matches!(above.shape, Shape::Function(name, _) if name != Some(node.span))
                            && functions
                                .iter()
                                .any(|function| holds(*function, above.span))
                    })
            })
            .map(|node| node.span)
            .collect()
    }

    fn targets_in(&self, span: Span) -> Vec<Span> {
        self.within(span)
            .filter_map(|node| match &node.shape {
                Shape::Store { target, .. } => Some(*target),
                _ => None,
            })
            .collect()
    }

    fn edit_is_free(&self, edit: &Edit) -> bool {
        if edit
            .old_names
            .iter()
            .any(|name| name == "require" || name == "import" || self.carried.contains(name))
        {
            return false;
        }
        // The last node to hold the edit is the innermost one.
        let Some(changed) = self
            .nodes
            .iter()
            .rposition(|node| holds(node.span, edit.span))
        else {
            return false;
        };
        let Some(owner) = self.outermost_function(changed) else {
            return false;
        };
        let owner_span = self.nodes[owner].span;
        if self.within(owner_span).any(|node| {
            matches!(&node.shape, Shape::Branch(tests)
                    if tests.iter().any(|test| self.names_carried(*test)))
                && self.leaves_early(node.span)
        }) {
            return false;
        }
        if self.names_carried(self.nodes[changed].span) {
            return false;
        }
        let mut followed: BTreeSet<String> = BTreeSet::new();
        let mut pending = vec![changed];
        while let Some(at) = pending.pop() {
            let Some(names) = self.follow(at, owner) else {
                return false;
            };
            for name in names {
                if self.carried.contains(&name) {
                    return false;
                }
                if !followed.insert(name.clone()) {
                    continue;
                }
                pending.extend(self.places_within(owner_span).filter(|at| {
                    let node = &self.nodes[*at];
                    matches!(&node.shape, Shape::Name(read) if *read == name)
                        && !self.is_store_target(node)
                }));
            }
        }
        true
    }

    fn outermost_function(&self, at: usize) -> Option<usize> {
        let mut found = None;
        let mut current = Some(at);
        while let Some(index) = current {
            if matches!(self.nodes[index].shape, Shape::Function(..)) {
                found = Some(index);
            }
            current = self.nodes[index].parent;
        }
        found
    }

    fn leaves_early(&self, span: Span) -> bool {
        self.within(span)
            .any(|node| matches!(node.shape, Shape::Exit))
    }

    fn is_store_target(&self, node: &Node) -> bool {
        node.parent.is_some_and(|parent| {
            matches!(&self.nodes[parent].shape, Shape::Store { target, value: Some(_), plain: true }
                if *target == node.span)
        })
    }

    /// Follows the value of node `at` outward. `Some` lists the locals it is
    /// stored in; `None` means it meets something carried, or goes where this
    /// reader does not look.
    fn follow(&self, at: usize, owner: usize) -> Option<Vec<String>> {
        // The edit has to be a value: a changed statement can change what
        // runs, not only what is computed.
        if matches!(
            self.nodes[at].shape,
            Shape::Container
                | Shape::Discard
                | Shape::Exit
                | Shape::Branch(_)
                | Shape::Try
                | Shape::Store { .. }
                | Shape::Import(_)
                | Shape::Binding(_)
                | Shape::Class(_)
                | Shape::ClassMember
                | Shape::Function(..)
                | Shape::ArrowValue
                | Shape::Loader
        ) {
            return None;
        }
        let mut current = at;
        // Set once the value has left its expression through `return` or
        // `throw`; the statements above it then only decide whether it runs.
        let mut returned = false;
        loop {
            let child = self.nodes[current].span;
            let parent = self.nodes[current].parent?;
            let node = &self.nodes[parent];
            match &node.shape {
                Shape::Function(name, _) => {
                    // A value left in the body is dropped there.
                    if !returned {
                        return None;
                    }
                    if parent == owner {
                        // A factory's callback runs inside the call.
                        let handed_over = self
                            .ancestors(node)
                            .any(|above| matches!(above.shape, Shape::Call(_) | Shape::Loader));
                        return (!handed_over).then(Vec::new);
                    }
                    let declared = node
                        .parent
                        .is_some_and(|above| matches!(self.nodes[above].shape, Shape::Container));
                    if declared {
                        return name.map(|name| self.names_in(name));
                    }
                    // A callback: its result goes where the function goes.
                    returned = false;
                }
                Shape::Aggregate => {
                    if self.within(node.span).any(|part| {
                        part.parent.is_some_and(|above| {
                            above == parent
                                || (self.nodes[above].parent == Some(parent)
                                    && matches!(self.nodes[above].shape, Shape::Tag(_)))
                        }) && match &part.shape {
                            Shape::Spread => self.names_carried(part.span),
                            Shape::Tag(name) => self.names_carried(*name),
                            _ => false,
                        }
                    }) {
                        return None;
                    }
                }
                Shape::Tag(name) => {
                    if self.names_carried(*name) {
                        return None;
                    }
                }
                Shape::Store {
                    target,
                    value: Some(value),
                    plain: true,
                } if holds(*value, child) => {
                    // An assignment used as a value has a second reader.
                    let statement = node.parent.map(|above| &self.nodes[above].shape);
                    if !matches!(statement, Some(Shape::Container | Shape::Discard)) {
                        return None;
                    }
                    return self
                        .branches_are_free(parent, owner)
                        .then(|| self.names_in(*target));
                }
                Shape::Branch(tests) => {
                    if tests.iter().any(|test| holds(*test, child)) {
                        return self.branch_effects(parent, owner);
                    }
                    if tests.iter().any(|test| self.names_carried(*test)) {
                        return None;
                    }
                }
                Shape::Exit | Shape::ArrowValue => returned = true,
                Shape::Container if returned => {}
                Shape::Spread | Shape::Expression | Shape::Call(_) => {
                    if self.names_carried(node.span) {
                        return None;
                    }
                }
                Shape::Try => {
                    if self.names_carried(node.span) {
                        return None;
                    }
                }
                _ => return None,
            }
            current = parent;
        }
    }

    fn names_in(&self, span: Span) -> Vec<String> {
        self.within(span)
            .filter_map(|node| match &node.shape {
                Shape::Binding(name) | Shape::Name(name) => Some(name.clone()),
                _ => None,
            })
            .collect()
    }

    /// No branch between node `at` and the owner reads a carried value.
    fn branches_are_free(&self, at: usize, owner: usize) -> bool {
        let owner_span = self.nodes[owner].span;
        self.ancestors(&self.nodes[at])
            .take_while(|above| holds(owner_span, above.span))
            .all(|above| match &above.shape {
                Shape::Branch(tests) => !tests.iter().any(|test| self.names_carried(*test)),
                Shape::Try => !self.names_carried(above.span),
                _ => true,
            })
    }

    /// The edit decides a branch: what the branch runs must name nothing
    /// carried, and what it stores is followed. A branch that can leave
    /// decides the rest of the owner too.
    fn branch_effects(&self, at: usize, owner: usize) -> Option<Vec<String>> {
        let decided = if self.leaves_early(self.nodes[at].span) {
            self.nodes[owner].span
        } else {
            self.nodes[at].span
        };
        if self.names_carried(decided) || !self.branches_are_free(at, owner) {
            return None;
        }
        let mut names = Vec::new();
        for node in self.within(self.nodes[at].span) {
            match &node.shape {
                Shape::Store {
                    target,
                    plain: true,
                    ..
                } => names.extend(self.names_in(*target)),
                Shape::Store { target, .. } => {
                    let written = self.names_in(*target);
                    if written.is_empty() || written.iter().any(|name| name == "this") {
                        return None;
                    }
                    names.extend(written);
                }
                _ => {}
            }
        }
        Some(names)
    }
}

#[cfg(test)]
#[path = "mocks_beside_change_tests.rs"]
mod tests;
