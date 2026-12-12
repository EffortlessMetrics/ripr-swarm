package policy

import tt "testing"

func Test(t *tt.T) {
	if got := (Retail{}).Score(); got != 10 {
		t.Fatal(got)
	}
}

func Test2(t *tt.T) {
	if got := (&Wholesale{}).Score(); got != 20 {
		t.Fatal(got)
	}
}

func TestIndirect(t *tt.T) {
	var subject scorer = Retail{}
	if got := subject.Score(); got != 10 {
		t.Fatal(got)
	}
}

func TestBound(t *tt.T) {
	read := (Retail{}).Score
	if got := read(); got != 10 {
		t.Fatal(got)
	}
}

func Testlower(t *tt.T) {
	_ = Retail{}.Score()
}
