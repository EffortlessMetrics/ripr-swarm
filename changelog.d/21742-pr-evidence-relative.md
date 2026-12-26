<!-- section: Fixed -->
- `ripr pr-evidence` run from a subdirectory now keeps changes elsewhere
  in the repository in both the patch and file count when Git sets
  `diff.relative=true` (#21742).
  It checks paths relative to the selected workspace and names changes
  outside it. Incomplete evidence no longer gives a fast-only route in
  `ripr impacted-evidence` (#21811).
