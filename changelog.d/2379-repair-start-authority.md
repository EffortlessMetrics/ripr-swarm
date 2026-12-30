<!-- section: Fixed -->
- Repair start refuses an inspection-only packet and revalidates the
  record's own identity, currency and filesystem surface: the anchor file and
  line range must resolve inside the root, the verify command must name the
  edit surface, and the receipt command must name the gap. A constant-command
  forgery (`echo hi`, `true`, an unrelated cargo command) no longer starts a
  repair. Preview evidence-tier limits (`python_preview_limit`,
  `typescript_preview_limit`) do not bar a bounded preview repair; only a
  static limit that blocks locating the edit does (#2379).
