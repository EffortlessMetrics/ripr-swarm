#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::local_identifier_declared_in_test_body;

#[test]
fn same_line_declarations_shadow_like_multiline_ones() -> Result<(), String> {
    let shadows = [
        "() => { function f(n) { return false; } expect(f(100)).toBe(false); }",
        "() => { let f = (n) => false; expect(f(100)).toBe(false); }",
        "() => { const f = function(n) { return false; }; expect(f(100)).toBe(false); }",
        "() => { const a = 1; const f = () => false; expect(f(100)).toBe(false); }",
        "() => {\n  function f(n) {\n return false; }\n  expect(f(100)).toBe(false);\n}",
        // A same-line block comment keeps the statement position.
        "() => { const a = 1; /* note */ const f = () => false; expect(f(100)).toBe(false); }",
        "() => { /* a\n b */ /* c */ const f = () => false; expect(f(100)).toBe(false); }",
    ];
    for body in shadows {
        if !local_identifier_declared_in_test_body(body, "f") {
            return Err(format!("expected a shadow of f in: {body}"));
        }
    }
    Ok(())
}

#[test]
fn same_line_declaration_in_another_block_or_name_does_not_shadow() -> Result<(), String> {
    let clear = [
        // Declared in a sibling block that closed before the use.
        "() => { { function f() { return 1; } } expect(f(100)).toBe(true); }",
        // A different name sharing a prefix.
        "() => { function fx(n) { return false; } expect(f(100)).toBe(true); }",
        // A comma expression after the statement is not a declarator.
        "() => { const a = 1; void 0, f(100); expect(f(100)).toBe(90); }",
        // The name only appears as a member and in a string.
        "() => { const o = { f: 1 }; expect(f(100)).toBe(true); const s = 'function f()'; }",
    ];
    for body in clear {
        if local_identifier_declared_in_test_body(body, "f") {
            return Err(format!("unexpected shadow of f in: {body}"));
        }
    }
    Ok(())
}
