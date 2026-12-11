# Fixture: python_owner_name_in_string_key

Spec: RIPR-SPEC-0238

## Given

`Box.render` returns `"string"` or `"other"` by the type of its argument. The
diff flips the type comparison. The only test calls `box.render("a")` and
throws the result away, then asserts `labels["render"] == "string"` on a dict
of its own whose key is spelled like the method. The test passes under both
versions.

## When

```bash
ripr check --root fixtures/python_owner_name_in_string_key/input --diff fixtures/python_owner_name_in_string_key/diff.patch
```

## Then

The changed comparison is `weakly_exposed`: the test reaches `render` on a
bound receiver, but its assertion reads a string key, not the method.

## Must Not

Read the method name inside a string literal, a keyword argument name or a
same-named local as a reference to the owner method (#19178), or stop
crediting an assertion that calls the method (`box.render("a") == "string"`).
