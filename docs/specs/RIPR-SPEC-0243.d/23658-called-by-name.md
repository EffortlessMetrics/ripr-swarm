# RIPR-SPEC-0243 addendum: a function that tests call by its name as text

**Rule 21b-2, extended (#23658).** Tests may keep the name of a function in a
table and call it through the object that holds it: `validator[options.name](..)`
with `{ name: 'isEmail' }`. No code names the function then. When the walk back
from a changed function finds no test, each exported object, and each module
taken as a whole, that holds the function is read again: a file that takes a
computed member of it, `x[name]`, counts together with a test file that has the
function's name there as a text of its own and is that file or imports it. The
finding reads `static_unknown` and names the test file. The rule relates no
test, credits no oracle and offers no repair.

It keeps `no_static_path` when the text is part of a longer one, when neither
the test file nor the file it imports checks anything, when the member is
written out (`x["other"]`), when the object does not hold the function, and when
the test file mocks a module on the way. A file that reaches the object through
a further file is not followed.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/caller_reach/by_name.rs`
  (`called_by_name`).
