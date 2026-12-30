//! Functions assigned to a property of an exported function (#20989).
//!
//! ```js
//! const picomatch = (glob, options) => (str) => test(str, glob, options);
//! picomatch.makeRe = (input, options) => compile(input, options);
//! module.exports = picomatch;
//! ```
//!
//! `picomatch.makeRe` owns its body as `picomatch.makeRe`, the same spelling
//! an exported namespace function has ([`super::namespace_functions`]).
//!
//! Declaring side, fail-closed: the property is written once, by a top-level
//! statement, and the module uses the function only by calling it, by naming
//! one of its properties and by exporting it. A module that hands the function,
//! its export object or `this` to other code could replace the property there,
//! so it owns nothing and keeps the "member-assigned function" disclosure.
//!
//! Test side, fail-closed: every import that leads to the function is used in
//! the whole file only as a callee or as the object of a member read. A write,
//! a spy, an alias or an argument could replace the property first.

use super::classifier::ts_mask_literals_and_comments;
use super::module_entries::function_members::stays_in_this_module;
use super::namespace_functions::is_inherited_object_member;
use super::owners::{identifier_writes, owner_from_arrow, owner_from_function};
use super::paths::SourceText;
use super::tests_extract::identifier_occurrences;
use super::types::{Shared, TypeScriptImport, TypeScriptOwner, TypeScriptTest};
use crate::domain::OwnerKind;
use oxc_ast::ast::{AssignmentOperator, AssignmentTarget, Expression, Statement};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// One admitted `fn.member = <function>` statement.
struct AttachedFunction<'s, 'a> {
    /// `fn.member`, as the source and the entry graph spell it.
    key: String,
    function: &'s str,
    member: &'s str,
    value: &'s Expression<'a>,
}

/// The candidates of the top level: a plain write of a function to a dotted
/// property of a plain name.
fn candidates<'s, 'a>(body: &'s [Statement<'a>], source: &str) -> Vec<AttachedFunction<'s, 'a>> {
    body.iter()
        .filter_map(|statement| {
            let Statement::ExpressionStatement(statement) = statement else {
                return None;
            };
            let Expression::AssignmentExpression(assign) = &statement.expression else {
                return None;
            };
            let AssignmentTarget::StaticMemberExpression(target) = &assign.left else {
                return None;
            };
            let Expression::Identifier(object) = &target.object else {
                return None;
            };
            let (function, member) = (object.name.as_str(), target.property.name.as_str());
            let key = format!("{function}.{member}");
            let value = assign.right.get_inner_expression();
            let plain = match value {
                Expression::ArrowFunctionExpression(_) => true,
                // A call of a generator leaves its body dormant.
                Expression::FunctionExpression(func) => !func.generator && func.body.is_some(),
                _ => false,
            };
            (assign.operator == AssignmentOperator::Assign
                && plain
                && !matches!(function, "exports" | "module")
                && !is_inherited_object_member(member)
                && !is_function_property(member)
                && source.get(target.span.start as usize..target.span.end as usize)
                    == Some(key.as_str()))
            .then_some(AttachedFunction {
                key,
                function,
                member,
                value,
            })
        })
        .collect()
}

/// Properties every function has: a write of a read-only one is dropped, and
/// `call`, `apply` and `bind` run the function itself.
fn is_function_property(name: &str) -> bool {
    matches!(
        name,
        "name" | "length" | "prototype" | "arguments" | "caller" | "call" | "apply" | "bind"
    )
}

/// The admitted functions of the module, with the owner of the function each
/// is attached to.
fn attached_functions<'s, 'a, 'o>(
    body: &'s [Statement<'a>],
    source: &str,
    owners: &'o [TypeScriptOwner],
) -> Vec<(AttachedFunction<'s, 'a>, &'o TypeScriptOwner)> {
    let candidates = candidates(body, source);
    if candidates.is_empty() {
        return Vec::new();
    }
    let masked = ts_mask_literals_and_comments(source);
    let rewritten = identifier_writes(body);
    // `exports.member = other` and `patch(module.exports)` write through the
    // export object; `this.member = other` through the receiver.
    let opaque = ["exports", "this"].iter().any(|name| {
        word_ends(&masked, name).any(|end| {
            let after = masked[end..].trim_start();
            !(after.starts_with('.') || (*name == "exports" && after.starts_with('=')))
        })
    }) || ["eval", "with"].iter().any(|name| {
        identifier_occurrences(&masked, name)
            .any(|at| masked[at + name.len()..].trim_start().starts_with('('))
    });
    if opaque {
        return Vec::new();
    }
    candidates
        .into_iter()
        .filter_map(|attached| {
            let mut declared = owners.iter().filter(|owner| {
                owner.class_name.is_none()
                    && owner.name == attached.function
                    && matches!(
                        owner.owner_kind,
                        OwnerKind::Function | OwnerKind::ArrowFunction
                    )
            });
            let (Some(owner), None) = (declared.next(), declared.next()) else {
                return None;
            };
            let writes = member_writes(body, attached.function, attached.member);
            (writes == 1
                && !rewritten.contains(attached.function)
                && stays_in_this_module(&masked, attached.function))
            .then_some((attached, owner))
        })
        .collect()
}

/// How often the module writes or deletes `member` of the function, of the
/// export object or of a receiver, in any target form.
fn member_writes(body: &[Statement<'_>], function: &str, member: &str) -> usize {
    struct Writes<'n> {
        function: &'n str,
        member: &'n str,
        count: usize,
    }
    impl Writes<'_> {
        fn target(&mut self, target: &oxc_ast::ast::StaticMemberExpression<'_>) {
            let held = match target.object.get_inner_expression() {
                Expression::Identifier(id) => id.name == self.function || id.name == "exports",
                Expression::ThisExpression(_) => true,
                Expression::StaticMemberExpression(object) => object.property.name == "exports",
                _ => false,
            };
            self.count += usize::from(held && target.property.name == self.member);
        }
    }
    impl<'a> oxc_ast_visit::Visit<'a> for Writes<'_> {
        fn visit_simple_assignment_target(
            &mut self,
            target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
        ) {
            if let Some(member) = written_member(target) {
                self.target(member);
            }
            oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
        }
        fn visit_unary_expression(&mut self, unary: &oxc_ast::ast::UnaryExpression<'a>) {
            if let Some(member) = deleted_member(unary) {
                self.target(member);
            }
            oxc_ast_visit::walk::walk_unary_expression(self, unary);
        }
    }
    let mut writes = Writes {
        function,
        member,
        count: 0,
    };
    for statement in body {
        oxc_ast_visit::Visit::visit_statement(&mut writes, statement);
    }
    writes.count
}

/// The dotted member an assignment target writes, through TypeScript wrappers.
fn written_member<'s, 'a>(
    target: &'s oxc_ast::ast::SimpleAssignmentTarget<'a>,
) -> Option<&'s oxc_ast::ast::StaticMemberExpression<'a>> {
    if let oxc_ast::ast::SimpleAssignmentTarget::StaticMemberExpression(member) = target {
        return Some(member);
    }
    match target.get_expression()?.get_inner_expression() {
        Expression::StaticMemberExpression(member) => Some(member),
        _ => None,
    }
}

/// The dotted member `delete` removes.
fn deleted_member<'s, 'a>(
    unary: &'s oxc_ast::ast::UnaryExpression<'a>,
) -> Option<&'s oxc_ast::ast::StaticMemberExpression<'a>> {
    match unary.argument.get_inner_expression() {
        Expression::StaticMemberExpression(member)
            if unary.operator == oxc_ast::ast::UnaryOperator::Delete =>
        {
            Some(member)
        }
        _ => None,
    }
}

/// Where each whole-word mention of `name` ends, members (`module.exports`)
/// included.
fn word_ends<'c>(code: &'c str, name: &'c str) -> impl Iterator<Item = usize> + 'c {
    let word = super::related_tests::is_javascript_identifier_char;
    code.match_indices(name).filter_map(move |(at, _)| {
        let end = at + name.len();
        (!code[..at].ends_with(word) && !code[end..].starts_with(word)).then_some(end)
    })
}

/// Whether `owner` is a function attached to another function: a dotted name
/// that carries its member as its one key.
pub(super) fn is_attached(owner: &TypeScriptOwner) -> bool {
    super::namespace_functions::member_name(owner)
        .is_some_and(|(_, member)| owner.default_object_keys == [member])
}

/// The spellings other than the owner's name under which the file of `test`
/// calls an attached function: `pm.makeRe`, or `makeRe` picked from it.
pub(super) fn other_spellings<'t>(
    test: &'t TypeScriptTest,
    owner: &TypeScriptOwner,
) -> Vec<&'t str> {
    test.attached_calls(owner)
        .map(|call| call.spelling.as_str())
        .filter(|spelling| *spelling != owner.name)
        .collect()
}

/// Owners named `fn.member` for the admitted functions. They keep whether the
/// module exports `fn` as its default value, and as its whole CommonJS value.
pub(super) fn attached_function_owners(
    body: &[Statement<'_>],
    file: &Path,
    source: &SourceText<'_>,
    text: &str,
    owners: &[TypeScriptOwner],
    imports: &Shared<TypeScriptImport>,
) -> Vec<TypeScriptOwner> {
    attached_functions(body, text, owners)
        .into_iter()
        .filter_map(|(attached, function)| {
            let mut owner = match attached.value {
                Expression::FunctionExpression(func) => owner_from_function(
                    file,
                    source,
                    &attached.key,
                    func,
                    OwnerKind::Function,
                    false,
                    imports,
                ),
                Expression::ArrowFunctionExpression(arrow) => {
                    let mut owner = owner_from_arrow(
                        file,
                        source,
                        &attached.key,
                        arrow,
                        arrow.span.start,
                        false,
                        imports,
                    );
                    owner.owner_kind = OwnerKind::ArrowFunction;
                    owner
                }
                _ => return None,
            };
            owner.default_object_keys = vec![attached.member.to_string()];
            owner.class_default_export =
                function.exported_as_default || function.commonjs_default_export;
            owner.commonjs_whole_function = function.commonjs_whole_function;
            Some(owner)
        })
        .collect()
}

/// Drop the disclosure of each function an owner now stands for.
pub(super) fn drop_owned_gaps(
    gaps: &mut Vec<super::owners::GapShape>,
    owners: &[TypeScriptOwner],
    source: &str,
) {
    let owned: Vec<&TypeScriptOwner> = owners
        .iter()
        .filter(|owner| super::namespace_functions::member_name(owner).is_some())
        .collect();
    gaps.retain(|gap| {
        gap.shape != "member-assigned function"
            || !owned.iter().any(|owner| {
                (owner.start_line, owner.end_line) == gap.lines
                    && owner.source_text.as_deref() == source.get(gap.span.0..gap.span.1)
            })
    });
}

/// The uses a test file makes of its imports, for
/// `TypeScriptTest::function_member_uses_in_file`.
pub(super) fn function_member_uses(
    body: &[Statement<'_>],
    imports: &[TypeScriptImport],
) -> Vec<(String, String)> {
    let Some(locals) = uses_of(body, imports.iter().map(|import| import.local.as_str())) else {
        return Vec::new();
    };
    let mut loads = Loads::default();
    for statement in body {
        oxc_ast_visit::Visit::visit_statement(&mut loads, statement);
    }
    locals
        .into_iter()
        .filter(|(_, uses)| uses.references == uses.accepted)
        .flat_map(|(local, uses)| {
            std::iter::once(String::new())
                .chain(uses.members)
                .map(move |member| (local.to_string(), member))
        })
        .chain(
            loads
                .unbound
                .into_iter()
                .map(|specifier| (UNBOUND_LOAD.to_string(), specifier)),
        )
        .chain(
            loads
                .written
                .into_iter()
                .map(|member| (WRITTEN_MEMBER.to_string(), member)),
        )
        .collect()
}

/// The name [`function_member_uses`] files a module load under whose value
/// no import record names: `require("./m").up = ..`, `await import("./m")`.
pub(super) const UNBOUND_LOAD: &str = "*";

/// The name [`function_member_uses`] files a member under that the file
/// writes or replaces on any object: `barrel.fn.up = ..`,
/// `vi.spyOn(barrel.fn, "up")`, `Object.assign(barrel.fn, { up })`.
pub(super) const WRITTEN_MEMBER: &str = "=";

#[derive(Default)]
struct Loads {
    written: BTreeSet<String>,
    /// The specifiers; [`super::tests_extract::NON_LITERAL_LOAD`] for one
    /// that is no plain string.
    unbound: BTreeSet<String>,
}

impl Loads {
    fn add(&mut self, specifier: Option<&Expression<'_>>) {
        self.unbound.insert(match specifier {
            Some(Expression::StringLiteral(text)) => text.value.to_string(),
            _ => super::tests_extract::NON_LITERAL_LOAD.to_string(),
        });
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for Loads {
    fn visit_variable_declarator(&mut self, binding: &oxc_ast::ast::VariableDeclarator<'a>) {
        // `const m = require("./m")` has an import record.
        if let Some(Expression::CallExpression(call)) = &binding.init
            && matches!(&call.callee, Expression::Identifier(id) if id.name == "require")
            && let [oxc_ast::ast::Argument::StringLiteral(_)] = call.arguments.as_slice()
        {
            return;
        }
        oxc_ast_visit::walk::walk_variable_declarator(self, binding);
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        let name = match call.callee.get_inner_expression() {
            Expression::Identifier(id) => id.name.as_str(),
            Expression::StaticMemberExpression(member) => member.property.name.as_str(),
            _ => "",
        };
        // `vi.spyOn(object, "up")`, `Object.defineProperty(object, "up", ..)`
        if let Some(oxc_ast::ast::Argument::StringLiteral(member)) = call.arguments.get(1) {
            self.written.insert(member.value.to_string());
        }
        if name == "assign" {
            for source in &call.arguments {
                if let oxc_ast::ast::Argument::ObjectExpression(object) = source {
                    self.written.extend(
                        object
                            .properties
                            .iter()
                            .filter_map(|property| property.as_property()?.key.static_name())
                            .map(|key| key.to_string()),
                    );
                }
            }
        }
        if matches!(name, "require" | "requireActual" | "importActual") {
            self.add(
                call.arguments
                    .first()
                    .and_then(|argument| argument.as_expression()),
            );
        }
        oxc_ast_visit::walk::walk_call_expression(self, call);
    }

    fn visit_simple_assignment_target(
        &mut self,
        target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
    ) {
        if let Some(member) = written_member(target) {
            self.written.insert(member.property.name.to_string());
        }
        if let oxc_ast::ast::SimpleAssignmentTarget::ComputedMemberExpression(member) = target
            && let Expression::StringLiteral(key) = &member.expression
        {
            self.written.insert(key.value.to_string());
        }
        oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
    }

    fn visit_unary_expression(&mut self, unary: &oxc_ast::ast::UnaryExpression<'a>) {
        if let Some(member) = deleted_member(unary) {
            self.written.insert(member.property.name.to_string());
        }
        oxc_ast_visit::walk::walk_unary_expression(self, unary);
    }

    fn visit_import_expression(&mut self, load: &oxc_ast::ast::ImportExpression<'a>) {
        self.add(Some(&load.source));
        oxc_ast_visit::walk::walk_import_expression(self, load);
    }
}

/// How often the module uses each of two names other than by calling it or
/// reading a member. `None` when a receiver could stand for either.
pub(super) fn other_uses(body: &[Statement<'_>], names: [&str; 2]) -> Option<[usize; 2]> {
    let locals = uses_of(body, names)?;
    let other = |name: &str| {
        let uses = locals.get(name)?;
        (!uses.receiver).then_some(uses.references - uses.accepted)
    };
    Some([other(names[0])?, other(names[1])?])
}

/// The uses of each name in `body`; `None` when `eval` could use any.
fn uses_of<'n>(
    body: &[Statement<'_>],
    names: impl IntoIterator<Item = &'n str>,
) -> Option<BTreeMap<&'n str, LocalUses>> {
    let mut reader = Uses {
        locals: names
            .into_iter()
            .map(|name| (name, LocalUses::default()))
            .collect(),
        opaque: false,
        receiver: false,
    };
    if reader.locals.is_empty() {
        return None;
    }
    for statement in body {
        oxc_ast_visit::Visit::visit_statement(&mut reader, statement);
    }
    for uses in reader.locals.values_mut() {
        uses.receiver = reader.receiver;
    }
    (!reader.opaque).then_some(reader.locals)
}

#[derive(Default)]
struct LocalUses {
    /// The module reads `this` somewhere.
    receiver: bool,
    references: usize,
    accepted: usize,
    members: BTreeSet<String>,
}

struct Uses<'n> {
    locals: BTreeMap<&'n str, LocalUses>,
    /// Direct `eval` can use any name.
    opaque: bool,
    receiver: bool,
}

impl Uses<'_> {
    fn local(&mut self, object: &Expression<'_>) -> Option<&mut LocalUses> {
        match object.get_inner_expression() {
            Expression::Identifier(id) => self.locals.get_mut(id.name.as_str()),
            _ => None,
        }
    }

    /// A member that is written or deleted is no read: take its acceptance
    /// back before the walk gives it.
    fn refuse(&mut self, object: &Expression<'_>) {
        if let Some(uses) = self.local(object) {
            uses.references += 1;
        }
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for Uses<'_> {
    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}

    fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
        self.receiver = true;
    }

    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        self.opaque |= id.name == "eval";
        if let Some(uses) = self.locals.get_mut(id.name.as_str()) {
            uses.references += 1;
        }
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        match call.callee.get_inner_expression() {
            Expression::StaticMemberExpression(member) => {
                let name = member.property.name.as_str();
                if let Some(uses) = self.local(&member.object) {
                    uses.members.insert(name.to_string());
                }
            }
            callee => {
                if let Some(uses) = self.local(callee) {
                    uses.accepted += 1;
                }
            }
        }
        oxc_ast_visit::walk::walk_call_expression(self, call);
    }

    fn visit_static_member_expression(
        &mut self,
        member: &oxc_ast::ast::StaticMemberExpression<'a>,
    ) {
        if !is_inherited_object_member(member.property.name.as_str())
            && let Some(uses) = self.local(&member.object)
        {
            uses.accepted += 1;
        }
        oxc_ast_visit::walk::walk_static_member_expression(self, member);
    }

    fn visit_simple_assignment_target(
        &mut self,
        target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
    ) {
        if let Some(member) = written_member(target) {
            self.refuse(&member.object);
        }
        oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
    }

    fn visit_unary_expression(&mut self, unary: &oxc_ast::ast::UnaryExpression<'a>) {
        if let Some(member) = deleted_member(unary) {
            self.refuse(&member.object);
        }
        oxc_ast_visit::walk::walk_unary_expression(self, unary);
    }
}
