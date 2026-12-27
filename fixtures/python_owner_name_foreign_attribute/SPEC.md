# Fixture: python_owner_name_foreign_attribute

Spec: RIPR-SPEC-0238

## Given

`Box.render` returns `"string"` or `"other"` by the type of its argument. The
diff flips the type comparison. The only test calls `box.render("a")` and
throws the result away, then asserts `Label.render == "string"`, an attribute
of an unrelated class that happens to share the method's name. The test
passes under both versions.

## When

```bash
ripr check --root fixtures/python_owner_name_foreign_attribute/input --diff fixtures/python_owner_name_foreign_attribute/diff.patch
```

## Then

The changed comparison is `weakly_exposed`: the test reaches `render` on a
bound receiver, but its assertion reads another object's attribute.

## Must Not

Read `<other>.render` as the owner method because the test also calls
`render` on a `Box` (#19180), or stop crediting an assertion that calls the
method on the bound receiver (`box.render("a") == "string"`).
