def module_level(retries=3):
    if retries <= 0:
        raise ValueError("retries")
    return retries


def setup_hook(retries=3):
    if retries <= 0:
        raise ValueError("retries")
    return retries


def same_file_fixture(retries=3):
    if retries <= 0:
        raise ValueError("retries")
    return retries


def conftest_fixture(retries=3):
    if retries <= 0:
        raise ValueError("retries")
    return retries


def body_and_fixture(retries=3):
    if retries <= 0:
        raise ValueError("retries")
    return retries
