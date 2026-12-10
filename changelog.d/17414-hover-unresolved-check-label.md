<!-- section: Fixed -->
- Editor hover: a finding whose fix instruction is withheld because ripr
  did not resolve the exact missing check no longer reads "static
  limitation"; it says no bounded repair instruction is available and, when
  related tests are listed, to compare them with the changed behavior. A
  finding that names a static limit, or whose source is not a candidate
  edit target (for example deleted on the base side), keeps the old label
  (#17414).
