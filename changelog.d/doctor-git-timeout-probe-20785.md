<!-- section: Fixed -->
- `ripr doctor` and `ripr explain` now bound their uncommitted-changes check by `RIPR_GIT_TIMEOUT`. A `git status` that hangs (for example on a FIFO `.gitattributes`) made `RIPR_GIT_TIMEOUT=3 ripr doctor` wait a fixed minute; it now stops at the configured deadline. Without the variable the one-minute default is unchanged (#20785).
