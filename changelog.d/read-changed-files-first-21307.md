<!-- section: Fixed -->
- TypeScript and Python: on a repository larger than the 64 MiB read budget, `ripr check` now reads the changed files, their tests and their neighbours first. Before, files were read in path order, so the changed file could go unread and the run reported no finding for the change (#21307).
