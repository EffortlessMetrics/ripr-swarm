from pick import f

def test_no():
    assert f([], True) == 'no'

def test_ok():
    assert f([1]) == 'ok'
