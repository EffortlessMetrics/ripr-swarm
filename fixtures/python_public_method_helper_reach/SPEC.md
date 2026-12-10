# Fixture: python_public_method_helper_reach

Spec: RIPR-SPEC-0201

## Given

`Gauge._clamp` caps a value at `self.limit`. Only the public `Gauge.show` calls it, through `self._clamp(value)`. `test_show_small` and `test_show_with_limit` import `Gauge` from `reach.gauge`, construct it and call `show`; `test_show_with_limit` also sets `gauge.limit`, an attribute the changed line reads through `self.`. `test_name` calls `Gauge.name`, which never reaches `_clamp`. `test_other_show` calls `show` on a same-named `Gauge` imported from `other.gauge`. `test_show_patched` replaces `Gauge._clamp` with `monkeypatch.setattr` before calling `show`. `test_show_keyword` calls `show(value=3)`, passing the changed line's `value` parameter by keyword.

## When

`_clamp` changes `value > self.limit` to `value >= self.limit` (#18345).

## Then

One `weakly_exposed` finding whose related tests are the three `show` tests, related through the reach-only `helper_owner_call` relation (`Gauge.show calls _clamp`). `test_show_keyword` leads (the #15292 keyword preference takes precedence), then `test_show_with_limit`, which names `limit`, before `test_show_small`, although it sorts after it by name and file position.

## Must Not

Relate `test_name`, `test_other_show` or `test_show_patched`, credit an oracle through the helper rows, or report `exposed`.
