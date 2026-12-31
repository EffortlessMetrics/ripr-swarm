# RIPR-SPEC-0243 addendum: a part added to a condition

**Advice only (#20744).** When one line replaces one line and the edit adds or
drops one `&&` or `||` operand in the test of an `if`, a `while` or a
conditional, a `weakly_exposed` finding names that operand and says on which
input it decides: true with every part joined to it by `||` false, or false with
every part joined to it by `&&` true. It does not call the rest of the condition
a fallback operand (#15285), since an input that only makes the rest false gives
the same result on both versions. ripr does not say that the input is missing:
the condition may read a value that the function works out itself, and a test
may already pass it.

In these places it replaces the shorter "only adds or drops the operand" message
(#20455), which says that no test passes such an input. A changed comparison
without an added or dropped operand keeps the message that names its boundary.
The class, the credit and the repair packet do not change.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/dropped_operand_guard.rs::ConditionPart`
  reads the edit and words the message; `classifier.rs` uses it for a strong
  oracle whose observation is not confirmed.
