#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::sync_callback_rejection_wait;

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
