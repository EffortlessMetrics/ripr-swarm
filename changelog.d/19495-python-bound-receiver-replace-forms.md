<!-- section: Fixed -->
- Python checks no longer credit an assertion on a method the test replaced through the instance dict (`c.__dict__["add"] = f`, `vars(c)["add"] = f`), through a patch keyword (`patch.multiple(c, add=f)`), or with `setattr` and a name held in a variable; the finding stays `weakly_exposed` (#19495).
