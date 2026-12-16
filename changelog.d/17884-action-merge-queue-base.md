<!-- section: Fixed -->
- The `ripr-check` Action compares a `merge_group` run with the commit the
  merge queue group was built on, instead of the default branch. A queue
  that targets another branch, such as a release branch with backports, no
  longer has those earlier commits reported on every queued pull request
  (#17884).
