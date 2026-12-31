package policy

import "testing"

type fake struct{}

func (fake) Run(string, func(*testing.T)) {}

func TestExact(t *testing.T) {
	t.Run("outer case", func(child *testing.T) {
		child.Run(`x.[a]+`, func(*testing.T) {})
		{
			child := fake{}
			child.Run("shadow", func(*testing.T) {})
		}
	})
}

func TestNames(t *testing.T) {
	t.Run("scope", func(child *testing.T) {
		child.Run("a b", func(*testing.T) {})
		child.Run("a_b", func(*testing.T) {})
		child.Run("a\tb", func(*testing.T) {})
		child.Run("a_b#01", func(*testing.T) {})
		child.Run("", func(*testing.T) {})
		child.Run("slash/name", func(*testing.T) {})
		child.Run("\x01", func(*testing.T) {})
		child.Run(Name(), func(*testing.T) {})
	})
}
