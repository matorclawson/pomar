package main

import "github.com/rodriveracom/pomar/internal/seatterm"

func refreshLinuxHostPolicy() error { return seatterm.RefreshSnapshotExecPolicy() }
