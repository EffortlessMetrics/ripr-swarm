package seed

import "testing"

func TestControl(t *testing.T) {
	if Discount(99) != 0 || Discount(101) != 10 { t.Fatal("discount") }
}
