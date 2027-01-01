class RowMissing(Exception):
    def __init__(self, message, status=404):
        super().__init__(message)
        self.status = status


def find_row(rows, key):
    if key not in rows:
        raise RowMissing(f"no row {key}", status=410)
    return rows[key]
