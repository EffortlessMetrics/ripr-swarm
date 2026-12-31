use super::*;

/// Reads the edit of the one line that holds `new`, whose old text had `old`
/// in its place.
fn is_free(source: &str, old: &str, new: &str) -> Result<bool, String> {
    let (at, text) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(new))
        .ok_or_else(|| format!("no line holds `{new}` in {source}"))?;
    Ok(changed_line_is_free_of_mocks(
        Path::new("src/m.tsx"),
        source,
        at + 1,
        &text.replacen(new, old, 1),
        text,
        &["./generateId".to_string()],
    ))
}

const HEAD: &str = "import generateId from './generateId';\nimport { join, Box } from './join';\nimport { useMemo } from 'react';\n";

fn read_all(cases: &[(&str, &str, &str)], expected: bool) -> Result<(), String> {
    for (body, old, new) in cases {
        let source = format!("{HEAD}{body}");
        assert_eq!(
            is_free(&source, old, new)?,
            expected,
            "`{old}` -> `{new}` in:\n{body}"
        );
    }
    Ok(())
}

#[test]
fn an_edit_that_uses_nothing_from_the_mock_is_free_of_it() -> Result<(), String> {
    read_all(
        &[
            // The reported shape: a carried sibling in the returned object.
            (
                "export function f(on: boolean) {\n  const id = generateId();\n  return { id, l: on ? 'yep' : 'no' };\n}\n",
                "'yes'",
                "'yep'",
            ),
            (
                "export const f = (n: number) => ({ id: generateId(), big: n > 10 });\n",
                "n >= 10",
                "n > 10",
            ),
            // Through a local and an import that does not reach the mock.
            (
                "export function f(n: number) {\n  const id = generateId();\n  const size = n * 3;\n  const label = join(size, 'px');\n  return [id, label];\n}\n",
                "n * 2",
                "n * 3",
            ),
            // The edit decides a branch that runs nothing carried.
            (
                "export function f(n: number) {\n  let size = 'small';\n  if (n > 10) {\n    size = 'big';\n  }\n  return { id: generateId(), size };\n}\n",
                "n >= 10",
                "n > 10",
            ),
            (
                "export function f(n: number) {\n  if (n > 10) {\n    return 'big';\n  }\n  return 'small';\n}\nexport const other = () => generateId();\n",
                "n >= 10",
                "n > 10",
            ),
            (
                "export function F({ on }: { on: boolean }) {\n  return <p id={generateId()}>{on ? 'yep' : 'no'}</p>;\n}\n",
                "'yes'",
                "'yep'",
            ),
            (
                "export function f(ns: number[]) {\n  const big = ns.filter((n) => n > 10);\n  return { id: generateId(), big };\n}\n",
                "n >= 10",
                "n > 10",
            ),
        ],
        true,
    )
}

#[test]
fn an_edit_the_mock_can_stand_in_for_keeps_the_limit() -> Result<(), String> {
    read_all(
        &[
            // The edit reads the mocked value, directly or through a local.
            (
                "export function f() {\n  return generateId() + 'b';\n}\n",
                "'a'",
                "'b'",
            ),
            (
                "export function f() {\n  const id = generateId();\n  const key = id.trim();\n  return { l: key + 'b' };\n}\n",
                "'a'",
                "'b'",
            ),
            (
                "function label() {\n  return generateId();\n}\nexport function f() {\n  return { l: `b${label()}` };\n}\n",
                "`a$",
                "`b$",
            ),
            // The old text did.
            (
                "export function f(n: number) {\n  return { l: String(n) };\n}\n",
                "generateId(n)",
                "String(n)",
            ),
            // The value goes into the mock.
            (
                "export function f(on: boolean) {\n  return generateId(on ? 'yep' : 'no');\n}\n",
                "'yes'",
                "'yep'",
            ),
            (
                "export function f(on: boolean) {\n  const l = on ? 'yep' : 'no';\n  return generateId(l);\n}\n",
                "'yes'",
                "'yep'",
            ),
            (
                "export function f(on: boolean) {\n  const l = on ? 'yep' : 'no';\n  const m = join(l);\n  return join(generateId(), m);\n}\n",
                "'yes'",
                "'yep'",
            ),
            // The mock decides whether the line runs, or can overwrite it.
            (
                "export function f(on: boolean) {\n  const id = generateId();\n  if (id) {\n    return on ? 'yep' : 'no';\n  }\n  return '';\n}\n",
                "'yes'",
                "'yep'",
            ),
            (
                "export function f(on: boolean) {\n  if (!generateId()) return '';\n  return on ? 'yep' : 'no';\n}\n",
                "'yes'",
                "'yep'",
            ),
            (
                "export function f(on: boolean) {\n  return { l: on ? 'yep' : 'no', ...generateId() };\n}\n",
                "'yes'",
                "'yep'",
            ),
            // The edit decides whether the mock runs.
            (
                "export function f(n: number) {\n  if (n > 10) {\n    return generateId();\n  }\n  return '';\n}\n",
                "n >= 10",
                "n > 10",
            ),
            (
                "export function f(n: number) {\n  if (n > 10) {\n    return '';\n  }\n  return generateId();\n}\n",
                "n >= 10",
                "n > 10",
            ),
            // The mock can change an object it is given.
            (
                "export function f(n: number) {\n  const box = { n };\n  generateId(box);\n  return box.n + 2;\n}\n",
                "+ 1",
                "+ 2",
            ),
            // A module loaded in place, and a value that is not followed.
            (
                "export function f(n: number) {\n  const g = require('./generateId');\n  return g(n) + 2;\n}\n",
                "+ 1",
                "+ 2",
            ),
            (
                "export function f(n: number, set: (n: number) => void) {\n  set(n + 2);\n}\n",
                "+ 1",
                "+ 2",
            ),
            (
                "export const f = useMemo((n: number) => n + 2);\n",
                "+ 1",
                "+ 2",
            ),
            ("export const f = 2;\n", "1", "2"),
        ],
        false,
    )
}

#[test]
fn a_mocked_component_around_the_edit_keeps_the_limit() -> Result<(), String> {
    let body = "export function F({ on }: { on: boolean }) {\n  return <Box><p>{on ? 'yep' : 'no'}</p></Box>;\n}\n";
    let source = format!("{HEAD}{body}");
    let read = |carrier: &str| {
        changed_line_is_free_of_mocks(
            Path::new("src/m.tsx"),
            &source,
            5,
            "  return <Box><p>{on ? 'yes' : 'no'}</p></Box>;",
            "  return <Box><p>{on ? 'yep' : 'no'}</p></Box>;",
            &[carrier.to_string()],
        )
    };
    assert!(read("./generateId"));
    assert!(!read("./join"));
    Ok(())
}

#[test]
fn a_line_that_is_not_the_one_in_the_file_keeps_the_limit() {
    let source = format!("{HEAD}export function f(n: number) {{\n  return n + 2;\n}}\n");
    let read = |line, old: &str, new: &str| {
        changed_line_is_free_of_mocks(
            Path::new("src/m.ts"),
            &source,
            line,
            old,
            new,
            &["./generateId".to_string()],
        )
    };
    assert!(read(5, "return n + 1;", "return n + 2;"));
    assert!(!read(5, "return n + 2;", "return n + 2;"));
    assert!(!read(5, "return n + 1;", "return n + 3;"));
    assert!(!read(4, "return n + 1;", "return n + 2;"));
    assert!(!read(50, "return n + 1;", "return n + 2;"));
}

/// The edited function takes a parameter that this file fills from the mock.
#[test]
fn an_edit_to_a_function_the_file_feeds_from_the_mock_keeps_the_limit() -> Result<(), String> {
    let edit = "function isBig(n: number) {\n  return n > 10;\n}\n";
    let arrow = "const isBig = (n: number) => n > 10;\n";
    let component = "function Row({ n }: { n: number }) {\n  return <b>{n > 10}</b>;\n}\n";
    let bodies = [
        format!("{edit}export const f = (xs: number[]) => xs.map(generateId).filter(isBig);\n"),
        format!("{arrow}export const f = (xs: number[]) => xs.map(generateId).filter(isBig);\n"),
        format!("{edit}export const f = () => isBig(generateId());\n"),
        format!(
            "{edit}export function f(xs: number[]) {{\n  const ids = xs.map(generateId);\n  return ids.filter((id) => isBig(id));\n}}\n"
        ),
        // Through a helper's own parameter.
        format!(
            "{edit}function twice(m: number) {{\n  return isBig(m * 2);\n}}\nexport const f = () => twice(generateId());\n"
        ),
        format!("{component}export const F = () => <Row n={{generateId()}} />;\n"),
    ];
    for body in &bodies {
        read_all(&[(body.as_str(), "n >= 10", "n > 10")], false)?;
    }
    // Controls: the file calls it with nothing from the mock.
    let free = [
        format!("{edit}export const f = (n: number) => [generateId(), isBig(n)];\n"),
        format!(
            "{component}export const F = () => <Row n={{3}} />;\nexport const g = generateId;\n"
        ),
    ];
    for body in &free {
        read_all(&[(body.as_str(), "n >= 10", "n > 10")], true)?;
    }
    Ok(())
}
