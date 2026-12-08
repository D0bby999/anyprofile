// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import "syscall"

func ownerOnlyFiles() { syscall.Umask(0o077) }
