package lib

type closer interface {
	close()
}

type flusher interface {
	flush()
}

type sink struct{}

func (sink) flush() {}
