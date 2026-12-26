# Fixture: atomic_ordering_swap_strong_object_oracle

Spec: RIPR-SPEC-0108

## Given

Two atomic operations are edited only in a `std::sync::atomic::Ordering`
argument:

- a statement call, `self.inner.store(id, Ordering::SeqCst)` to
  `Ordering::Release`;
- a returned call, `self.inner.compare_exchange(0, id, Ordering::AcqRel, ..)
  .is_ok()` to `Ordering::Release` (#9080).

The reached tests assert the returned `bool` and the whole returned `Snapshot`
object with `assert!` and `assert_eq!`, which are strong oracles.

## When

The exact diff is analyzed through the current Rust producer.

## Then

Both edits stay `static_unknown`. On one thread, the returned and stored values
are the same under both orderings, so no assertion on them can observe the
change, and the strong oracles must not promote it.

## Must Not

- Report `exposed` because a strong value oracle is reached.
- Seed a call, effect or value family (including `return_value` for the
  returned call) for an edit confined to an atomic operation's ordering
  arguments (#9080).
