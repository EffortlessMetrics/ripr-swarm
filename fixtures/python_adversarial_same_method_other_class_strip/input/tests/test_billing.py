from src.billing import PaymentProcessor


def test_billing_validate():
    proc = PaymentProcessor()
    assert proc.validate("card12345".strip()) == True
