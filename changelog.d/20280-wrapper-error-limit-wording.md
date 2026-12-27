<!-- section: Fixed -->
- The `wrapper_error_binding_unresolved` limit no longer describes a "boxed
  wrapper" conversion when the changed `map_err` closure builds a named error
  variant directly. The gloss and its next step now name the error conversion
  without claiming boxing or `Into::into`. (#20280)
