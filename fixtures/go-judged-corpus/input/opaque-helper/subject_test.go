package seed

import "testing"

func check(t *testing.T, got int) { t.Helper(); if got != 1 { t.Fatal(got) } }

func TestControl(t *testing.T) {
	check(t, Value())
}
