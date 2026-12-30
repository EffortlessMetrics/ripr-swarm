<!-- section: Fixed -->
- Python: an expected value saved from the same method call (`expected = k.size()` then `assert k.size() == expected`, with `k` an instance of a workspace class) no longer earns `exposed`. Both sides run the changed method, so the finding reads `weakly_exposed`, as the same comparison of a plain function already did (#21738).
