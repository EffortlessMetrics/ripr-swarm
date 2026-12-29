<!-- section: Fixed -->
- `ripr diff` and `ripr pr-evidence` on an empty git range now name the range, claim no more than the diff they read (`ripr diff`: the analyzed root) and give a next step that can change the result, instead of telling the reader to check a `--diff` path they never passed. (#20513)
