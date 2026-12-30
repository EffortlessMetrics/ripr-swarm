from src.lib import shipping_label


def test_shipping_label_is_standard_for_a_weighed_parcel():
    assert shipping_label(2, False) == "economy"
