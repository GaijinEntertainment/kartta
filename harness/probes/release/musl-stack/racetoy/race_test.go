package racetoy

import (
	"sync"
	"testing"
)

// Test_race holds a data race, so a working detector fails it under -race.
func Test_race(t *testing.T) {
	var wg sync.WaitGroup
	n := 0
	for range 2 {
		wg.Go(func() {
			n = id(n + 1)
		})
	}
	wg.Wait()
}
