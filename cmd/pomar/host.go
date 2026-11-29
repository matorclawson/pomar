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
		fmt.Fprintf(stdout, "verdict=refuse reason=%q\n", err.Error())
		return 1
	}
	fmt.Fprintln(stdout, "verdict=allow reason=\"no incompatible execution policy observed; record refreshed\"")
	return 0
}
