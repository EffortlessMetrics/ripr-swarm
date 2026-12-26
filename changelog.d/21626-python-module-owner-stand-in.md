<!-- section: Fixed -->
- Python: a test module that redefines an imported function no longer earns `exposed` for a change to the real one when its tests read the call through a local, a `pytest.raises` block or captured output. Those calls run the redefinition, so the finding reads `weakly_exposed`, as it already did when the assertion spelled the call (#21626).
