//! #20319: which properties of the thrown error an edit can move, so that
//! `rejects.toMatchObject({ code: "E_BAD" })` earns no credit for a changed
//! message.
//!
//! `toMatchObject` reads only the properties its object lists. For an edit
//! inside the arguments of a thrown or rejected `new X(..)` this reader
//! names the properties those arguments reach: `message` for a built-in
//! error, and for a class of the same file whatever its constructor stores
//! each changed parameter in. Anything it does not follow (an imported
//! class, a constructor that does more than store its parameters, an
//! accessor, an argument that calls something and may throw its own error)
//! gives `None`, and the payload keeps the credit it had. So does an error
//! the owner may catch again: the test then sees whatever the handler throws.

mod argument_reads;

use super::*;
use argument_reads::{Condition, Proof, Reads};
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentTarget, CallExpression, Class, ClassElement, Function,
    MethodDefinitionKind, NewExpression, Program, TryStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use std::collections::BTreeSet;

/// The error properties the edit of one thrown expression can change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct MovedErrorKeys(BTreeSet<String>);

impl MovedErrorKeys {
    /// Whether an object payload lists a property the edit can change.
    /// `true` for text ripr cannot read.
    pub(super) fn listed_in(&self, payload: &str) -> bool {
        let Some(payload) = super::super::committed_snapshot::blank_comments(payload) else {
            return true;
        };
        tokenize(&payload).is_none()
            || self
                .0
                .iter()
                .any(|key| object_has_top_level_key(&payload, key))
    }
}

/// Reads the edit of `old_line` to `new_line`, a one-line `throw` or
/// `Promise.reject(..)` on line `line` of the file `source`.
pub(super) fn moved_error_keys(
    file: &Path,
    source: &str,
    line: usize,
    old_line: &str,
    new_line: &str,
) -> Option<MovedErrorKeys> {
    let site = site_in_file(source, line, new_line)?;
    let around = parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut reader = ThrowRoute::new(site);
        reader.visit_program(&parsed.program);
        reader
            .error_leaves_unchanged()
            .then(|| Reads::tests_around(&parsed.program, source, site))
    })
    .ok()
    .flatten()?;
    let (old, new) = (thrown_expression(old_line)?, thrown_expression(new_line)?);
    let text = format!("({old});\n({new});\n");
    let edit = parse_on_worker(file, &text, move |file, text, allocator| {
        let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let [
            Statement::ExpressionStatement(old),
            Statement::ExpressionStatement(new),
        ] = parsed.program.body.as_slice()
        else {
            return None;
        };
        argument_edit(&old.expression, &new.expression, text, around)
    })
    .ok()
    .flatten()?;
    let keys = parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut finder = ClassFinder {
            name: &edit.class,
            positions: &edit.positions,
            site,
            aside: false,
            found: Vec::new(),
            program: &parsed.program,
        };
        finder.visit_program(&parsed.program);
        match finder.found.as_mut_slice() {
            // A built-in error, unless the file binds its name to another
            // class (`import { SyntaxError } from "./errors"`).
            [] if BUILTIN_ERROR_CLASSES.contains(&edit.class.as_str()) => {
                let mut keys = BTreeSet::new();
                for position in &edit.positions {
                    keys.extend(builtin_keys(*position)?);
                }
                Some(keys)
            }
            [keys] => keys.take(),
            _ => None,
        }
    })
    .ok()
    .flatten()?;
    Some(MovedErrorKeys(keys))
}

/// The properties a built-in error sets from the argument at `position`:
/// the message, then `{ cause }`.
fn builtin_keys(position: usize) -> Option<Vec<String>> {
    let keys: &[&str] = match position {
        0 => &["message", "stack"],
        1 => &["cause"],
        _ => return None,
    };
    Some(keys.iter().map(|key| (*key).to_string()).collect())
}

/// The operand of the one `throw` on the line, or its `Promise.reject(..)`.
fn thrown_expression(line: &str) -> Option<&str> {
    let start = throw_start(line)?;
    let masked = super::super::tests_extract::byte_preserving_code_mask(line)?;
    let end = masked.trim_end().len();
    let end = masked[..end]
        .strip_suffix(';')
        .map_or(end, |text| text.trim_end().len());
    let text = line.get(start..end)?;
    Some(text.strip_prefix("throw ").unwrap_or(text).trim())
}

/// Where the one `throw` or `Promise.reject(` of the line starts.
fn throw_start(line: &str) -> Option<usize> {
    let masked = super::super::tests_extract::byte_preserving_code_mask(line)?;
    let starts: Vec<usize> = ["throw ", "Promise.reject("]
        .iter()
        .flat_map(|site| masked.match_indices(site).map(|(at, _)| at))
        .collect();
    let [start] = starts.as_slice() else {
        return None;
    };
    Some(*start)
}

/// The offset in `source` of the throw on its line `line` (from 1), which
/// must read as `text`.
fn site_in_file(source: &str, line: usize, text: &str) -> Option<u32> {
    let index = line.checked_sub(1)?;
    let mut lines = source.split_inclusive('\n');
    let before: usize = lines.by_ref().take(index).map(str::len).sum();
    let written = lines.next()?;
    if written.trim() != text.trim() {
        return None;
    }
    u32::try_from(before + throw_start(written)?).ok()
}

/// What stands between the throw at `site` and the caller of the outermost
/// function that holds it.
struct ThrowRoute {
    site: u32,
    /// The functions around the throw, outermost first.
    functions: Vec<oxc_span::Span>,
    /// `try` statements and promise handlers that do not hold the throw.
    handlers: Vec<oxc_span::Span>,
    /// The error is caught, or handed to a call that may catch it.
    intercepted: bool,
}

impl ThrowRoute {
    fn new(site: u32) -> Self {
        Self {
            site,
            functions: Vec::new(),
            handlers: Vec::new(),
            intercepted: false,
        }
    }

    fn holds(&self, span: oxc_span::Span) -> bool {
        span.start <= self.site && self.site < span.end
    }

    /// A throw in a nested function (`const check = () => { throw .. }`) can
    /// be run under any handler of the outermost one.
    fn error_leaves_unchanged(&self) -> bool {
        let Some(outermost) = self.functions.first() else {
            return false;
        };
        let nested = self.functions.len() > 1;
        !(self.intercepted
            || nested
                && self.handlers.iter().any(|handler| {
                    outermost.start <= handler.start && handler.end <= outermost.end
                }))
    }
}

impl<'a> Visit<'a> for ThrowRoute {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if self.holds(function.span) {
            self.functions.push(function.span);
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if self.holds(arrow.span) {
            self.functions.push(arrow.span);
        }
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_try_statement(&mut self, statement: &TryStatement<'a>) {
        if !self.holds(statement.span) {
            self.handlers.push(statement.span);
        } else if self.holds(statement.block.span) || statement.finalizer.is_some() {
            // A throw in the `catch` block leaves the statement, unless a
            // `finally` replaces it.
            self.intercepted = true;
        }
        walk::walk_try_statement(self, statement);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let settles = match &call.callee {
            Expression::StaticMemberExpression(member) => {
                matches!(member.property.name.as_str(), "then" | "catch" | "finally")
            }
            Expression::ComputedMemberExpression(_) => true,
            _ => false,
        };
        let in_argument = call
            .arguments
            .iter()
            .any(|argument| self.holds(argument.span()));
        if settles && self.holds(call.callee.span()) {
            // `Promise.resolve().then(() => { throw .. }).catch(..)`.
            self.intercepted = true;
        } else if in_argument && !settles {
            // `retry(() => { throw .. })` may catch it.
            self.intercepted = true;
        } else if settles && !in_argument {
            self.handlers.push(call.span);
        }
        walk::walk_call_expression(self, call);
    }
}

struct ArgumentEdit {
    class: String,
    /// The positions of the arguments the edit changed.
    positions: Vec<usize>,
}

/// `None` unless both sides construct the same class with the same number
/// of arguments, and no changed argument can throw an error of its own.
/// `around` is what the tests around the throw say about the values it reads.
fn argument_edit(
    old: &Expression<'_>,
    new: &Expression<'_>,
    text: &str,
    around: Vec<Condition>,
) -> Option<ArgumentEdit> {
    let (old, new) = (constructed(old)?, constructed(new)?);
    let (Expression::Identifier(old_class), Expression::Identifier(new_class)) =
        (&old.callee, &new.callee)
    else {
        return None;
    };
    if old_class.name != new_class.name || old.arguments.len() != new.arguments.len() {
        return None;
    }
    let written = |span: oxc_span::Span| text.get(span.start as usize..span.end as usize);
    let mut proof = Proof {
        beside: Vec::new(),
        around,
        new_reads: false,
        new_in: false,
    };
    let mut positions = Vec::new();
    let mut edited = Vec::new();
    for (position, (old, new)) in old.arguments.iter().zip(&new.arguments).enumerate() {
        let (old, new) = (old.as_expression()?, new.as_expression()?);
        let (old_text, new_text) = (written(old.span())?, written(new.span())?);
        // What the old arguments always read is there for each new one.
        proof.beside.extend(Reads::of(old, text).values_read());
        if old_text == new_text {
            continue;
        }
        let (before, after) = (Reads::of(old, text), Reads::of(new, text));
        proof.new_reads |= !after.reads_only_from(old_text);
        proof.new_in |= after.asks_new_in(&before);
        positions.push(position);
        edited.push((before, after));
    }
    if !edited
        .iter()
        .all(|(before, after)| after.throws_only_as(before, &proof))
    {
        return None;
    }
    (!positions.is_empty()).then(|| ArgumentEdit {
        class: new_class.name.to_string(),
        positions,
    })
}

fn constructed<'e, 'a>(expression: &'e Expression<'a>) -> Option<&'e NewExpression<'a>> {
    match expression {
        Expression::ParenthesizedExpression(inner) => constructed(&inner.expression),
        Expression::NewExpression(new) => Some(new),
        Expression::CallExpression(call) => match (&call.callee, call.arguments.as_slice()) {
            (Expression::StaticMemberExpression(member), [argument])
                if member.property.name == "reject"
                    && matches!(&member.object, Expression::Identifier(object) if object.name == "Promise") =>
            {
                constructed(argument.as_expression()?)
            }
            _ => None,
        },
        _ => None,
    }
}

/// Finds the class that a name means at the throw.
struct ClassFinder<'e, 'p> {
    name: &'e str,
    positions: &'e [usize],
    /// The offset of the throw. A binding in a scope that does not hold it
    /// says nothing about the name there.
    site: u32,
    /// Inside a block that does not hold the throw: only a `var` leaves it.
    aside: bool,
    /// One entry per declaration of the name.
    found: Vec<Option<BTreeSet<String>>>,
    program: &'p Program<'p>,
}

impl<'e, 'p> ClassFinder<'e, 'p> {
    fn holds_throw(&self, span: oxc_span::Span) -> bool {
        span.start <= self.site && self.site < span.end
    }

    /// Walks a block or another scope that a `var` declaration leaves.
    fn in_block(&mut self, span: oxc_span::Span, walk: impl FnOnce(&mut Self)) {
        let outer = self.aside;
        self.aside |= !self.holds_throw(span);
        walk(self);
        self.aside = outer;
    }

    /// Whether the file binds `name` where the throw runs (`import`, local
    /// class, and the other cases [`ClassFinder`] already skips for a
    /// thrown built-in).
    fn name_bound_at_throw(&self, name: &str) -> bool {
        let mut finder = BuiltinNameBindingFinder {
            name,
            site: self.site,
            aside: false,
            bound: false,
        };
        finder.visit_program(self.program);
        finder.bound
    }
}

/// Whether a value binding of a built-in error name exists at the throw.
struct BuiltinNameBindingFinder<'e> {
    name: &'e str,
    site: u32,
    aside: bool,
    bound: bool,
}

impl BuiltinNameBindingFinder<'_> {
    fn holds_throw(&self, span: oxc_span::Span) -> bool {
        span.start <= self.site && self.site < span.end
    }

    fn in_block(&mut self, span: oxc_span::Span, walk: impl FnOnce(&mut Self)) {
        let outer = self.aside;
        self.aside |= !self.holds_throw(span);
        walk(self);
        self.aside = outer;
    }
}

impl<'a> Visit<'a> for BuiltinNameBindingFinder<'_> {
    fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
        if !self.aside && identifier.name == self.name {
            self.bound = true;
        }
    }

    fn visit_variable_declaration(&mut self, declaration: &oxc_ast::ast::VariableDeclaration<'a>) {
        let outer = self.aside;
        self.aside &= !declaration.kind.is_var();
        for declarator in &declaration.declarations {
            self.visit_binding_pattern(&declarator.id);
        }
        self.aside = outer;
        for value in declaration
            .declarations
            .iter()
            .filter_map(|declarator| declarator.init.as_ref())
        {
            self.visit_expression(value);
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if self.holds_throw(function.span) {
            walk::walk_function(self, function, flags);
        } else if let Some(id) = function.id.as_ref().filter(|_| function.is_declaration()) {
            self.visit_binding_identifier(id);
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if self.holds_throw(arrow.span) {
            walk::walk_arrow_function_expression(self, arrow);
        }
    }

    fn visit_block_statement(&mut self, block: &oxc_ast::ast::BlockStatement<'a>) {
        self.in_block(block.span, |finder| {
            walk::walk_block_statement(finder, block);
        });
    }

    fn visit_catch_clause(&mut self, clause: &oxc_ast::ast::CatchClause<'a>) {
        self.in_block(clause.span, |finder| {
            walk::walk_catch_clause(finder, clause);
        });
    }

    fn visit_for_statement(&mut self, each: &oxc_ast::ast::ForStatement<'a>) {
        self.in_block(each.span, |finder| walk::walk_for_statement(finder, each));
    }

    fn visit_for_in_statement(&mut self, each: &oxc_ast::ast::ForInStatement<'a>) {
        self.in_block(each.span, |finder| {
            walk::walk_for_in_statement(finder, each);
        });
    }

    fn visit_for_of_statement(&mut self, each: &oxc_ast::ast::ForOfStatement<'a>) {
        self.in_block(each.span, |finder| {
            walk::walk_for_of_statement(finder, each);
        });
    }

    fn visit_switch_statement(&mut self, choice: &oxc_ast::ast::SwitchStatement<'a>) {
        self.in_block(choice.span, |finder| {
            walk::walk_switch_statement(finder, choice);
        });
    }

    fn visit_static_block(&mut self, block: &oxc_ast::ast::StaticBlock<'a>) {
        if self.holds_throw(block.span) {
            walk::walk_static_block(self, block);
        }
    }

    fn visit_ts_module_declaration(&mut self, module: &oxc_ast::ast::TSModuleDeclaration<'a>) {
        if self.holds_throw(module.span) {
            walk::walk_ts_module_declaration(self, module);
        } else {
            self.visit_ts_module_declaration_name(&module.id);
        }
    }

    fn visit_import_declaration(&mut self, import: &oxc_ast::ast::ImportDeclaration<'a>) {
        if !import.import_kind.is_type() {
            walk::walk_import_declaration(self, import);
        }
    }

    fn visit_import_specifier(&mut self, import: &oxc_ast::ast::ImportSpecifier<'a>) {
        if !import.import_kind.is_type() {
            walk::walk_import_specifier(self, import);
        }
    }

    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}

    fn visit_ts_type_parameter(&mut self, _: &oxc_ast::ast::TSTypeParameter<'a>) {}

    fn visit_ts_interface_declaration(&mut self, _: &oxc_ast::ast::TSInterfaceDeclaration<'a>) {}

    fn visit_ts_type_alias_declaration(&mut self, _: &oxc_ast::ast::TSTypeAliasDeclaration<'a>) {}

    fn visit_class(&mut self, class: &Class<'a>) {
        if class.is_declaration()
            && !self.aside
            && class.id.as_ref().is_some_and(|id| id.name == self.name)
        {
            self.bound = true;
            walk::walk_class_body(self, &class.body);
            return;
        }
        if class.is_expression() && !self.holds_throw(class.span) {
            walk::walk_class_body(self, &class.body);
            return;
        }
        walk::walk_class(self, class);
    }
}

impl<'a, 'p> Visit<'a> for ClassFinder<'_, 'p> {
    fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
        // An import, a parameter or a variable of the same name.
        if !self.aside && identifier.name == self.name {
            self.found.push(None);
        }
    }

    fn visit_variable_declaration(&mut self, declaration: &oxc_ast::ast::VariableDeclaration<'a>) {
        let outer = self.aside;
        self.aside &= !declaration.kind.is_var();
        for declarator in &declaration.declarations {
            self.visit_binding_pattern(&declarator.id);
        }
        self.aside = outer;
        for value in declaration
            .declarations
            .iter()
            .filter_map(|declarator| declarator.init.as_ref())
        {
            self.visit_expression(value);
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if self.holds_throw(function.span) {
            walk::walk_function(self, function, flags);
        } else if let Some(id) = function.id.as_ref().filter(|_| function.is_declaration()) {
            self.visit_binding_identifier(id);
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if self.holds_throw(arrow.span) {
            walk::walk_arrow_function_expression(self, arrow);
        }
    }

    fn visit_block_statement(&mut self, block: &oxc_ast::ast::BlockStatement<'a>) {
        self.in_block(block.span, |finder| {
            walk::walk_block_statement(finder, block);
        });
    }

    fn visit_catch_clause(&mut self, clause: &oxc_ast::ast::CatchClause<'a>) {
        self.in_block(clause.span, |finder| {
            walk::walk_catch_clause(finder, clause);
        });
    }

    fn visit_for_statement(&mut self, each: &oxc_ast::ast::ForStatement<'a>) {
        self.in_block(each.span, |finder| walk::walk_for_statement(finder, each));
    }

    fn visit_for_in_statement(&mut self, each: &oxc_ast::ast::ForInStatement<'a>) {
        self.in_block(each.span, |finder| {
            walk::walk_for_in_statement(finder, each);
        });
    }

    fn visit_for_of_statement(&mut self, each: &oxc_ast::ast::ForOfStatement<'a>) {
        self.in_block(each.span, |finder| {
            walk::walk_for_of_statement(finder, each);
        });
    }

    fn visit_switch_statement(&mut self, choice: &oxc_ast::ast::SwitchStatement<'a>) {
        self.in_block(choice.span, |finder| {
            walk::walk_switch_statement(finder, choice);
        });
    }

    fn visit_static_block(&mut self, block: &oxc_ast::ast::StaticBlock<'a>) {
        if self.holds_throw(block.span) {
            walk::walk_static_block(self, block);
        }
    }

    fn visit_ts_module_declaration(&mut self, module: &oxc_ast::ast::TSModuleDeclaration<'a>) {
        if self.holds_throw(module.span) {
            walk::walk_ts_module_declaration(self, module);
        } else {
            self.visit_ts_module_declaration_name(&module.id);
        }
    }

    // A type of that name is no value `new` could construct.
    fn visit_import_declaration(&mut self, import: &oxc_ast::ast::ImportDeclaration<'a>) {
        if !import.import_kind.is_type() {
            walk::walk_import_declaration(self, import);
        }
    }

    fn visit_import_specifier(&mut self, import: &oxc_ast::ast::ImportSpecifier<'a>) {
        if !import.import_kind.is_type() {
            walk::walk_import_specifier(self, import);
        }
    }

    // `(Error: string) => void` names a parameter that no code sees.
    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}

    fn visit_ts_type_parameter(&mut self, _: &oxc_ast::ast::TSTypeParameter<'a>) {}

    fn visit_ts_interface_declaration(&mut self, _: &oxc_ast::ast::TSInterfaceDeclaration<'a>) {}

    fn visit_ts_type_alias_declaration(&mut self, _: &oxc_ast::ast::TSTypeAliasDeclaration<'a>) {}

    fn visit_class(&mut self, class: &Class<'a>) {
        if class.is_declaration()
            && !self.aside
            && class.id.as_ref().is_some_and(|id| id.name == self.name)
        {
            let keys = match &class.super_class {
                Some(Expression::Identifier(parent))
                    if BUILTIN_ERROR_CLASSES.contains(&parent.name.as_str())
                        && self.name_bound_at_throw(parent.name.as_str()) =>
                {
                    None
                }
                _ => class_keys(class, self.positions),
            };
            self.found.push(keys);
            walk::walk_class_body(self, &class.body);
            return;
        }
        if class.is_expression() && !self.holds_throw(class.span) {
            // `const P = class Error {}` names the class for its own body.
            walk::walk_class_body(self, &class.body);
            return;
        }
        walk::walk_class(self, class);
    }
}

/// The properties a direct subclass of a built-in error stores the changed
/// parameters in.
fn class_keys(class: &Class<'_>, positions: &[usize]) -> Option<BTreeSet<String>> {
    let Some(Expression::Identifier(parent)) = &class.super_class else {
        return None;
    };
    if !BUILTIN_ERROR_CLASSES.contains(&parent.name.as_str()) || !class.decorators.is_empty() {
        return None;
    }
    let mut constructor = None;
    for element in &class.body.body {
        match element {
            ClassElement::MethodDefinition(method) => match method.kind {
                MethodDefinitionKind::Constructor if method.value.body.is_some() => {
                    constructor = Some(&method.value);
                }
                MethodDefinitionKind::Constructor | MethodDefinitionKind::Method => {}
                // An accessor can derive a listed property from a moved one.
                MethodDefinitionKind::Get | MethodDefinitionKind::Set => return None,
            },
            // `label = this.status + 1` derives one, too.
            ClassElement::PropertyDefinition(property) => {
                if property.r#static {
                    continue;
                }
                let plain = property.value.as_ref().is_none_or(|value| {
                    matches!(
                        value,
                        Expression::NumericLiteral(_)
                            | Expression::StringLiteral(_)
                            | Expression::BooleanLiteral(_)
                            | Expression::NullLiteral(_)
                    ) || matches!(value, Expression::TSAsExpression(cast)
                        if matches!(cast.expression, Expression::StringLiteral(_) | Expression::NumericLiteral(_)))
                });
                if !plain {
                    return None;
                }
            }
            _ => return None,
        }
    }
    let mut keys = BTreeSet::new();
    let Some(constructor) = constructor else {
        // The parent's own constructor runs with the same arguments.
        for position in positions {
            keys.extend(builtin_keys(*position)?);
        }
        return Some(keys);
    };
    if constructor.params.rest.is_some() {
        return None;
    }
    let mut moved: Vec<&str> = Vec::new();
    for position in positions {
        let param = constructor.params.items.get(*position)?;
        let BindingPattern::BindingIdentifier(identifier) = &param.pattern else {
            return None;
        };
        let name = identifier.name.as_str();
        if param.accessibility.is_some() || param.readonly {
            keys.insert(name.to_string());
        }
        moved.push(name);
    }
    // A default that reads an earlier parameter hands the edit on.
    if constructor
        .params
        .items
        .iter()
        .filter_map(|param| param.initializer.as_deref())
        .any(|initializer| names_any(initializer, &moved))
    {
        return None;
    }
    for statement in &constructor.body.as_ref()?.statements {
        let Statement::ExpressionStatement(statement) = statement else {
            return None;
        };
        match &statement.expression {
            Expression::CallExpression(call) => {
                if matches!(call.callee, Expression::Super(_)) {
                    for (position, argument) in call.arguments.iter().enumerate() {
                        if names_any(argument.as_expression()?, &moved) {
                            keys.extend(builtin_keys(position)?);
                        }
                    }
                } else if !is_error_setup(call) {
                    return None;
                }
            }
            // `this.code = code`, straight from a parameter or a literal.
            Expression::AssignmentExpression(assignment) => {
                let AssignmentTarget::StaticMemberExpression(target) = &assignment.left else {
                    return None;
                };
                if !matches!(target.object, Expression::ThisExpression(_)) {
                    return None;
                }
                let mut this = ReadsThis(false);
                this.visit_expression(&assignment.right);
                if this.0 {
                    return None;
                }
                if names_any(&assignment.right, &moved) {
                    keys.insert(target.property.name.to_string());
                }
            }
            _ => return None,
        }
    }
    Some(keys)
}

/// `Object.setPrototypeOf(this, ..)` and `Error.captureStackTrace(..)`.
fn is_error_setup(call: &CallExpression<'_>) -> bool {
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return false;
    };
    let Expression::Identifier(object) = &member.object else {
        return false;
    };
    matches!(
        (object.name.as_str(), member.property.name.as_str()),
        ("Object", "setPrototypeOf") | ("Error", "captureStackTrace")
    )
}

/// `this` read as a value; `this.constructor.name` holds no argument.
struct ReadsThis(bool);

impl<'a> Visit<'a> for ReadsThis {
    fn visit_member_expression(&mut self, member: &oxc_ast::ast::MemberExpression<'a>) {
        if matches!(member.object(), Expression::ThisExpression(_))
            && member
                .static_property_name()
                .is_some_and(|name| name == "constructor")
        {
            return;
        }
        walk::walk_member_expression(self, member);
    }

    fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
        self.0 = true;
    }
}

fn names_any(expression: &Expression<'_>, names: &[&str]) -> bool {
    struct Names<'n> {
        names: &'n [&'n str],
        found: bool,
    }
    impl<'a> Visit<'a> for Names<'_> {
        fn visit_identifier_reference(
            &mut self,
            identifier: &oxc_ast::ast::IdentifierReference<'a>,
        ) {
            self.found |= self.names.contains(&identifier.name.as_str());
        }
    }
    let mut reader = Names {
        names,
        found: false,
    };
    reader.visit_expression(expression);
    reader.found
}

#[cfg(test)]
mod tests;
