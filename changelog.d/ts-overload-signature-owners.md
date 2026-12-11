<!-- section: Fixed -->
- TypeScript: a class method with overload signatures, called on a receiver an exported factory returns (`const r = okAsync(1); r.andThen(...)`), now relates to its tests instead of reading `no_static_path`. Bodiless overload signatures, `abstract` methods and `declare class` members are no longer owners of their own; they define nothing at runtime (#18442).
