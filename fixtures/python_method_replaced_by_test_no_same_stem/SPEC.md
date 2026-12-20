# Fixture: python_method_replaced_by_test_no_same_stem

Spec: RIPR-SPEC-0028

Governing issue: #19506.

## Given

`src/version.py` defines `Version.bump` as a static method.
`tests/test_version.py` has one test whose only mention of the method is the
store target `Version.bump = staticmethod(lambda n: 0)`. The test replaces
the method and never runs it. The file stems match.

## When

`cargo xtask fixtures python_method_replaced_by_test_no_same_stem`

## Then

Exactly one finding, `no_static_path`. Native `python -m pytest` passes on
the old and the new `bump`, because the changed line never runs.

## Must Not

Read the store target as a reference to the owner and relate the test by
file-name proximity (`same_stem`), which gave the finding `weakly_exposed`
reach it does not have. The RIPR-SPEC-0108 honesty corpus pins this negative.
