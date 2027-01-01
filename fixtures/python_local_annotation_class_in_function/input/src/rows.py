def describe(n):
    class Row:
        size: str = n

    return Row.__annotations__["size"].__name__
