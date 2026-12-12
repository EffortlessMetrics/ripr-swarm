<!-- section: Fixed -->
- `ripr check --diff FILE` without `--base` on a Python or TypeScript finding
  now says the run has no base to bind the `ripr agent repair --gap-id` start
  to and names `ripr check --base <base>` as the route, instead of claiming
  repair covers Rust files only or that the repair packet is incomplete
  (#17363).
