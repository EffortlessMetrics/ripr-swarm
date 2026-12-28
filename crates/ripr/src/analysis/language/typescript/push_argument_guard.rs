//! A length pin cannot distinguish the value appended by a single push, and a
//! check that cannot reach a value written to an argument does not see it.
use super::callback_argument::{Blind, CallbackChange};
use super::one_value_check::{OneValueMiss, SingleValueReach};
use super::unseen_write::{Unseen, UnseenWrite};
use super::*;
use std::collections::HashMap;

struct PushTestWitness {
    binding: String,
    input: String,
    // Keyed by the extractor's original literal spelling, values are decoded
    // by the same parser used for the input string.
    expected_values: HashMap<String, String>,
}

#[derive(Default)]
pub(crate) struct PushArgumentFacts {
    tests: HashMap<*const TypeScriptTest, PushTestWitness>,
    unseen_write: UnseenWrite,
    single_value: SingleValueReach,
    /// The tests that pass with either version of a changed callback argument.
    callback_blind: HashMap<*const TypeScriptTest, Blind>,
}

/// What a finding says when these facts withheld an exact assertion.
pub(crate) struct WithheldWording {
    pub(crate) missing: &'static str,
    pub(crate) observed: &'static str,
    pub(crate) discriminated: &'static str,
    pub(crate) next_step: &'static str,
}

const PUSH_WORDING: WithheldWording = WithheldWording {
    missing: "The available evidence does not establish discrimination of the changed appended value; use an input changed by the edit and assert the appended element.",
    observed: "An exact assertion was extracted, but this evidence does not establish discrimination of the changed appended value.",
    discriminated: "TypeScript preview: this evidence does not establish discrimination of the changed appended value; use an input changed by the edit and assert the appended element.",
    next_step: "TypeScript preview advisory: use an input changed by the edit and assert the appended element; no actionable repair packet is emitted.",
};

const KEYED_WORDING: WithheldWording = WithheldWording {
    missing: "The related test reads another key than the one the changed call writes, so it passes with the old and the new code; check the value under the changed key.",
    observed: "An exact assertion was extracted, but it reads another key than the one the changed call writes.",
    discriminated: "TypeScript preview: the exact assertion reads another key than the one the changed call writes; check the value under the changed key.",
    next_step: "TypeScript preview advisory: check the value under the key the changed call writes; no actionable repair packet is emitted.",
};

const ON_THE_WAY_WORDING: WithheldWording = WithheldWording {
    missing: "The related test checks for one value that most inputs give, which says little about a line on the way there; add an input whose outcome changes when this line is wrong.",
    observed: "An exact assertion was extracted, but the one value it checks for says little about this line.",
    discriminated: "TypeScript preview: the exact assertion checks for one value that most inputs give; add an input whose outcome changes when this line is wrong.",
    next_step: "TypeScript preview advisory: add an input whose outcome changes when this line is wrong; no actionable repair packet is emitted.",
};

const SAME_VALUE_WORDING: WithheldWording = WithheldWording {
    missing: "The input of the related test gives the same value with the old and the new code; add an input on which they differ.",
    observed: "An exact assertion was extracted, but its input gives the same value with the old and the new code.",
    discriminated: "TypeScript preview: the exact assertion's input gives the same value with the old and the new code; add an input on which they differ.",
    next_step: "TypeScript preview advisory: add an input on which the old and the new code differ; no actionable repair packet is emitted.",
};

const UNKNOWN_VALUE_WORDING: WithheldWording = WithheldWording {
    missing: "The related test checks for one value that most inputs give, and nothing shows that its input gives another value with the old code; add an input on which the old and the new code differ.",
    observed: "An exact assertion was extracted, but nothing shows that its input gives another value with the old code.",
    discriminated: "TypeScript preview: the exact assertion checks for one value that most inputs give, and nothing shows that the old code gives another one; add an input on which they differ.",
    next_step: "TypeScript preview advisory: add an input on which the old and the new code differ; no actionable repair packet is emitted.",
};

const SIZE_WORDING: WithheldWording = WithheldWording {
    missing: "The related test checks how many values there are, and that is the same with the old and the new code; check the value the changed call writes.",
    observed: "An exact assertion was extracted, but it reads a size the change does not move.",
    discriminated: "TypeScript preview: the exact assertion reads a size the change does not move; check the value the changed call writes.",
    next_step: "TypeScript preview advisory: check the value the changed call writes; no actionable repair packet is emitted.",
};

const ELEMENT_WORDING: WithheldWording = WithheldWording {
    missing: "The related test reads an element that was there before the changed call, so it passes with the old and the new code; check the element the changed call adds.",
    observed: "An exact assertion was extracted, but it reads an element that was there before the changed call.",
    discriminated: "TypeScript preview: the exact assertion reads an element that was there before the changed call; check the element the changed call adds.",
    next_step: "TypeScript preview advisory: check the element the changed call adds; no actionable repair packet is emitted.",
};

const ELSEWHERE_WORDING: WithheldWording = WithheldWording {
    missing: "The related test does not check the object the changed call writes to, so it passes with the old and the new code; check the written value on that object.",
    observed: "An exact assertion was extracted, but it does not read the object the changed call writes to.",
    discriminated: "TypeScript preview: the exact assertion does not read the object the changed call writes to; check the written value on that object.",
    next_step: "TypeScript preview advisory: check the written value on the object the changed call writes to; no actionable repair packet is emitted.",
};

const CALLBACK_WORDING: WithheldWording = WithheldWording {
    missing: "The related test does not check the argument the changed call hands to its callback, so it passes with the old and the new code; check that argument.",
    observed: "An exact assertion was extracted, but it does not read the argument the changed call hands to its callback.",
    discriminated: "TypeScript preview: the exact assertion does not read the argument the changed call hands to its callback; check that argument.",
    next_step: "TypeScript preview advisory: check the argument the changed call hands to its callback; no actionable repair packet is emitted.",
};

impl PushArgumentFacts {
    pub(crate) fn read(
        old: Option<&str>,
        owner: &TypeScriptOwner,
        candidates: &[TypeScriptRelatedCandidate<'_>],
    ) -> Self {
        let Some(old) = old else {
            return Self::default();
        };
        let Some(source) = owner.source_text.as_deref() else {
            return Self::default();
        };
        // Avoid parsing the owner for unrelated side-effect changes.
        if !old.contains("push") || !source.contains("toUpperCase") {
            return Self::default();
        }
        let source = source
            .trim()
            .strip_prefix("export ")
            .unwrap_or(source.trim());
        let old = old.trim().to_owned();
        let parameters = owner.params.clone();
        if owner.arity != Some(2) || parameters.len() != 2 {
            return Self::default();
        }
        let positions =
            super::parse::parse_on_worker(&owner.file, source, move |_, source, allocator| {
                let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
                if !parsed.errors.is_empty() || parsed.program.body.len() != 1 {
                    return None;
                }
                let Statement::FunctionDeclaration(function) = &parsed.program.body[0] else {
                    return None;
                };
                if function.r#async
                    || function.generator
                    || function
                        .params
                        .items
                        .iter()
                        .any(|p| p.initializer.is_some())
                {
                    return None;
                }
                let body = function.body.as_ref()?;
                let [statement] = body.statements.as_slice() else {
                    return None;
                };
                let new = statement_call(statement)?;
                let old_parsed = Parser::new(allocator, &old, SourceType::ts()).parse();
                if !old_parsed.errors.is_empty() || old_parsed.program.body.len() != 1 {
                    return None;
                }
                let old = statement_call(&old_parsed.program.body[0])?;
                let (old_receiver, old_argument) = push(old)?;
                let (new_receiver, new_argument) = push(new)?;
                if old_receiver != new_receiver {
                    return None;
                }
                let Expression::Identifier(old_arg) = old_argument else {
                    return None;
                };
                let Expression::CallExpression(upper) = new_argument else {
                    return None;
                };
                if upper.optional || !upper.arguments.is_empty() {
                    return None;
                }
                let Expression::StaticMemberExpression(member) = &upper.callee else {
                    return None;
                };
                if member.optional
                    || member.property.name != "toUpperCase"
                    || identifier(&member.object) != Some(old_arg.name.as_str())
                {
                    return None;
                }
                Some((
                    parameters.iter().position(|p| p == old_receiver)?,
                    parameters.iter().position(|p| p == old_arg.name.as_str())?,
                ))
            })
            .ok()
            .flatten();
        let Some((receiver, value)) = positions else {
            return Self::default();
        };
        if receiver == value {
            return Self::default();
        }
        let tests = candidates
            .iter()
            .filter_map(|candidate| {
                if candidate.relation != TypeScriptRelationKind::DirectOwnerCall {
                    return None;
                }
                let test = candidate.test;
                if test
                    .member_replacements_in_file
                    .iter()
                    .any(|name| name == "*" || name == "push" || name == "toUpperCase")
                {
                    return None;
                }
                if ["expect", "test"].iter().any(|name| {
                    test.written_locals_in_file
                        .iter()
                        .any(|written| written == name)
                        || test
                            .scope_bindings
                            .iter()
                            .any(|binding| binding.name == *name && !binding.file_level)
                }) {
                    return None;
                }
                let framework = ["vitest", "@jest/globals"].into_iter().find(|framework| {
                    // Keep the registration and assertion in the same framework;
                    // independently trusted imports can still be a mixed pair.
                    ["expect", "test"].iter().all(|name| {
                        test.imports_in_file.iter().any(|import| {
                            import.source == *framework
                                && import.local == *name
                                && import.imported.as_deref() == Some(*name)
                        })
                    })
                })?;
                let witness = test_binding(
                    test,
                    &owner.name,
                    receiver,
                    value,
                    framework == "@jest/globals",
                )?;
                Some((test as *const TypeScriptTest, witness))
            })
            .collect();
        Self {
            tests,
            unseen_write: UnseenWrite::default(),
            single_value: SingleValueReach::default(),
            callback_blind: HashMap::new(),
        }
    }

    /// The same facts with what the changed call writes.
    pub(crate) fn with_unseen_write(
        mut self,
        old: Option<&str>,
        new: &str,
        owner: &TypeScriptOwner,
    ) -> Self {
        self.unseen_write = UnseenWrite::read(old, new, owner);
        self
    }

    /// The same facts with the tests that cannot see a changed argument of a
    /// callback.
    pub(crate) fn with_callback_argument(
        mut self,
        old: Option<&str>,
        new: &str,
        before: &super::OldOwner,
        owner: &TypeScriptOwner,
        candidates: &[TypeScriptRelatedCandidate<'_>],
    ) -> Self {
        if let Some(change) = CallbackChange::read(old, new, before, owner) {
            self.callback_blind = candidates
                .iter()
                .filter_map(|candidate| {
                    Some((
                        candidate.test as *const TypeScriptTest,
                        change.blind(candidate.test)?,
                    ))
                })
                .collect();
        }
        self
    }

    /// The same facts with what a check for one value says about the line.
    pub(crate) fn with_single_value(
        mut self,
        family: &ProbeFamily,
        line: usize,
        old: Option<&str>,
        new: &str,
        owner: &TypeScriptOwner,
        workspace_root: Option<&Path>,
    ) -> Self {
        self.single_value = SingleValueReach::read(family, line, old, new, owner, workspace_root);
        self
    }

    /// The words for the first withheld exact assertion.
    pub(crate) fn wording(
        &self,
        candidates: &[TypeScriptRelatedCandidate<'_>],
    ) -> &'static WithheldWording {
        let blind = candidates.iter().find_map(|candidate| {
            self.callback_blind
                .get(&(candidate.test as *const TypeScriptTest))
        });
        match blind {
            None => {}
            Some(Blind::SameValue) => return &SAME_VALUE_WORDING,
            Some(Blind::NotRead) => return &CALLBACK_WORDING,
        }
        let exact = || {
            candidates.iter().flat_map(|candidate| {
                candidate
                    .test
                    .assertions
                    .iter()
                    .filter(|assertion| {
                        assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                    })
                    .map(|assertion| (candidate.test, assertion))
            })
        };
        let unseen =
            exact().find_map(|(test, assertion)| self.unseen_write.missed_by(test, assertion));
        match unseen {
            None => {}
            Some(Unseen::OtherKey) => return &KEYED_WORDING,
            Some(Unseen::Size) => return &SIZE_WORDING,
            Some(Unseen::OtherElement) => return &ELEMENT_WORDING,
            Some(Unseen::Elsewhere) => return &ELSEWHERE_WORDING,
        }
        let one_value =
            exact().find_map(|(test, assertion)| self.single_value.missed_by(test, assertion));
        match one_value {
            None => &PUSH_WORDING,
            Some(OneValueMiss::OnTheWay) => &ON_THE_WAY_WORDING,
            Some(OneValueMiss::SameValue) => &SAME_VALUE_WORDING,
            Some(OneValueMiss::Unknown) => &UNKNOWN_VALUE_WORDING,
        }
    }

    /// Whether `assertion` checks the arguments of a mock, in a test that cannot
    /// see the changed argument of the callback.
    pub(crate) fn withholds_payload(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
    ) -> bool {
        assertion.mock_payload.is_some()
            && self
                .callback_blind
                .contains_key(&(test as *const TypeScriptTest))
    }

    /// Return true when this bounded witness cannot attribute the assertion to
    /// the appended value. Both rank and sink observation use this decision.
    pub(crate) fn withhold(&self, test: &TypeScriptTest, assertion: &TypeScriptAssertion) -> bool {
        // A looser check says nothing exact, and keeps its own name.
        let exact = assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
            || assertion.loose_number_expected
            || matches!(assertion.oracle_kind, OracleKind::MockExpectation);
        if exact
            && self
                .callback_blind
                .contains_key(&(test as *const TypeScriptTest))
            || self.unseen_write.missed_by(test, assertion).is_some()
            || self.single_value.missed_by(test, assertion).is_some()
        {
            return true;
        }
        let Some(witness) = self.tests.get(&(test as *const TypeScriptTest)) else {
            return false;
        };
        let observed = assertion
            .observed_expression
            .as_deref()
            .unwrap_or("")
            .trim();
        let expected = assertion
            .expected_value_or_variant
            .as_deref()
            .and_then(|spelling| witness.expected_values.get(spelling));
        let upper = witness.input.to_ascii_uppercase();
        observed != format!("{}[0]", witness.binding)
            || upper == witness.input
            || !expected.is_some_and(|value| value == &witness.input || value == &upper)
    }
}

fn statement_call<'s, 'a>(
    statement: &'s Statement<'a>,
) -> Option<&'s oxc_ast::ast::CallExpression<'a>> {
    let Statement::ExpressionStatement(statement) = statement else {
        return None;
    };
    match &statement.expression {
        Expression::CallExpression(call) if !call.optional => Some(call),
        _ => None,
    }
}
fn identifier<'s, 'a>(expression: &'s Expression<'a>) -> Option<&'s str> {
    match expression {
        Expression::Identifier(id) => Some(id.name.as_str()),
        _ => None,
    }
}
fn push<'s, 'a>(
    call: &'s oxc_ast::ast::CallExpression<'a>,
) -> Option<(&'s str, &'s Expression<'a>)> {
    if call.optional || call.arguments.len() != 1 {
        return None;
    }
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    if member.optional || member.property.name != "push" {
        return None;
    }
    Some((
        identifier(&member.object)?,
        call.arguments.first()?.as_expression()?,
    ))
}

fn test_binding(
    test: &TypeScriptTest,
    owner: &str,
    receiver: usize,
    value: usize,
    require_jest_registration: bool,
) -> Option<PushTestWitness> {
    let owner = owner.to_owned();
    let only_replaced = test
        .member_replacements_in_file
        .iter()
        .any(|name| name == "only");
    super::parse::parse_on_worker(&test.file, &test.body_text, move |_, source, allocator| {
        let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
        if !parsed.errors.is_empty() || parsed.program.body.len() != 1 { return None }
        let registration = statement_call(&parsed.program.body[0])?;
        // An unused import cannot authenticate a mixed-runner registration.
        // Admit only the imported Jest binding or its unmodified `only` member.
        // Preserve the existing Vitest registration readings.
        if require_jest_registration && identifier(&registration.callee) != Some("test") {
            let Expression::StaticMemberExpression(member) = &registration.callee else { return None };
            if member.optional || member.property.name != "only" || identifier(&member.object) != Some("test")
                || only_replaced
                || !matches!(registration.arguments.first(), Some(Argument::StringLiteral(_))) { return None }
            // A literal timeout cannot run user code before registration. Do not
            // admit computed timeouts or additional arguments with side effects.
            let inert_timeout = match registration.arguments.as_slice() {
                [_, _] => true,
                [_, _, Argument::NumericLiteral(timeout)] => {
                    timeout.value.is_finite() && (0.0..=2_147_483_647.0).contains(&timeout.value)
                }
                _ => false,
            };
            if !inert_timeout { return None }
        }
        let Some(Argument::ArrowFunctionExpression(callback)) = registration.arguments.get(1) else { return None };
        if callback.r#async || callback.expression || !callback.params.items.is_empty() || callback.params.rest.is_some() { return None }
        let statements = callback.body.statements.as_slice();
        if statements.len() < 3 { return None }
        let Statement::VariableDeclaration(decl) = &statements[0] else { return None };
        if decl.kind != oxc_ast::ast::VariableDeclarationKind::Const || decl.declarations.len() != 1 { return None }
        let decl = &decl.declarations[0];
        let binding = super::owners::binding_identifier_name(&decl.id)?;
        if !matches!(&decl.init, Some(Expression::ArrayExpression(array)) if array.elements.is_empty()) { return None }
        let call = statement_call(&statements[1])?;
        if call.arguments.len() != 2 || identifier(&call.callee) != Some(owner.as_str()) || !matches!(call.arguments.get(receiver), Some(Argument::Identifier(id)) if id.name == binding) || !matches!(call.arguments.get(value), Some(Argument::StringLiteral(_))) { return None }
        // All remaining statements must be plain expect(...).toBe(literal).
        // Preserve OXC-decoded strings with their original source spellings,
        // which are how extracted assertions identify matcher arguments.
        let mut expected_values = HashMap::new();
        for statement in &statements[2..] {
            let outer = statement_call(statement)?;
            let Expression::StaticMemberExpression(member) = &outer.callee else { return None };
            if member.optional || member.property.name != "toBe" || outer.arguments.len() != 1 || !matches!(outer.arguments.first(), Some(Argument::StringLiteral(_) | Argument::NumericLiteral(_))) { return None }
            if let Some(Argument::StringLiteral(literal)) = outer.arguments.first() {
                let span = literal.span();
                let spelling = source.get(span.start as usize..span.end as usize)?.trim();
                expected_values.insert(spelling.to_owned(), literal.value.to_string());
            }
            let Expression::CallExpression(expect) = &member.object else { return None };
            if expect.optional || identifier(&expect.callee) != Some("expect") || expect.arguments.len() != 1 { return None }
            // No assertion may evaluate a call or mutate state before another assertion.
            let inert = match expect.arguments.first() {
                Some(Argument::NumericLiteral(_) | Argument::StringLiteral(_)) => true,
                Some(Argument::StaticMemberExpression(member)) => !member.optional && identifier(&member.object) == Some(binding) && member.property.name == "length",
                Some(Argument::ComputedMemberExpression(member)) => !member.optional && identifier(&member.object) == Some(binding) && matches!(&member.expression, Expression::NumericLiteral(_)),
                _ => false,
            };
            if !inert { return None }
        }
        let Some(Argument::StringLiteral(input)) = call.arguments.get(value) else { return None };
        if !input.value.is_ascii() { return None }
        Some(PushTestWitness { binding: binding.to_owned(), input: input.value.to_string(), expected_values })
    }).ok().flatten()
}
