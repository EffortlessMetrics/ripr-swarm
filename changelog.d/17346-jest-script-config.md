<!-- section: Fixed -->
- The TypeScript verify command for a Jest package whose `scripts.test`
  names its configuration (`jest --config ./scripts/jest/jest.config.js`)
  now runs the file through that script (`pnpm test -- <file>`,
  `npm test -- <file>`, `yarn test <file>`). The direct `jest <file>` launch
  did not load the configuration and failed before the test body (#17346).
