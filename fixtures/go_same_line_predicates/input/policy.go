package policy

func Eligible(âge int) bool {
	return âge >= 18 && âge <= 65
}
