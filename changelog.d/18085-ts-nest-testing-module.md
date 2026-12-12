<!-- section: Fixed -->
- TypeScript: a NestJS spec that gets the class under test from a compiled
  testing module in a hook (`service = module.get(AppService)` after
  `Test.createTestingModule({ providers: [AppService] }).compile()`) now
  relates the class's method calls, instead of reading `no_static_path`. An
  overridden or replaced provider (`overrideProvider`, `useValue`,
  `useClass`, `useFactory`) stays unrelated (#18085).
