<!-- section: Fixed -->
- `ripr check` lists the files at `HEAD` once instead of starting `git` for every config file name it looks up. In a TypeScript monorepo with an uncommitted or ignored file, it started two processes for each directory and two more for each unresolved import; one check of Directus went from almost nine minutes to 33 seconds (#21358).
