package policy

import tt "testing"

func TestBelow(t *tt.T) {
	if got := Discount(99); got != 0 {
		t.Fatal(got)
	}
}

func TestEqual(t *tt.T) {
	if got := Discount(100); got != 10 {
		t.Fatal(got)
	}
}

func TestAbove(t *tt.T) {
	if got := Discount(101); got != 10 {
		t.Fatal(got)
	}
}
