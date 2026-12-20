<!-- section: Fixed -->
- A TypeScript owner that returns a changed comparison without a semicolon (`return qty > 10`) now gets the direct-comparison infection and propagation witness. A return that continues on the next line still leaves the stages unknown (#19511).
