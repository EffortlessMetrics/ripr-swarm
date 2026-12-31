<!-- section: Fixed -->
- TypeScript/JavaScript: a test that hands its object to an imported helper which replaces the changed method on it (`patch(cart)`, `c.total = () => 2`) no longer counts as checking that method; the finding used to read `exposed` (#23001).
