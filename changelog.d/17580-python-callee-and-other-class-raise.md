<!-- section: Fixed -->
- A Python raise-message edit no longer reads `exposed` when its related
  tests pin only other raises. A `match=` pattern that fits neither message now
  counts as pinning a different raise even when that raise is in a callee, not
  a sibling in the same function (wcwidth `clip`). A `try` / `with` elsewhere
  in the function no longer blocks that reading. An assertion that expects
  only builtin classes the raise is not an instance of
  (`pytest.raises(IndexError, ...)` against a `raise ValueError(...)`) no
  longer credits the edit (python-semver `Version.parse`) (#17580).
