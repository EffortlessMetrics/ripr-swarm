<!-- section: Fixed -->
- TypeScript: a test file whose `beforeEach` builds the object under test keeps its tests when it also reads that object as a value, as in `jest.spyOn(service['repo'], 'save')`, `(service as any).cache`, `service.limit = 5` or `init(service)`. Each of these made every method of the class read `no_static_path` (#22386).
