<!-- section: Fixed -->
- TypeScript: a test that spies on the `default` export of one module (`jest.spyOn(raf, 'default')`) is no longer named as replacing every other default-exported function of the project (#21730).
  Such a finding can now be offered a guided repair, which the note withheld. The note stays when the spying test file also imports the changed function or a caller of it. It also stays when the project's configuration can remap imports.
