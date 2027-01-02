def notify(client, user):
    client.send(user, timeout=10)
    return True
