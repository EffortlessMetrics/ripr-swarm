package seed

/* static int native(void) { return 7; } */
import "C"
func Value() int { return int(C.native()) }
