<!-- section: Fixed -->
- CommonJS tests that load the changed code with a `let` or `var` require binding, or with one member read off the require call, no longer hide inputs that skip an edited JSON.parse catch arm or produce identical rounded values (#17972).
