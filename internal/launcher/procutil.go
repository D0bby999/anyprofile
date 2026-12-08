// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import "syscall"

func SameProcess(pid int, startTime string) bool { return sameProcess(pid, startTime) }

func ProcessStartTime(pid int) (string, error) { return pidStartTime(pid) }

func DetachedAttr() *syscall.SysProcAttr { return procAttr() }
