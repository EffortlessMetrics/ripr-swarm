#include "textflag.h"

// AMD64 supplies the implementation behind Native.
TEXT ·Native(SB),NOSPLIT,$0-8
    MOVQ $1, ret+0(FP)
    RET
