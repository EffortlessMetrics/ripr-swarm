<!-- section: Fixed -->
- Python preview: an assertion on a string that merely spells the changed
  function or method name (`labels["render"] == "string"`), on a keyword
  argument with that name, or on a same-named local no longer reads as a
  check of that function. Such changes now read `weakly_exposed` instead of
  `exposed`; assertions that call the function keep their credit (#19178).
