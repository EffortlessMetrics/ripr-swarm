<!-- section: Fixed -->
- A JavaScript or TypeScript error check keeps its credit when its callback
  is a typed local (`const bad: () => void = () => parse('')`) or calls the
  edited function through a string key (`lib['parse']`). Since #18869
  both shapes read `weakly_exposed` even though the check reaches the
  edited line (#19535).
