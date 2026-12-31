<!-- section: Changed -->
- The instructions `ripr init --agents` writes are shorter: one `ripr check`
  as a list of places to look, then break the changed lines in a copy and test
  what no test notices. The repeated check until `verify=complete` is gone: in 60
  runs on real pull requests it never got there and took the agent longer
  (#21275). Run `ripr init --agents <agent> --force` to refresh an existing
  block.
