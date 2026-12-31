package policy

import (
	"errors"
	"testing"
)

func TestEmpty(t *testing.T) {
	value, err := Resolve(0)
	if value != nil || err != nil {
		t.Fatal(value, err)
	}
}

func TestLimit(t *testing.T) {
	value, err := Resolve(1)
	if value != nil || !errors.Is(err, ErrLimit) {
		t.Fatal(value, err)
	}
}

func TestOther(t *testing.T) {
	value, err := Resolve(2)
	if err != nil || value == nil || *value != 2 {
		t.Fatal(value, err)
	}
}
