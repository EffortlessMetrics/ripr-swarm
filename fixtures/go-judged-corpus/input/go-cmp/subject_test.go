package seed

import "testing"
import "github.com/google/go-cmp/cmp"

func TestControl(t *testing.T) {
	if d := cmp.Diff(1, Value()); d != "" { t.Fatal(d) }
}
