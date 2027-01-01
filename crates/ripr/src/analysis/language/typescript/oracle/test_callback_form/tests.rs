#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::{sync_callback_rejection_wait, target_rejection_wait};

#[test]
fn the_registered_callback_decides_how_a_pasted_rejection_can_wait() {
    for (registration, expected) in [
        ("test('t', async () => { run(); })", None),
        ("it('t', async function () {}, 1000)", None),
        ("test('t', () => { run(); })", Some("return")),
        ("test('t', function () { run(); })", Some("return")),
        ("test('t', () => run())", Some("expression")),
        ("test('t', (t) => { t.is(run(), 1); })", Some("return")),
        (
            "test('t', ({ expect }) => { expect(run()); })",
            Some("return"),
        ),
        (
            "test.each(['a'])('t', (v) => { expect(run(v)); })",
            Some("return"),
        ),
        (
            "test('t', (done) => { run(); done(); })",
            Some("unavailable"),
        ),
        ("test('t', (finish) => run(finish))", Some("unavailable")),
        (
            "test.each([[1]])('t', (v, cb) => { cb(); })",
            Some("unavailable"),
        ),
        // A row table hands on its own values; a parameter past them is the
        // runner's `done`.
        (
            "test.each(['a'])('t', (v, finish) => { setTimeout(finish, 5); })",
            Some("unavailable"),
        ),
        (
            "test.each([['a', 1]])('t', (v, n) => { check(n); })",
            Some("return"),
        ),
        (
            "test.each([['a', 1]])('t', (v, n, finish) => { hand(finish); })",
            Some("unavailable"),
        ),
        (
            "test.each`\n a\n ${1}\n`('t', (row, finish) => { hand(finish); })",
            Some("unavailable"),
        ),
        (
            "test.each(rows)('t', (v, n) => { check(n); })",
            Some("return"),
        ),
        (
            "test.for(['a'])('t', (v, ctx) => { check(ctx); })",
            Some("return"),
        ),
        ("test('t', check)\nfunction check() {}", Some("return")),
        ("test('t', check)\nasync function check() {}", None),
        ("test('t', check)", Some("unavailable")),
    ] {
        assert_eq!(
            sync_callback_rejection_wait(registration),
            expected,
            "{registration}"
        );
    }
}

#[test]
fn an_async_test_keeps_the_related_assertions_completion_form() {
    for (oracle, expected) in [
        (Some("return expect(...).rejects.toThrow()"), "return"),
        (Some("expect(...).rejects.toThrow()"), "expression"),
        (Some("await expect(...).rejects.toThrow()"), "await"),
        (Some("expect(...).rejects.toBe(...)"), "await"),
        (Some("t.throwsAsync(...)"), "await"),
        (None, "await"),
    ] {
        assert_eq!(
            target_rejection_wait("test('t', async () => {})", oracle),
            expected,
            "{oracle:?}"
        );
    }
}
