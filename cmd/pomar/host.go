package main

import (
	"fmt"
	"io"
)

func hostCmd(args []string, stdout, stderr io.Writer) int {
	if len(args) != 1 || args[0] != "check" {
		fmt.Fprintln(stderr, "usage: pomar host check")
		return 2
	}
	if err := refreshLinuxHostPolicy(); err != nil {
		fmt.Fprintln(stderr, "pomar host check:", err)
		return 1
	}
	fmt.Fprintln(stdout, "Linux executable policy record refreshed")
	return 0
}
