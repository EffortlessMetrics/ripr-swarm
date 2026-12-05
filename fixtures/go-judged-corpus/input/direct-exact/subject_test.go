package seed

import "testing"

func TestControl(t *testing.T) {
	if Value() != 1 { t.Fatal("value") }
}
