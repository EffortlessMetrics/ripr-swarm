from src.rates import lookup


def check_label(label):
    return label.strip()


def test_lookup_silver():
    assert lookup("silver") == 5
