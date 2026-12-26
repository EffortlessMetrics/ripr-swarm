<!-- section: Fixed -->
- Rust: `ripr agent stub --write` no longer prints a `Next repair` command that is then refused. A repair starts from the committed test file and adds the test itself, so once the stub is in that file the output says to fill it in, run it and rerun `ripr check` on that project. JSON leaves out `next_repair` there (#20912).
