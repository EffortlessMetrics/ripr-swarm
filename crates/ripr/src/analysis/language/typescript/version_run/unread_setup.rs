//! Setup that may skip a test, change its rows or its matchers in a way no
//! reading follows.

use super::*;
use oxc_ast_visit::walk;

/// Matchers whose meaning the reading relies on.
const EQUALITIES: [&str; 3] = ["toBe", "toEqual", "toStrictEqual"];

/// What a file may read of `process`; `process.exit(0)` ends the run.
const PROCESS_READS: [&str; 8] = [
    "argv", "cwd", "env", "hrtime", "nextTick", "platform", "version", "versions",
];

/// Whether `program` holds one of these:
///
/// - a hook that gets something from the runner:
///   `beforeEach((context) => context["sk" + "ip"]())`,
///   `beforeEach(function () { arguments[0].n = 3; })`;
/// - a matcher of its own under a name ripr knows, or `expect` in other
///   hands: `const e = expect`, `expect["ex" + "tend"]({ .. })`;
/// - a use of `process` that may end the run;
/// - a file of the project loaded for what it does: `import "./setup"`.
pub(super) fn leaves_the_run_unread(program: &Program<'_>) -> bool {
    let mut setup = Setup::default();
    setup.visit_program(program);
    setup.is_unread
}

#[derive(Default)]
struct Setup {
    is_unread: bool,
    /// Where `expect` and `process` stand in a use that is read.
    read: BTreeSet<u32>,
}

impl<'a> Visit<'a> for Setup {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        let for_effect = import.specifiers.as_ref().is_none_or(|all| all.is_empty());
        let renames_expect = import.specifiers.iter().flatten().any(|one| {
            matches!(one, ImportDeclarationSpecifier::ImportSpecifier(one)
                if one.imported.name() == "expect" && one.local.name != "expect")
        });
        let module = import.source.value.as_str();
        self.is_unread |= for_effect && module.starts_with('.')
            || renames_expect
            || ["process", "node:process"].contains(&module);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let name = match &call.callee {
            Expression::Identifier(name) => {
                if name.name == "expect" {
                    self.read.insert(name.span.start);
                }
                name.name.as_str()
            }
            callee => callee
                .as_member_expression()
                .and_then(MemberExpression::static_property_name)
                .unwrap_or_default(),
        };
        if ["before", "after", "around"]
            .iter()
            .any(|when| name.starts_with(when))
        {
            self.is_unread |= match call.arguments.first() {
                Some(Argument::ArrowFunctionExpression(hook)) => has_parameters(&hook.params),
                Some(Argument::FunctionExpression(hook)) => has_parameters(&hook.params),
                _ => false,
            };
        }
        if let Expression::StaticMemberExpression(member) = &call.callee
            && let Expression::Identifier(object) = &member.object
            && member.property.name == "extend"
            && object.name == "expect"
            && adds_other_matchers(call)
        {
            self.read.insert(object.span.start);
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        let property = member.property.name.as_str();
        match &member.object {
            Expression::Identifier(object)
                if object.name == "expect" && property != "extend"
                    || object.name == "process" && PROCESS_READS.contains(&property) =>
            {
                self.read.insert(object.span.start);
            }
            Expression::StaticMemberExpression(object) => {
                self.is_unread |= property == "extend" && object.property.name == "expect";
            }
            _ => {}
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.is_unread |= match name.name.as_str() {
            "arguments" => true,
            "expect" | "process" => !self.read.contains(&name.span.start),
            _ => false,
        };
    }
}

fn has_parameters(parameters: &FormalParameters<'_>) -> bool {
    !parameters.items.is_empty() || parameters.rest.is_some()
}

/// `expect.extend({ toBeFee() { .. } })`: every name is written, and none is
/// one of the `EQUALITIES`.
fn adds_other_matchers(call: &CallExpression<'_>) -> bool {
    let [Argument::ObjectExpression(matchers)] = call.arguments.as_slice() else {
        return false;
    };
    matchers.properties.iter().all(|matcher| match matcher {
        ObjectPropertyKind::ObjectProperty(matcher) => matcher
            .key
            .static_name()
            .is_some_and(|name| !EQUALITIES.contains(&name.as_ref())),
        ObjectPropertyKind::SpreadProperty(_) => false,
    })
}
