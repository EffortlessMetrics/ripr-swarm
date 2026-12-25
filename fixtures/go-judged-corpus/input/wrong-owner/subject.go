package seed

type Left struct{}
type Right struct{}
func (Left) Value() int { return 1 }
func (Right) Value() int { return 9 }
