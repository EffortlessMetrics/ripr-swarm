package seed

import "testing"

func TestControl(t *testing.T) {
	t.Run(t.Name(), func(t *testing.T) { if Value() != 1 { t.Fatal("value") } })
}
