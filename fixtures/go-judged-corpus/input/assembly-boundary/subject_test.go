package seed

import "testing"

func TestControl(t *testing.T) {
	if Value() != 7 { t.Fatal("native") }
}
