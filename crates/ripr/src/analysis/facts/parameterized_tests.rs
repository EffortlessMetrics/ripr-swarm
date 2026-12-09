use super::{FunctionFact, FunctionSourceRole, RustIndex, TestFact};
use crate::analysis::extract::{arrow_row_oracles, extract_assertions, extract_literal_facts};
use crate::analysis::syntax::parser_oracles_for_function;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

type FunctionKey = (PathBuf, usize, usize, String);

pub(super) fn promote_explicit_test_case_functions(index: &mut RustIndex) {
    let mut known_tests = index.tests().iter().map(test_key).collect::<BTreeSet<_>>();
    let mut promoted = Vec::new();
    let mut flat_roles = Vec::new();
    let mut local_roles = Vec::new();
    for &id in &index.function_order {
        let function = &index.function_facts[id];
        if !is_explicit_test_case_function(function) {
            continue;
        }
        if !known_tests.insert(function_key(function)) {
            continue;
        }
        flat_roles.push((id, FunctionSourceRole::ParameterizedExpansion));
        promoted.push((id, test_fact(function)));
    }
    if promoted.is_empty() {
        return;
    }
    for (_, test) in promoted {
        let key = test_key(&test);
        let file_path = test.file.clone();
        let id = index.test_facts.allocate(test);
        index.test_order.push(id);
        let Some(file) = index.files.get_mut(&file_path) else {
            continue;
        };
        if let Some(&function_id) = file
            .functions
            .iter()
            .find(|&&function_id| function_key(&index.function_facts[function_id]) == key)
        {
            local_roles.push((function_id, FunctionSourceRole::ParameterizedExpansion));
        }
        if file
            .tests
            .iter()
            .all(|&existing| test_key(&index.test_facts[existing]) != key)
        {
            file.tests.push(id);
            file.tests.sort_by(|&left, &right| {
                let left = &index.test_facts[left];
                let right = &index.test_facts[right];
                left.start_line
                    .cmp(&right.start_line)
                    .then(left.end_line.cmp(&right.end_line))
                    .then(left.name.cmp(&right.name))
            });
        }
    }
    index.apply_function_roles(flat_roles, local_roles);
    let positions = index
        .functions()
        .iter()
        .enumerate()
        .map(|(position, function)| (function_key(function), position))
        .collect::<BTreeMap<_, _>>();
    index.test_order.sort_by_key(|&id| {
        positions
            .get(&test_key(&index.test_facts[id]))
            .copied()
            .unwrap_or(usize::MAX)
    });
}

fn is_explicit_test_case_function(function: &FunctionFact) -> bool {
    function
        .attrs
        .iter()
        .any(|attribute| is_explicit_test_case_attribute(attribute))
}

fn is_explicit_test_case_attribute(attribute: &str) -> bool {
    let compact = attribute
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    compact.starts_with("#[test_case(") || compact.starts_with("#[test_case::test_case(")
}

fn test_fact(function: &FunctionFact) -> TestFact {
    let mut literals = function.literals.clone();
    for attribute in function
        .attrs
        .iter()
        .filter(|attribute| is_explicit_test_case_attribute(attribute))
    {
        literals.extend(extract_literal_facts(attribute, function.start_line));
    }
    literals.make_mut().sort_by(|left, right| {
        left.line
            .cmp(&right.line)
            .then(left.value.cmp(&right.value))
    });
    literals.dedup_by(|left, right| left.line == right.line && left.value == right.value);

    TestFact {
        name: function.name.clone(),
        file: function.file.clone(),
        start_line: function.start_line,
        end_line: function.end_line,
        body: function.body.clone(),
        calls: function.calls.clone(),
        assertions: {
            let mut assertions = parser_oracles_for_function(&function.body, function.start_line)
                .unwrap_or_else(|| extract_assertions(&function.body, function.start_line));
            assertions.extend(arrow_row_oracles(
                &function.attrs,
                &function.body,
                function.start_line,
            ));
            assertions
        },
        literals,
        attrs: function.attrs.clone(),
        // #3727 Slice A: the promotion mirrors the source function's
        // parser-produced shadow facts — same body, same decisions.
        nested_fn_names: function.nested_fn_names.clone(),
        let_bindings: function.let_bindings.clone(),
        generated: None,
    }
}

fn function_key(function: &FunctionFact) -> FunctionKey {
    (
        function.file.clone(),
        function.start_line,
        function.end_line,
        function.name.clone(),
    )
}

fn test_key(test: &TestFact) -> FunctionKey {
    (
        test.file.clone(),
        test.start_line,
        test.end_line,
        test.name.clone(),
    )
}

#[cfg(test)]
mod tests;
