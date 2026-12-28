from src.context import make_context


def test_context():
    context = make_context(verify=False)
    assert context.check_name is False
