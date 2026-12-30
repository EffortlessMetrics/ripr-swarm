from src.lib import shipping_label


def test_shipping_label_is_priority_without_a_weight_or_for_express():
    assert shipping_label(None, False) == "priority"
    assert shipping_label(2, True) == "priority"
