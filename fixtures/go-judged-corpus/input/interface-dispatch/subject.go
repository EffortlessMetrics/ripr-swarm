package seed

type Getter interface { Value() int }
type Impl struct{}
func (Impl) Value() int { return 1 }
func Read(g Getter) int { return g.Value() }
