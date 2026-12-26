package seed

import "testing"

func TestControl(t *testing.T) {
	for _, row := range []int{2} { if Choose(row) != 3 { t.Fatal(row) } }
}
