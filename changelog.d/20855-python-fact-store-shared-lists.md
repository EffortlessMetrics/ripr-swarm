<!-- section: Fixed -->
- The second `ripr check` on a large Python project now reuses every file it
  read in the first. The per-file cache stored lists that belong to a whole
  module again for each of its tests, so a project with large test files
  needed more cache than one run may write and the next runs read many files
  again. On pydantic-ai (3,548 Python files) the cache shrinks from 794 MB to
  463 MB, and the second run takes 17 s instead of 90 s. No finding changes
  (#20855).
