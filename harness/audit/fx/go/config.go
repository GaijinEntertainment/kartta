package fx

import "io"

// Config holds a field only ever written and one read.
type Config struct {
	WriteOnly int
	ReadBack  int
}

// Set writes both fields.
func Set(c *Config) {
	c.WriteOnly = 1
	c.ReadBack = 2
}

// Get reads one field.
func Get(c *Config) int {
	return c.ReadBack
}

// Reader implements io.Reader by naming it nowhere.
type Reader struct{}

// Read reads nothing.
func (Reader) Read(p []byte) (int, error) { return 0, nil }

var _ io.Reader = Reader{}
