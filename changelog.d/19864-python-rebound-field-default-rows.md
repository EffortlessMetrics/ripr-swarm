<!-- section: Fixed -->
- A Python `@dataclass` whose class body binds a field again to a literal (for example `retries = 5` after the methods) now keeps credit for a test that passes that field on a changed `__post_init__` guard's boundary. Only the field's default is unsure, so builds that pass it explicitly are read, and a build that leaves it out names the unread input (#19864).
