<!-- section: Fixed -->
- On Windows, `ripr cache clear --force` no longer fails with "Access is denied" when another clear is removing the same files at that moment. It tries again for up to a second before it reports the refusal (#19665).
