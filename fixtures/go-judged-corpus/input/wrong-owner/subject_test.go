package seed

import "testing"

func TestControl(t *testing.T) {
	if (Right{}).Value() != 9 { t.Fatal("right") }
}
