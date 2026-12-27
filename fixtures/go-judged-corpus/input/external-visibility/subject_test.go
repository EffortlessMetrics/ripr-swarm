package seed_test

import "testing"
import seed "example.invalid/external-visibility"

func TestControl(t *testing.T) {
	if seed.Public() != 9 { t.Fatal("public") }
}
