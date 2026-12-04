// SPDX-License-Identifier: AGPL-3.0-or-later

package imgmark

import (
	"fmt"
	"strings"
)

// SnapshotDiff compares two text snapshots line by line and returns a compact
// +/- diff when the change is localized. If prev is empty or more than 65% of
// the current snapshot changed, it falls back to returning curr in full so the
// agent never loses page context after a full navigation.
func SnapshotDiff(prev, curr string) (out string, isDiff bool) {
	if prev == "" {
		return curr, false
	}
	if prev == curr {
		return "(no change since last snapshot)\n", true
	}
	a := strings.Split(strings.TrimRight(prev, "\n"), "\n")
	b := strings.Split(strings.TrimRight(curr, "\n"), "\n")

	// Trim identical prefix and suffix first to keep LCS small and fast.
	pre := 0
	for pre < len(a) && pre < len(b) && a[pre] == b[pre] {
		pre++
	}
	suf := 0
	for suf < len(a)-pre && suf < len(b)-pre && a[len(a)-1-suf] == b[len(b)-1-suf] {
		suf++
	}
	am := a[pre : len(a)-suf]
	bm := b[pre : len(b)-suf]

	// Guard against quadratic LCS on very large full-page navigations.
	if len(am)*len(bm) > 400000 {
		return curr, false
	}

	type op struct {
		kind byte // ' ', '-', '+'
		line string
	}
	var ops []op
	if len(am) == 0 {
		for _, l := range bm {
			ops = append(ops, op{'+', l})
		}
	} else if len(bm) == 0 {
		for _, l := range am {
			ops = append(ops, op{'-', l})
		}
	} else {
		// Standard LCS table on the middle slice.
		m, n := len(am), len(bm)
		dp := make([][]int, m+1)
		for i := range dp {
			dp[i] = make([]int, n+1)
		}
		for i := m - 1; i >= 0; i-- {
			for j := n - 1; j >= 0; j-- {
				if am[i] == bm[j] {
					dp[i][j] = dp[i+1][j+1] + 1
				} else if dp[i+1][j] >= dp[i][j+1] {
					dp[i][j] = dp[i+1][j]
				} else {
					dp[i][j] = dp[i][j+1]
				}
			}
		}
		i, j := 0, 0
		for i < m && j < n {
			if am[i] == bm[j] {
				ops = append(ops, op{' ', am[i]})
				i++
				j++
			} else if dp[i+1][j] >= dp[i][j+1] {
				ops = append(ops, op{'-', am[i]})
				i++
			} else {
				ops = append(ops, op{'+', bm[j]})
				j++
			}
		}
		for ; i < m; i++ {
			ops = append(ops, op{'-', am[i]})
		}
		for ; j < n; j++ {
			ops = append(ops, op{'+', bm[j]})
		}
	}

	added, removed := 0, 0
	for _, o := range ops {
		if o.kind == '+' {
			added++
		} else if o.kind == '-' {
			removed++
		}
	}
	if len(b) > 0 && float64(added)/float64(len(b)) > 0.65 {
		return curr, false
	}

	// Render hunks with 1 line of surrounding context.
	full := make([]op, 0, len(ops)+pre+suf)
	for _, l := range a[:pre] {
		full = append(full, op{' ', l})
	}
	full = append(full, ops...)
	for _, l := range a[len(a)-suf:] {
		full = append(full, op{' ', l})
	}
	keep := make([]bool, len(full))
	for i, o := range full {
		if o.kind != ' ' {
			if i > 0 {
				keep[i-1] = true
			}
			keep[i] = true
			if i+1 < len(full) {
				keep[i+1] = true
			}
		}
	}
	var sb strings.Builder
	fmt.Fprintf(&sb, "Snapshot diff (+%d/-%d lines):\n", added, removed)
	skipping := false
	for i, o := range full {
		if !keep[i] {
			if !skipping {
				sb.WriteString("...\n")
				skipping = true
			}
			continue
		}
		skipping = false
		sb.WriteByte(o.kind)
		sb.WriteByte(' ')
		sb.WriteString(o.line)
		sb.WriteByte('\n')
	}
	return sb.String(), true
}
