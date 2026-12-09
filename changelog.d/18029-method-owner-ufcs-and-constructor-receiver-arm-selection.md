<!-- section: Fixed -->
- A repo match-arm seam of an inherent method now reads a UFCS call
  (`Window::rate(&w, "silver")`) and a constructor-call receiver
  (`Window::new(1).rate("silver")`) as selecting the arm its literal input
  names, when the receiver is a value of the owner's own impl type. A
  same-named method on another type, a longer method name, a foreign or
  redeclared type, and an input that selects another arm still leave the arm
  unread. A check helper that lends a literal to a method owner stays
  unread. Only the arm selection reads the UFCS form; related-test and
  owner-naming readings keep the `.method(` form alone (#18029).
