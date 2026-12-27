<!-- section: Fixed -->
- `ripr check --format agent` now accepts `--suppression-policy`, discloses
  matched and withheld findings on bounded `policy=` / `suppressed=` /
  `policy_warning=` lines, and treats an all-suppressed run as an explicit
  policy stop instead of a clean result (#13185).