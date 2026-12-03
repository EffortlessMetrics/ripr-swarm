<!-- section: Fixed -->
- Python preview: a changed class-body dunder binding such as `__bool__ = nonempty` -> `__bool__ = empty` no longer reads `exposed` from a strong test that never goes through the dunder. Unless a related test names the dunder or uses its protocol, it reports the `dynamic_dispatch` static limit (#16009).
