def _explode(f):
    return lambda ops: f(**ops.__dict__)


def _check_lat(lat):
    if lat < -90 or lat >= 90:
        raise ValueError("bad latitude")


def distance(lat1, lat2):
    _check_lat(lat1)
    _check_lat(lat2)
    return abs(lat2 - lat1)
