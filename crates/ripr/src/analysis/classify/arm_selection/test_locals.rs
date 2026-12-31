//! #21775: arm selection through the plain locals of a test. The owner pin's
//! syntax memo reads which owner call an assertion compares; this side only
//! asks whether that call's input takes the changed arm.

use super::super::OwnerPinSyntax;
use super::{ArmSelection, ArmSelector, ScrutineeBinding, owner_calls_in};
use crate::analysis::facts::{FunctionSummary, OracleFact, TestSummary};
use crate::analysis::rust_index::RustIndex;

impl ArmSelector {
    /// Keeps each related test's assertion that selects this arm once its
    /// locals are read as the values they hold.
    pub(in crate::analysis) fn with_test_locals<'a>(
        mut self,
        tests: impl IntoIterator<Item = &'a TestSummary>,
        syntax: &OwnerPinSyntax,
        index: &RustIndex,
        owner: Option<&FunctionSummary>,
    ) -> Self {
        let Some(owner) = owner else {
            return self;
        };
        let receiver_is_input = matches!(self.binding, ScrutineeBinding::Receiver);
        for test in tests {
            for assertion in &test.assertions {
                let expected_names = syntax
                    .compared_owner_call(test, assertion, &self.owner, receiver_is_input)
                    .filter(|compared| self.compared_call_selects(test, &compared.call))
                    .and_then(|compared| {
                        syntax.with_constant_names(
                            compared.expected_names,
                            test,
                            &self.owner,
                            &owner.file,
                            index,
                        )
                    });
                if let Some(expected_names) = expected_names {
                    self.local_selections.insert(
                        (
                            test.file.clone(),
                            test.start_line,
                            test.name.clone(),
                            assertion.line,
                            assertion.text.clone(),
                        ),
                        expected_names,
                    );
                }
            }
        }
        self
    }

    fn compared_call_selects(&self, test: &TestSummary, call: &str) -> bool {
        owner_calls_in(call, &self.owner, self.method, &self.local_roots, None)
            .into_iter()
            .filter(|read| read.span == (0, call.len()))
            .any(|read| {
                self.call_input_text(&read).is_some_and(|input| {
                    !self.input_import_ambiguous(test, &input)
                        && self.judge(&input) == ArmSelection::Selects
                })
            })
    }

    /// Whether `assertion` compares, through the test's plain locals, an
    /// owner call that selects this arm with a value of its own.
    /// `reaches_owner` answers whether a function, after the type it is
    /// named on, runs the owner: such a value moves with the arm.
    pub(in crate::analysis) fn locals_select(
        &self,
        test: &TestSummary,
        assertion: &OracleFact,
        reaches_owner: &dyn Fn(Option<&str>, &str) -> bool,
    ) -> bool {
        !self.local_selections.is_empty()
            && self
                .local_selections
                .get(&(
                    test.file.clone(),
                    test.start_line,
                    test.name.clone(),
                    assertion.line,
                    assertion.text.clone(),
                ))
                .is_some_and(|names| {
                    !names
                        .iter()
                        .any(|(ty, name)| reaches_owner(ty.as_deref(), name))
                })
    }
}
