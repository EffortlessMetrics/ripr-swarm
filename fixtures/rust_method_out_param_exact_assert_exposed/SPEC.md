# Fixture: rust_method_out_param_exact_assert_exposed

Spec: RIPR-SPEC-0108

Additional contract: #17496; #17412 (real-repo honesty pairs, batch 2).

## Given

`Filler::fill(&self, n, out: &mut Vec<u32>)` pushes `n + 1`; the edit pushes
`n + 2`. The test calls `Filler.fill(4, &mut v)` and asserts `assert_eq!(v,
vec![5])`.

## When

Analyze the committed change in `diff.patch`.

## Then

Both findings are `exposed`: an exact read of the out-parameter after a method
call. #17496 tracks the free-function form of the same body and test, which
reads `weakly_exposed` today; a fix must keep this method control exposed.

The honesty corpus holds this as a `must_stay_exposed` control. Its paired
fixture `rust_free_fn_out_param_nonempty_assert_weak` is the other half of the
case.

## Must Not

- Downgrade an exact assertion on an out-parameter the method writes.
- Infer a runtime mutation result from static evidence.
