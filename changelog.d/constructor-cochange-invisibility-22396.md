<!-- section: Fixed -->

Withhold `exposed` on a changed method when the same diff also changes the constructor or `FromStr` arm that builds the tested receiver at the asserted input, including `parse` chains after `unwrap` and qualified `Type::parse` paths.