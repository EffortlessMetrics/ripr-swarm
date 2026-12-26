package policy

import "testing"

func TestMinimum(t *testing.T) {
	if !Eligible(18) {
		t.Fatal("18 should qualify")
	}
}

func TestMaximum(t *testing.T) {
	if !Eligible(65) || Eligible(66) {
		t.Fatal("65 is the last eligible age")
	}
}
