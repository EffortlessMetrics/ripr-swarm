<!-- section: Fixed -->
- TypeScript: a NestJS test that compiles its testing module inside the test
  body and declares `const service = module.get(AppService)` there now
  relates the class's method calls, like the `beforeEach` form, instead of
  reading `no_static_path`. A receiver the body reassigns or redeclares stays
  unrelated (#18085).
