from unittest.mock import Mock

from app.svc import notify


def test_notify_sends():
    client = Mock()
    assert notify(client, "ann") is True
    client.send.assert_called_once()
    assert client.send.call_args.kwargs["timeout"] == 5
