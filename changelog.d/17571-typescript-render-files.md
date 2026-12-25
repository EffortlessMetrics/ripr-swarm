<!-- section: Changed -->
- TypeScript: the reading of React Testing Library tests now follows a component into the other files it imports, and reads `vi.mock` / `jest.mock` factories in the test file and in runner setup files, context providers and `wrapper` (#17571).
