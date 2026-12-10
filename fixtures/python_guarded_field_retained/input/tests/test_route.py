from shop.route import Recorder

def test_it():
    rec = Recorder()
    rec.note("error")
    vars(rec)["other"] = "error"
    assert rec.last == "error"
