// Command stackprobe asks a kartta handle for greps of growing nesting on a cgo thread, to find a pattern whose compile
// overflows the thread's stack. Usage: stackprobe <root>
package main

import (
	"context"
	"fmt"
	"os"
	"strings"

	"github.com/GaijinEntertainment/kartta/bindings/go/kartta"
	"github.com/GaijinEntertainment/kartta/bindings/go/wire"
)

func main() {
	k, err := kartta.Open(os.Args[1])
	if err != nil {
		panic(err)
	}
	defer k.Close()
	if _, err := k.Build(context.Background(), wire.BuildOptions{}); err != nil {
		panic(err)
	}
	for _, depth := range []int{100, 110, 120, 122, 123, 124, 125, 126, 130, 140} {
		pattern := strings.Repeat("(a|", depth) + "b" + strings.Repeat(")", depth)
		fmt.Printf("grep nesting %d: ", depth)
		answer, err := k.Grep(context.Background(), wire.GrepParams{Patterns: []string{pattern}})
		if err != nil {
			fmt.Printf("error %.80v\n", err)
			continue
		}
		fmt.Printf("ok %T\n", answer)
	}
	for _, depth := range []int{100, 110, 120, 125, 126, 130, 150, 180} {
		glob := strings.Repeat("{a,", depth) + "b" + strings.Repeat("}", depth)
		fmt.Printf("glob nesting %d: ", depth)
		answer, err := k.Glob(wire.GlobParams{Globs: []string{glob}})
		if err != nil {
			fmt.Printf("error %.80v\n", err)
			continue
		}
		fmt.Printf("ok %d\n", len(answer.Paths))
	}
}
