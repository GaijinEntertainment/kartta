// Tells apart what a Go binary needs of Wine under Rosetta: run with CGO_ENABLED=0 and =1.
package main

/*
int add(int a, int b) { return a + b; }
*/
import "C"

import "fmt"

func main() {
	fmt.Println("hello", C.add(1, 2))
}
