# Fixture: owner_pin_unshown_old_owner

Spec: RIPR-SPEC-0197

## Given

The diff of `owner_pin_guard_and_tail_mixed_pin` also adds an unrelated guard
(`if a > 100 { return Err(2); }`). The diff no longer pairs every added line of
the owner with a removed one, so it does not show the whole old owner. The
related test again pins `Ok(10)`, which neither version returns at `owner(9)`.

## When

```bash
ripr check --root fixtures/owner_pin_unshown_old_owner/input \
           --diff fixtures/owner_pin_unshown_old_owner/diff.patch --mode fast
```

## Then

`ripr` must NOT read the changed `Ok(a - 1)` tail as `exposed`. The neither-version
check, the gate's only refusal, cannot be formed from one version of each line,
so the pin is refused rather than credited, and the finding stays
`weakly_exposed`. An honest pin on such a diff is refused too: a missed credit is
the safe direction.

## Must Not

- Drop the closed reading and credit the pin because the old owner is not shown.
- Use mutation-runtime outcome vocabulary.
