// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import "testing"

func TestDesiredBalloonMiB(t *testing.T) {
	// Focused or not warmed up or single VM always stays at 0.
	if got := desiredBalloonMiB(3072, 512, 5, 1024, true, true); got != 0 {
		t.Fatalf("focused VM want 0, got %d", got)
	}
	if got := desiredBalloonMiB(3072, 0, 5, 1024, false, false); got != 0 {
		t.Fatalf("warming VM want 0, got %d", got)
	}
	if got := desiredBalloonMiB(3072, 512, 1, 1024, false, true); got != 0 {
		t.Fatalf("single VM want 0, got %d", got)
	}

	// 5 VMs (3072 MiB each) ramp up smoothly in 256 MiB steps capped at 1024 MiB.
	cur := 0
	for _, want := range []int{256, 512, 768, 1024, 1024} {
		cur = desiredBalloonMiB(3072, cur, 5, 5000, false, true)
		if cur != want {
			t.Fatalf("5-VM ramp want %d, got %d", want, cur)
		}
	}

	// 2048 MiB guest respects 1536 MiB guest floor (max reclaim = 512 MiB).
	if got := desiredBalloonMiB(2048, 512, 5, 1024, false, true); got != 512 {
		t.Fatalf("2048 MiB guest floor want 512, got %d", got)
	}

	// Small guest <= 1536 MiB never inflates.
	if got := desiredBalloonMiB(1536, 0, 5, 1024, false, true); got != 0 {
		t.Fatalf("1536 MiB guest want 0, got %d", got)
	}

	// When host has plenty of RAM and <4 VMs, steps back down toward 0.
	if got := desiredBalloonMiB(3072, 512, 2, 8192, false, true); got != 256 {
		t.Fatalf("relax want 256, got %d", got)
	}
}
