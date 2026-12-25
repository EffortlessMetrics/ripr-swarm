def _require_ready(state):
    if not state:
        raise RuntimeError("not ready")


def _validate(delay):
    if delay in (3, 7):
        raise ValueError("bad delay")
    return delay


def schedule(delay, state=None):
    _require_ready(state)
    if delay is not None and delay != 7:
        return str(_validate(delay) * 1000)
    return None
