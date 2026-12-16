<!-- section: Fixed -->
- Python: the honesty corpus now pins a same-named class imported from another workspace module (`from rival import Manager`) as `weakly_exposed` for the owner's method, beside a `from pkg import Manager` re-export control that stays `exposed` (#15967).
