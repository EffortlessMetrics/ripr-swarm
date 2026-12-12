<!-- section: Internal / CI -->
- The `merge-ready` admission run now requires a green `Focused Tests` run with
  filter `all()` covering the changed packages on the exact admitted head, so
  a failing test is caught before enqueue instead of ejecting the queue entry
  and rebuilding every entry behind it (#17709).
