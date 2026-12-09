<!-- section: Fixed -->
- A Rust `return_value` finding no longer reads `exposed` when the asserted
  local was bound from the changed free function but then rewritten (a match
  arm, closure parameter, index write, destructuring assignment or mutating
  method call), was bound from a receiver-qualified same-name call
  (`other.tax(100)`), or came from a tuple-index or `match` initializer. A
  plain binding that is asserted unchanged keeps its credit (#17998).
