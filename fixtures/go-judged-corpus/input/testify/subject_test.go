package seed

import "testing"
import "github.com/stretchr/testify/require"

func TestControl(t *testing.T) {
	require.Equal(t, 1, Value())
}
