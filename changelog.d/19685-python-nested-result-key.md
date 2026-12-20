<!-- section: Fixed -->

- Python no longer credits an assertion that reads a sibling member below a changed key of a method result (`response["outer"]["b"]` after `"a"` changed) as exposing the change (#19685).
