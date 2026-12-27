<!-- section: Fixed -->
- TypeScript: a test that spies on the `default` export of one module (`jest.spyOn(raf, 'default')`) is no longer named as replacing every other default-exported function of the project. The note now needs a spy that may reach the changed module (#21730).
