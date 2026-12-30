<!-- section: Fixed -->
- A baseline of the whole repository (`ripr baseline create --from-check`) now
  shrinks. After a fix, run the same check again and pass it to `ripr baseline
  update --current check.json --remove-resolved`. Fixed gaps are removed, also
  from a baseline made before this release, and open gaps stay (#21852).
