<!-- section: Fixed -->
- Check: two concurrent runs on one project no longer make each other fail with
  a false "dangling or looping link" refusal when one run removes a staging file
  from `target/ripr` between ripr's metadata read and path resolution. Real
  dangling, looping, and workspace-escaping links under the default output tree
  are still refused. (#22436)