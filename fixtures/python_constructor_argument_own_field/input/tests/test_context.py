from src.context import make_context


def test_context():
    context = make_context(verify=False)
    assert context.role == "server"
