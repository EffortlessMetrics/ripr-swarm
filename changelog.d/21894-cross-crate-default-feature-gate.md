<!-- section: Fixed -->

- Cross-crate owner pinning now reads a dependency's enabled features from the test crate's manifest edge instead of the provider's own default feature closure when `default-features = false` withholds them (#21894).