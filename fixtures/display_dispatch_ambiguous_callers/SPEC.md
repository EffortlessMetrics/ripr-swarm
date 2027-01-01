# Fixture: display_dispatch_ambiguous_callers

Spec: RIPR-SPEC-0108

## Given

The `display_dispatch_callee_reach` workspace with a second public function,
`kebab_line`, that formats an `AsKebab` with `format!("{}\n", ..)`. Two
production functions now dispatch to `fmt`, so the reach edge above `fmt` has
no single caller and the helper chain for `transform` stops at `fmt`.

## When

```bash
cargo xtask fixtures display_dispatch_ambiguous_callers
```

## Then

`transform` has no related test, yet it is not `no_static_path`: its chain
caller `fmt` is a method of a foreign trait that a test may run through
formatting without naming it, so reach is `weak` ("No test is seen calling
fmt, which calls transform"). `unread`, called only from an inherent method
nothing names, keeps `no_static_path`.

## Must Not

- Relate `lowers_words` (or any test) to `transform` through either of the
  two formatting callers, or credit an oracle for it.
- Turn `unread` into anything but `no_static_path`.
