<!-- section: Changed -->
- Python `ripr check` finds the owner of each changed line without normalizing the path of every workspace owner first, which cut a warm check on pandas by about a sixth on a one-commit diff and a quarter on a ten-commit diff, with identical output (#12515).
