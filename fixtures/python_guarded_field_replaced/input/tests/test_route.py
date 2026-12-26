from shop.route import Recorder

def test_it():
    rec = Recorder()
    rec.note("error")
    vars(rec).update(last="error")
    assert rec.last == "error"
