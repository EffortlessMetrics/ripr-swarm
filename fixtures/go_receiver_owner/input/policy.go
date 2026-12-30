package policy

type Retail struct{}
type Wholesale struct{}
type scorer interface{ Score() int }

func (Retail) Score() int     { return 10 }
func (*Wholesale) Score() int { return 20 }
