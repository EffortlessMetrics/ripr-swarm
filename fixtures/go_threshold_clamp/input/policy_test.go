package policy

import tt "testing"

func TestBelow(t *tt.T) {
	if got := Clamp(99, 100); got != 99 {
		t.Fatal(got)
	}
}

func TestEqual(t *tt.T) {
	if got := Clamp(100, 100); got != 100 {
		t.Fatal(got)
	}
}

func TestAbove(t *tt.T) {
	if got := Clamp(101, 100); got != 100 {
		t.Fatal(got)
	}
}
