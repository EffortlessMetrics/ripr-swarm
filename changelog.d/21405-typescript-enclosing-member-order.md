<!-- section: Fixed -->
- TypeScript preview now names tests that call the changed inner method first. When a change is inside a method such as `setOptions` of an object built by an outer function, tests that call `setOptions` come before equally related, equally strong tests that only call the outer function, so the suggested test to open is one that runs the change (#21405).
