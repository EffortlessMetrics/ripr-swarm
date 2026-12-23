package seed

func Clamp(x, max int) int {
	if x > max { return max }
	return x
}
