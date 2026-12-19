<!-- section: Fixed -->
- TypeScript: committed-diff analysis reads `tsconfig.json`, `package.json`,
  and Jest/Vitest runner configs from the `HEAD` snapshot when the
  committed-source overlay is active, instead of letting dirty working-tree
  configs steer test classification and path resolution (#19515).