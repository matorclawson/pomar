//go:build !linux

package main

import "errors"

func refreshLinuxHostPolicy() error {
	return errors.New("the executable policy check is available on Linux only")
}
