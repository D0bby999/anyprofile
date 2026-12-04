// SPDX-License-Identifier: AGPL-3.0-or-later

package automation

import (
	"regexp"
	"strconv"
	"strings"
	"unicode"
)

var (
	refRe    = regexp.MustCompile(`\[ref=([em]\d+(?:f\d+)*)\]`)
	quotedRe = regexp.MustCompile(`"((?:\\.|[^"\\])*)"`)
	hashIDRe = regexp.MustCompile(`#([A-Za-z0-9_.:/-]+)`)
	parenRe  = regexp.MustCompile(`\(([^()]{1,160})\)`)
)

// HealMatch performs fuzzy semantic self-healing against a Web or Mobile
// snapshot outline when exact Target resolution fails (e.g. "Claim" renamed to
// "Claim Reward" or minor layout drift). It returns the best candidate only
// when score >= 0.70 and clearly ahead of the runner-up (margin >= 0.08).
func HealMatch(outline string, want Target) (Match, float64, bool) {
	if want.Empty() {
		return Match{}, 0, false
	}
	wantText := firstNonEmpty(want.Text, want.Name, want.Label, want.Desc)
	wantTokens := tokenize(wantText)
	wantRole := strings.ToLower(strings.TrimSpace(want.Role))
	wantID := strings.ToLower(strings.TrimSpace(want.TestID))

	var best, second float64
	var bestMatch Match

	for _, line := range strings.Split(outline, "\n") {
		rm := refRe.FindStringSubmatch(line)
		if rm == nil {
			continue
		}
		ref := rm[1]
		trim := strings.TrimSpace(strings.TrimPrefix(strings.TrimSpace(line), "-"))
		role := ""
		if fields := strings.Fields(trim); len(fields) > 0 {
			role = strings.ToLower(fields[0])
		}
		name := ""
		if qm := quotedRe.FindStringSubmatch(line); qm != nil {
			if u, err := strconv.Unquote(`"` + qm[1] + `"`); err == nil {
				name = u
			} else {
				name = qm[1]
			}
		}
		desc := ""
		if pm := parenRe.FindStringSubmatch(line); pm != nil {
			desc = pm[1]
		}
		resID := ""
		if hm := hashIDRe.FindStringSubmatch(line); hm != nil {
			resID = strings.ToLower(hm[1])
		}

		score := scoreCandidate(role, name, desc, resID, wantRole, wantText, wantTokens, wantID)
		if score > best {
			second = best
			best = score
			bestMatch = Match{Ref: ref, Role: role, Name: firstNonEmpty(name, desc), TestID: resID, Enabled: !strings.Contains(line, "[disabled]")}
		} else if score > second {
			second = score
		}
	}

	if best < 0.70 {
		return Match{}, best, false
	}
	if second > 0 && best-second < 0.08 {
		return Match{}, best, false
	}
	return bestMatch, best, true
}

func scoreCandidate(role, name, desc, resID, wantRole, wantText string, wantTokens []string, wantID string) float64 {
	var textScore float64
	if wantText != "" {
		candText := strings.TrimSpace(name + " " + desc)
		textScore = textSimilarity(wantText, wantTokens, candText)
	}
	var idScore float64
	if wantID != "" && resID != "" {
		if resID == wantID {
			idScore = 1.0
		} else if strings.HasSuffix(resID, wantID) || strings.HasSuffix(wantID, resID) || strings.Contains(resID, wantID) {
			idScore = 0.85
		}
	}
	var roleBonus float64
	if wantRole != "" && role != "" {
		if role == wantRole || strings.Contains(role, wantRole) || strings.Contains(wantRole, role) {
			roleBonus = 0.25
		} else {
			roleBonus = -0.15
		}
	}

	// Combine signals depending on which fields the target specified.
	switch {
	case wantID != "" && wantText != "":
		return clamp01(0.50*idScore + 0.40*textScore + 0.10*max(roleBonus, 0))
	case wantID != "":
		return clamp01(0.85*idScore + roleBonus)
	default:
		return clamp01(0.85*textScore + roleBonus)
	}
}

func textSimilarity(wantRaw string, wantTokens []string, candRaw string) float64 {
	wLow := strings.ToLower(strings.TrimSpace(wantRaw))
	cLow := strings.ToLower(strings.TrimSpace(candRaw))
	if wLow == "" || cLow == "" {
		return 0
	}
	if wLow == cLow {
		return 1.0
	}
	// Containment (e.g. "Claim" -> "Claim Reward" or "Claim x50").
	contain := 0.0
	if strings.Contains(cLow, wLow) || strings.Contains(wLow, cLow) {
		shortLen := float64(min(len(wLow), len(cLow)))
		longLen := float64(max(len(wLow), len(cLow)))
		contain = 0.72 + 0.23*(shortLen/longLen)
	}
	candTokens := tokenize(candRaw)
	if len(wantTokens) == 0 || len(candTokens) == 0 {
		return contain
	}
	setW := map[string]bool{}
	for _, t := range wantTokens {
		setW[t] = true
	}
	setC := map[string]bool{}
	inter := 0
	for _, t := range candTokens {
		if setC[t] {
			continue
		}
		setC[t] = true
		if setW[t] {
			inter++
		}
	}
	union := len(setW) + len(setC) - inter
	jaccard := 0.0
	if union > 0 {
		jaccard = float64(inter) / float64(union)
	}
	recall := float64(inter) / float64(len(setW))
	tokScore := 0.55*jaccard + 0.45*recall
	if contain > tokScore {
		return contain
	}
	return tokScore
}

func tokenize(s string) []string {
	var out []string
	var cur strings.Builder
	flush := func() {
		if cur.Len() > 0 {
			out = append(out, cur.String())
			cur.Reset()
		}
	}
	for _, r := range strings.ToLower(s) {
		if unicode.IsLetter(r) || unicode.IsDigit(r) {
			cur.WriteRune(r)
		} else {
			flush()
		}
	}
	flush()
	return out
}

func firstNonEmpty(xs ...string) string {
	for _, x := range xs {
		if strings.TrimSpace(x) != "" {
			return x
		}
	}
	return ""
}

func clamp01(v float64) float64 {
	if v < 0 {
		return 0
	}
	if v > 1 {
		return 1
	}
	return v
}
