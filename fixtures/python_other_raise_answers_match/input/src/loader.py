def find_root(name, path, roots):
    if not roots:
        raise ValueError(
            f"the {name!r} package was not installed in a"
            " way that the loader understands"
        )
    for root in roots:
        if root == path:
            return root
    raise ValueError(
        f"could not find a {path!r} directory in the {name!r} package"
    )
