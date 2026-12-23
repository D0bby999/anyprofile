// SPDX-License-Identifier: AGPL-3.0-or-later

package vm

import "strings"

const (
	EnvIsolatedA12  = "anyandroid_12_isolated"
	EnvLite17Shared = "anyandroid_lite17_shared"
	EnvPhysical     = "anyandroid_physical"

	VerdictUnmeasured = "unmeasured"
	VerdictPass       = "pass"
	VerdictFail       = "fail"
	VerdictBlocked    = "blocked"
)

// IntegritySnapshot records independently measured Play Integrity labels.
// GMS Play Protect compliance cache must never populate these fields.
type IntegritySnapshot struct {
	Basic            string `json:"basic"`
	Device           string `json:"device"`
	Strong           string `json:"strong"`
	Virtual          string `json:"virtual"`
	Source           string `json:"source,omitempty"`
	BuildFingerprint string `json:"buildFingerprint,omitempty"`
	MeasuredAt       int64  `json:"measuredAt,omitempty"`
	ExpiresAt        int64  `json:"expiresAt,omitempty"`
}

// CompatibilitySnapshot separates app scanning, Play Protect certification,
// GMS availability, and Play Integrity verdicts for one runtime build.
type CompatibilitySnapshot struct {
	Environment      string              `json:"environment"`
	BuildFingerprint string              `json:"buildFingerprint"`
	GMSAvailable     bool                `json:"gmsAvailable"`
	AppScanStatus    string              `json:"appScanStatus"`
	AppScanSource    string              `json:"appScanSource,omitempty"`
	Certification    PlayProtectInfo     `json:"certification"`
	CertSource       string              `json:"certSource,omitempty"`
	CertBuild        string              `json:"certBuild,omitempty"`
	Integrity        IntegritySnapshot   `json:"integrity"`
	Security         GuestSecurityStatus `json:"security"`
}

// GuestSecurityStatus captures runtime SELinux, AVB boot state, and KeyMint presence.
// Self-signed AVB (green/locked) never implies Google attestation.
type GuestSecurityStatus struct {
	SELinux          string `json:"selinux"`
	VerifiedBoot     string `json:"verifiedBootState"`
	VBMetaState      string `json:"vbmetaDeviceState"`
	KeyMintAvailable bool   `json:"keyMintAvailable"`
	KeyMintService   string `json:"keyMintService,omitempty"`
	BuildFingerprint string `json:"buildFingerprint,omitempty"`
	GMSInstalled     bool   `json:"gmsInstalled"`
	GoogleAttested   bool   `json:"googleAttested"`
}

const GuestSecurityProbeCommand = `printf 'SELINUX=%s\nVBOOT=%s\nVBMETA=%s\nFP=%s\nGMS=%s\nKEYMINT=%s\n' "$(getenforce 2>/dev/null)" "$(getprop ro.boot.verifiedbootstate 2>/dev/null)" "$(getprop ro.boot.vbmeta.device_state 2>/dev/null)" "$(getprop ro.build.fingerprint 2>/dev/null)" "$(pm path com.google.android.gms 2>/dev/null | head -n 1)" "$(service list 2>/dev/null | grep -E 'IKeyMintDevice|keymaster' | head -n 1)"`

func ParseGuestSecurity(out string) GuestSecurityStatus {
	st := GuestSecurityStatus{
		SELinux:      "unknown",
		VerifiedBoot: "unknown",
		VBMetaState:  "unknown",
	}
	for _, line := range strings.Split(out, "\n") {
		k, v, ok := strings.Cut(strings.TrimSpace(line), "=")
		if !ok {
			continue
		}
		v = strings.TrimSpace(v)
		switch k {
		case "SELINUX":
			if v != "" {
				st.SELinux = strings.ToLower(v)
			}
		case "VBOOT":
			if v != "" {
				st.VerifiedBoot = strings.ToLower(v)
			}
		case "VBMETA":
			if v != "" {
				st.VBMetaState = strings.ToLower(v)
			}
		case "FP":
			st.BuildFingerprint = v
		case "GMS":
			st.GMSInstalled = strings.HasPrefix(v, "package:")
		case "KEYMINT":
			if v != "" {
				st.KeyMintAvailable = true
				st.KeyMintService = v
			}
		}
	}
	// Self-signed AVB locked/green never establishes Google Play attestation.
	st.GoogleAttested = false
	return st
}

func normalizeVerdict(v string) string {
	switch strings.ToLower(strings.TrimSpace(v)) {
	case VerdictPass:
		return VerdictPass
	case VerdictFail:
		return VerdictFail
	case VerdictBlocked:
		return VerdictBlocked
	default:
		return VerdictUnmeasured
	}
}

func (s IntegritySnapshot) At(now int64, activeBuild string) IntegritySnapshot {
	out := IntegritySnapshot{
		Basic:            normalizeVerdict(s.Basic),
		Device:           normalizeVerdict(s.Device),
		Strong:           normalizeVerdict(s.Strong),
		Virtual:          normalizeVerdict(s.Virtual),
		Source:           strings.TrimSpace(s.Source),
		BuildFingerprint: strings.TrimSpace(s.BuildFingerprint),
		MeasuredAt:       s.MeasuredAt,
		ExpiresAt:        s.ExpiresAt,
	}
	stale := out.Source == "" ||
		out.MeasuredAt <= 0 ||
		out.MeasuredAt > now ||
		(out.ExpiresAt > 0 && out.ExpiresAt <= now) ||
		(activeBuild != "" && out.BuildFingerprint != activeBuild)
	if stale {
		out.Basic = VerdictUnmeasured
		out.Device = VerdictUnmeasured
		out.Strong = VerdictUnmeasured
		out.Virtual = VerdictUnmeasured
	}
	return out
}

// EvaluateCompatibility computes the effective state at `now` for `activeBuild`.
// Missing GMS, expired cache, or build changes invalidate prior certification
// and integrity measurements so stale results are never reported as passing.
func EvaluateCompatibility(in CompatibilitySnapshot, now int64, activeBuild string) CompatibilitySnapshot {
	out := in
	activeBuild = strings.TrimSpace(activeBuild)
	if activeBuild != "" {
		out.BuildFingerprint = activeBuild
	}
	if strings.TrimSpace(out.AppScanStatus) == "" {
		out.AppScanStatus = "unknown"
	}

	if !out.GMSAvailable {
		out.Certification = PlayProtectInfo{
			Status:          "unknown",
			Kind:            "no_gms",
			RegistrationURL: PlayProtectUncertifiedURL,
		}
		out.Integrity = IntegritySnapshot{
			Basic:   VerdictUnmeasured,
			Device:  VerdictUnmeasured,
			Strong:  VerdictUnmeasured,
			Virtual: VerdictUnmeasured,
		}
		return out
	}

	if out.BuildFingerprint != "" && strings.TrimSpace(out.CertBuild) != out.BuildFingerprint {
		out.Certification = PlayProtectInfo{
			Status:          "unknown",
			Kind:            "build_changed",
			RegistrationURL: PlayProtectUncertifiedURL,
		}
	} else {
		out.Certification = out.Certification.At(now)
	}

	// Play Integrity must be measured separately; never derive from GMS certification cache.
	out.Integrity = out.Integrity.At(now, out.BuildFingerprint)
	return out
}

// APKCheckKey uniquely scopes one APK operation result to a specific build and environment.
type APKCheckKey struct {
	Package       string `json:"package"`
	Version       string `json:"version"`
	InstallSource string `json:"installSource"`
	Environment   string `json:"environment"`
	BuildID       string `json:"buildId"`
	Action        string `json:"action"`
}

// APKCheckResult records one observed check without sensitive tokens or credentials.
type APKCheckResult struct {
	Key         APKCheckKey `json:"key"`
	Verdict     string      `json:"verdict"`
	Reason      string      `json:"reason,omitempty"`
	ControlMode string      `json:"controlMode,omitempty"`
	MeasuredAt  int64       `json:"measuredAt"`
	ExpiresAt   int64       `json:"expiresAt,omitempty"`
}

// CompatibilityMatrix keeps per-build/environment APK check outcomes isolated.
type CompatibilityMatrix struct {
	records map[APKCheckKey]APKCheckResult
}

func NewCompatibilityMatrix() *CompatibilityMatrix {
	return &CompatibilityMatrix{records: make(map[APKCheckKey]APKCheckResult)}
}

func (m *CompatibilityMatrix) Record(r APKCheckResult) {
	r.Verdict = normalizeVerdict(r.Verdict)
	m.records[r.Key] = r
}

func (m *CompatibilityMatrix) Get(k APKCheckKey, now int64) (APKCheckResult, bool) {
	r, ok := m.records[k]
	if !ok {
		return APKCheckResult{}, false
	}
	if r.MeasuredAt <= 0 || r.MeasuredAt > now || (r.ExpiresAt > 0 && r.ExpiresAt <= now) {
		r.Verdict = VerdictUnmeasured
	}
	return r, true
}

// RecommendEnvironment returns an environment only when it has a valid passing result
// for the exact (package, version, action). If VM environments failed/blocked, it
// suggests physical device testing without transferring sessions or attestation.
func (m *CompatibilityMatrix) RecommendEnvironment(pkg, version, action string, now int64) (env string, reason string) {
	var vmFailed bool
	priority := []string{EnvIsolatedA12, EnvLite17Shared, EnvPhysical}
	for _, candidate := range priority {
		for k := range m.records {
			if k.Package != pkg || k.Version != version || k.Action != action || k.Environment != candidate {
				continue
			}
			cur, ok := m.Get(k, now)
			if !ok {
				continue
			}
			if cur.Verdict == VerdictPass {
				return candidate, "verified_pass"
			}
			if (candidate == EnvIsolatedA12 || candidate == EnvLite17Shared) &&
				(cur.Verdict == VerdictFail || cur.Verdict == VerdictBlocked) {
				vmFailed = true
			}
		}
	}
	if vmFailed {
		return EnvPhysical, "vm_incompatible_try_physical"
	}
	return "", "unmeasured"
}
