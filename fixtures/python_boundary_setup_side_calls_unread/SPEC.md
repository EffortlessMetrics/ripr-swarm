# Fixture: python_boundary_setup_side_calls_unread

Spec: RIPR-SPEC-0028

## Given

Five owners in `src/retries.py` each change `retries < 0` to `retries <= 0`.
Each has a strong related test that calls it off the boundary
(`owner(2) == 2`), and a second test that reads a value computed by a call
the runner makes outside the test bodies with `owner(0)`:

- `tests/test_module_level.py`: module scope, `ZERO = module_level(0)`;
- `tests/test_setup_hook.py`: a unittest `setUp`, `self.zero = setup_hook(0)`;
- `tests/test_same_file_fixture.py`: a same-file pytest fixture;
- `tests/conftest_case/conftest.py`: a `conftest.py` fixture the test requests;
- `tests/body_and_fixture_case/`: one test that calls the owner off the
  boundary in its body and also requests a `conftest.py` fixture that calls
  it with `0` (the body call gives it a stronger relation, so the fixture is
  read on its own).

pytest passes all nine tests before the edit; after it, every file goes red
(a collection error, two `setUp` failures, three fixture errors) (#18246).

## When

`cargo xtask fixtures python_boundary_setup_side_calls_unread`

## Then

Each of the five findings is `weakly_exposed`, its reason names the code
outside the test bodies (or the fixture request), and it names no missing
discriminator and gets no repair card: the unread call may already sit on
the boundary.

```expected-classes
probe:src_retries.py:python_preview:12afe94b -> weakly_exposed
probe:src_retries.py:python_preview:f0c9e5e1 -> weakly_exposed
probe:src_retries.py:python_preview:9b67bcae -> weakly_exposed
probe:src_retries.py:python_preview:48234c32 -> weakly_exposed
probe:src_retries.py:python_preview:d9d8c794 -> weakly_exposed
```

## Must Not

Name `retries == 0` as a missing discriminator or emit a repair packet asking
for a boundary test the suite already has. RIPR-SPEC-0108 enforces the class
and `must_not_emit_repair_packet` independently of the generated goldens.
