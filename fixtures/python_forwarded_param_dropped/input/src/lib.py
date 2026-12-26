import json


def loads(text, parse_float=float):
    return json.loads(text, parse_float=parse_float)


def load(fp, parse_float=float):
    text = fp.read()
    return loads(text)
