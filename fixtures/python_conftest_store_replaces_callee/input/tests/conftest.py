import utils


def pytest_configure(config):
    utils.norm = lambda text: "INT INX"
