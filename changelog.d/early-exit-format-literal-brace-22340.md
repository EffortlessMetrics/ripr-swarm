<!-- section: Fixed -->

A compared string literal whose text contains `{` or `}` no longer reads as a whole-object equality merely because of those characters, so an early `return format!(..)` with escaped braces does not leave a later unreachable `call_deletion` row at `exposed` when the test pins only the early exit (`#22340`).