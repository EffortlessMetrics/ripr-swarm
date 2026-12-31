//! #23159: a one-line guarded throw in a class method or a constructor.
//!
//! [`method_call_receivers`] tells which objects of a test are instances of
//! the changed class. This reader adds what the one-line rule needs beside
//! it: that nothing but the changed member can throw inside the checked call
//! (`expect(() => new Cart(-1).add(1)).toThrow("low")` may see the error of
//! the constructor), and that the class itself does not replace the member.

use super::super::classifier::{balanced_close_offset, ts_mask_keeping_byte_offsets};
use super::super::error_payload_guard::own_error_message::{Bindings, declared_class, stores_only};
use super::super::inline_new_receiver::{INLINE_NEW_RECEIVER, rewrite_inline_new_receivers};
use super::super::related_tests::{
    method_call_receivers, own_constructor_names_for_method_owner, test_mocks_owner_module,
};
use super::*;
use oxc_ast::ast::{AssignmentTarget, NewExpression, Program, PropertyDefinition};
use std::borrow::Cow;

/// What the changed class says about its own members.
pub(super) struct OwnerClass {
    /// Setting the fields throws nothing.
    fields_are_plain: bool,
    /// `new C(<literals>)` throws nothing: plain fields, no base class, and a
    /// constructor that only stores values.
    builds_plainly: bool,
}

impl OwnerClass {
    /// `None` for an owner that is no method or constructor of a class, and
    /// for a class that is decorated, written to, or gives an instance another
    /// member under the name of the owner.
    pub(super) fn read(root: &Path, owner: &TypeScriptOwner) -> Option<Self> {
        if !matches!(
            owner.method_kind,
            TypeScriptMethodKind::Ordinary | TypeScriptMethodKind::Constructor
        ) {
            return None;
        }
        let class = owner.class_name.clone()?;
        let member = owner.name.clone();
        let source = crate::analysis::committed_source::read_source_bytes(root, &owner.file)
            .ok()
            .flatten()
            .and_then(super::super::decode_source_bytes)?;
        parse_on_worker(&owner.file, &source, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if !parsed.errors.is_empty() || parsed.panicked {
                return None;
            }
            of_program(&parsed.program, &class, &member)
        })
        .ok()
        .flatten()
    }
}

fn of_program(program: &Program<'_>, class: &str, member: &str) -> Option<OwnerClass> {
    let bindings = Bindings::of(program, class);
    if bindings.written || bindings.bound != 1 {
        return None;
    }
    let class = declared_class(program, class)?;
    let mut writes = MemberWrites {
        member,
        found: false,
    };
    writes.visit_class(class);
    if writes.found || !class.decorators.is_empty() {
        return None;
    }
    let plain_field = |field: &PropertyDefinition<'_>| {
        field.r#static
            || field.declare
            || field.decorators.is_empty()
                && !field.computed
                && field.value.as_ref().is_none_or(|value| {
                    stores_only(value)
                        || matches!(
                            value,
                            Expression::ArrowFunctionExpression(_)
                                | Expression::FunctionExpression(_)
                        )
                })
    };
    let mut fields_are_plain = true;
    let mut constructor_is_plain = true;
    for element in &class.body.body {
        match element {
            ClassElement::PropertyDefinition(field) => fields_are_plain &= plain_field(field),
            ClassElement::AccessorProperty(_) => fields_are_plain = false,
            ClassElement::MethodDefinition(method) => match method.kind {
                // `this.total = 0` may run it.
                MethodDefinitionKind::Set => fields_are_plain = false,
                MethodDefinitionKind::Constructor => {
                    constructor_is_plain &= method
                        .value
                        .body
                        .as_ref()
                        .is_none_or(|body| body.statements.iter().all(stores_on_this))
                        && binds_plainly(&method.value.params);
                }
                _ => {}
            },
            ClassElement::StaticBlock(_) | ClassElement::TSIndexSignature(_) => {}
        }
    }
    Some(OwnerClass {
        fields_are_plain,
        builds_plainly: fields_are_plain && constructor_is_plain && class.super_class.is_none(),
    })
}

/// Whether binding the parameters throws nothing: names, or names with a plain
/// default (`max = 1`).
fn binds_plainly(params: &FormalParameters<'_>) -> bool {
    params.rest.is_none()
        && params.items.iter().all(|item| {
            matches!(item.pattern, BindingPattern::BindingIdentifier(_))
                && item
                    .initializer
                    .as_ref()
                    .is_none_or(|value| stores_only(value))
        })
}

/// `this.total = total;`
fn stores_on_this(statement: &Statement<'_>) -> bool {
    let Statement::ExpressionStatement(statement) = statement else {
        return matches!(statement, Statement::EmptyStatement(_));
    };
    matches!(&statement.expression, Expression::AssignmentExpression(assignment)
        if assignment.operator == oxc_ast::ast::AssignmentOperator::Assign
            && stores_only(&assignment.right)
            && matches!(&assignment.left, AssignmentTarget::StaticMemberExpression(member)
                if matches!(member.object, Expression::ThisExpression(_))))
}

/// Whether a class writes to a member under one name (`this.add = ..`), or to
/// one under a name computed at run time.
struct MemberWrites<'n> {
    member: &'n str,
    found: bool,
}

impl<'a> Visit<'a> for MemberWrites<'_> {
    fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
        self.found |= match target {
            AssignmentTarget::StaticMemberExpression(member) => member.property.name == self.member,
            AssignmentTarget::ComputedMemberExpression(member) => {
                matches!(member.object, Expression::ThisExpression(_))
            }
            _ => false,
        };
        walk::walk_assignment_target(self, target);
    }
}

/// How one test calls the changed member.
pub(super) struct MemberCalls {
    file: PathBuf,
    name: String,
    /// The owner is the constructor, called as `new C(..)`.
    constructor: bool,
    receivers: Vec<String>,
    /// Classes whose instances may be built inside the checked call.
    inline: Vec<String>,
}

impl MemberCalls {
    pub(super) fn of(
        class: &OwnerClass,
        test: &TypeScriptTest,
        owner: &TypeScriptOwner,
        alias_map: Option<&TsAliasMap>,
        root: &Path,
    ) -> Option<Self> {
        let own = own_constructor_names_for_method_owner(test, owner, alias_map, Some(root));
        if owner.method_kind == TypeScriptMethodKind::Constructor {
            let name = own.into_iter().find(|name| !name.contains('.'))?;
            return (class.fields_are_plain
                && !test_mocks_owner_module(test, owner, alias_map, Some(root)))
            .then(|| Self {
                file: test.file.clone(),
                name,
                constructor: true,
                receivers: Vec::new(),
                inline: Vec::new(),
            });
        }
        let calls = method_call_receivers(test, owner, alias_map, Some(root))?;
        let mut receivers = calls.bound;
        receivers.retain(|name| !handed_on(&test.body_text, name));
        let inline = if class.builds_plainly && owner.owner_kind == OwnerKind::Method {
            receivers.push(INLINE_NEW_RECEIVER.to_string());
            own
        } else {
            Vec::new()
        };
        Some(Self {
            file: test.file.clone(),
            name: owner.name.clone(),
            constructor: false,
            receivers,
            inline,
        })
    }

    /// The arguments of `observed` when it is nothing but one call of the
    /// changed member.
    pub(super) fn arguments(&self, observed: &str) -> Option<Vec<String>> {
        if self.constructor {
            let (head, call) = observed.split_once("new ")?;
            let head = head.trim_end();
            return (head.ends_with("=>") || head.ends_with('{'))
                .then(|| sole_owner_call(&format!("{head} {call}"), &self.name, &[]))
                .flatten();
        }
        let rewritten = rewrite_inline_new_receivers(observed, &self.inline);
        if rewritten != observed && !constructs_from_literals(&self.file, observed) {
            return None;
        }
        sole_owner_call(&rewritten, &self.name, &self.receivers)
    }
}

/// The source of a constructor with `private readonly n: number` written as
/// `n: number` behind as many blanks, which the parameter readers expect.
pub(super) fn without_parameter_modifiers<'s>(
    source: &'s str,
    owner: &TypeScriptOwner,
) -> Cow<'s, str> {
    const MODIFIERS: [&str; 5] = ["public", "private", "protected", "readonly", "override"];
    if owner.method_kind != TypeScriptMethodKind::Constructor {
        return Cow::Borrowed(source);
    }
    let masked = ts_mask_keeping_byte_offsets(source);
    let list = masked.find('(').and_then(|open| {
        let end = open + 1 + balanced_close_offset(&masked[open + 1..])?;
        Some(open..end)
    });
    let Some(list) = list.filter(|_| masked.len() == source.len()) else {
        return Cow::Borrowed(source);
    };
    let mut plain = source.to_string();
    for modifier in MODIFIERS {
        for at in identifier_offsets(&masked[list.clone()], modifier) {
            let start = list.start + at;
            let end = start + modifier.len();
            if masked[end..].starts_with(' ') {
                plain.replace_range(start..end, &" ".repeat(modifier.len()));
            }
        }
    }
    Cow::Owned(plain)
}

/// Whether the test hands the object `name` to a function, which may replace
/// its member (`patch(cart)`). `expect(cart)` replaces nothing.
fn handed_on(body: &str, name: &str) -> bool {
    let masked = ts_mask_literals_and_comments(body);
    identifier_offsets(&masked, name).into_iter().any(|at| {
        let before = masked[..at].trim_end();
        let after = masked[at + name.len()..].trim_start();
        (before.ends_with('(') || before.ends_with(',') || before.ends_with("..."))
            && (after.starts_with(')') || after.starts_with(','))
            && !before.ends_with("expect(")
    })
}

/// Whether every `new C(..)` in `observed` takes literals only.
fn constructs_from_literals(file: &Path, observed: &str) -> bool {
    #[derive(Default)]
    struct Constructions {
        other: bool,
    }
    impl<'a> Visit<'a> for Constructions {
        fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
            self.other |= !new.arguments.iter().all(|argument| {
                argument
                    .as_expression()
                    .is_some_and(|argument| is_inert(argument, Inert::Literal))
            });
        }
    }
    let allocator = Allocator::default();
    Parser::new(&allocator, observed, source_type_for(file))
        .parse_expression()
        .is_ok_and(|expression| {
            let mut constructions = Constructions::default();
            constructions.visit_expression(&expression);
            !constructions.other
        })
}
