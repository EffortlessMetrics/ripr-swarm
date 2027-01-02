def parse_cookie(header, **options):
    pairs = [part.split("=") for part in header.split("; ")]
    if "limit" in options:
        pairs = pairs[: options["limit"] + 1]
    return dict(pairs)
