package seed

import "testing"

func TestControl(t *testing.T) {
	if Read(Impl{}) != 1 { t.Fatal("read") }
}
