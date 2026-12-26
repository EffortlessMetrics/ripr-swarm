# Fixture: display_dispatch_callee_reach

Spec: RIPR-SPEC-0108

## Given

heck's shape: `transform` is called only from `impl fmt::Display for
AsKebab { fn fmt }`, and the public `to_kebab` reaches that `fmt` through
`AsKebab(s).to_string()`, which never spells `fmt`. An integration test pins
`to_kebab("AB")`. A second changed function, `unread`, is called only from the
inherent `AsKebab::shout_unused`, which nothing calls.

## When

```bash
cargo xtask fixtures display_dispatch_callee_reach
```

## Then

`transform` is related to `lowers_words` through the helper chain
`transform <- fmt <- to_kebab`: `to_kebab` is the one production function in
the file that formats an `AsKebab` (`AsKebab(s).to_string()`), so it is the
reach edge above `fmt`, which nothing spells. The edge carries reach only, so
the finding is not `no_static_path` and not `exposed` either. `unread` keeps
`no_static_path`: its only caller is an inherent method that nothing names.
The sibling fixture `display_dispatch_ambiguous_callers` covers two
formatting callers, where the chain stops at `fmt` and reach stays `weak`.

## Must Not

- Read `transform` as `exposed`: the dispatch hop forwards no value, so the
  test's exact pin on `to_kebab` is not a pin on `transform`.
- Relate a test to `unread`, or relate tests through a formatting caller in
  another file, a second formatting caller, or a nested uncalled `fn`.
