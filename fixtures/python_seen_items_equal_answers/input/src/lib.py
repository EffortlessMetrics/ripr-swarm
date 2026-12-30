def unique(names):
    seen = set()
    kept = []
    for name in names:
        if name in seen:
            continue
        seen.add(name)
        kept.append(name)
    return kept
