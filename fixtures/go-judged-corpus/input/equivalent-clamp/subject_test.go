package seed

import "testing"

func TestControl(t *testing.T) {
	if Clamp(10, 5) != 5 { t.Fatal("clamp") }
}
