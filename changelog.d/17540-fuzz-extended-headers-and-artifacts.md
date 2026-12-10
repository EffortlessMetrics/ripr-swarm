<!-- section: Internal / CI -->
- The in-process fuzz suite (`fuzz_inprocess`, run weekly by `fuzz.yml`)
  gains three properties from the 0.11 pre-release fuzz pass: git diffs with
  every extended-header section (rename, copy, mode, binary, new, deleted,
  symlink, submodule, quoted path), and structurally mutated
  `receipt check` and `gate evaluate --pr-guidance` JSON inputs. A seed test
  proves each unmutated seed reaches validation (#17540).
