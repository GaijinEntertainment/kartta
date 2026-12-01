// Package racetoy goes through cgo, as the binding does, so its test links the race runtime with an external linker.
package racetoy

/*
#include <stdint.h>
static uint64_t id(uint64_t x) { return x; }
*/
import "C"

func id(x int) int { return int(C.id(C.uint64_t(x))) }
