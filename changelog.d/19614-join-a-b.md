<!-- section: Fixed -->
- TypeScript added-alternative widening now credits an input that an earlier
  empty replacement joins into the appended needle (`a-b` after deleting `-`
  reaches `ab`), so those findings read `exposed` instead of
  `weakly_exposed` (#19614).
