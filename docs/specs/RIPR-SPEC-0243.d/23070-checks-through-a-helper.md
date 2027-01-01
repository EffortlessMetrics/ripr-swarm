# RIPR-SPEC-0243 addendum: a test file that checks only through a helper

**Amends the caller-reach rule (#21293) for #23070.** That rule leaves out a test
file when ripr reads no assertion directly in any of its tests. Such a file
counts all the same when

- it spells `expect(` outside the bodies of its tests, as in
  `function check(..) { expect(..) }`, or spells `assert` anywhere; or
- it imports a project module that spells `expect(`.

Which test runs the helper is still decided for each test by the caller-reach
rule: a skipped test, one that never calls the helper, and one whose use of the
changed function lies elsewhere do not count. An `expect(` in the body of a test
that ripr read and found not to run (`expect(() => f(1)).toBe(3)`, or an unused
inner function) is no helper. The finding says that ripr cannot tell; the rule
credits nothing.
