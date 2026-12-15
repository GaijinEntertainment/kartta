package main

func later() {
	defer func() {
		helper()
	}()
}

var hook = helper
