package policy

func Discount(total int) int {
	if total >= 100 {
		return 10
	}
	return 0
}
