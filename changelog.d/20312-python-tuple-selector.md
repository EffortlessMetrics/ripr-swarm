<!-- section: Fixed -->
- Python: a changed element of a returned tuple no longer reads `exposed` when the only assertions read other elements or the number of elements (`span(3, 7)[0] == 3` or `len(span(3, 7)) == 2` for a change to the second element of `return low, high`). The finding reads `weakly_exposed`; an assertion on the changed element still reads `exposed` (#20312).
