package policy

import (
	"os"
	tt "testing"
)

func TestModes(t *tt.T) {
	t.Run("skipped", func(s *tt.T) {
		s.Skip("disabled")
		if !Allowed(0) {
			s.Fatal("unreachable")
		}
	})
	t.Run("length", func(s *tt.T) {
		if tt.Short() {
			s.Skipf("short mode")
		}
		if !Allowed(0) {
			s.Fatal("zero")
		}
	})
	t.Run("conditional", func(s *tt.T) {
		if os.Getenv("RIPR_SKIP_EDGE") == "1" {
			s.SkipNow()
		}
		if !Allowed(0) {
			s.Fatal("zero")
		}
	})
	t.Run("active", func(s *tt.T) {
		if !Allowed(0) {
			s.Fatal("zero")
		}
	})
}

func TestParent(t *tt.T) {
	t.SkipNow()
	t.Run("blocked", func(s *tt.T) {
		if !Allowed(0) {
			s.Fatal("unreachable")
		}
	})
}
