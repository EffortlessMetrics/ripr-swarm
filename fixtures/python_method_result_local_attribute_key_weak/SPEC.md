# Fixture: python_method_result_local_attribute_key_weak

Spec: RIPR-SPEC-0238

Additional contract: #18742 (selector namespaces); RIPR-SPEC-0108 (honesty corpus).

## Given

`View.payload_for` builds a `Payload`, a `dict` subclass that also carries attributes. It stores the key `out["code"] = 7` and the attribute `out.code`. The edit changes the attribute from `20` to `30`. The test binds `response = View().payload_for(500)` and asserts only `response["code"] == 7`, the string key the edit does not change. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the attribute `code` and the string key `"code"` are different members, so the comparison does not read the changed value.

```expected-classes
probe:app_view.py:python_preview:3169c688 -> weakly_exposed
```

## Must Not

- Credit a string-key read for a change to the attribute of the same name.
