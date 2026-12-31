<!-- section: Fixed -->

- Python: a change to one key or attribute of the object a function returns (`headers["Cache-Control"] = ...`) no longer reads `exposed` through an exact assertion on another one (`assert headers_for(500)["Content-Type"] == ...`). The finding reads `weakly_exposed` and names the key or attribute to assert on. An assertion on the changed member or on the whole result keeps `exposed` (#17865).
