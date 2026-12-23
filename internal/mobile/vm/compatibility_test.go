// SPDX-License-Identifier: AGPL-3.0-or-later

package vm

import "testing"

func TestEvaluateCompatibility_SeparatesSignalsAndInvalidatesStaleOrNoGMS(t *testing.T) {
	const now int64 = 1_760_000_000
	baseCert := PlayProtectInfo{
		Status:    "certified",
		IssuedAt:  now - 3600,
		ExpiresAt: now + 3600,
		CheckedAt: now - 60,
	}

	// 1. GMS cache alone never marks Play Integrity as passing.
	snap := EvaluateCompatibility(CompatibilitySnapshot{
		Environment:      EnvIsolatedA12,
		BuildFingerprint: "a12-20261222",
		GMSAvailable:     true,
		AppScanStatus:    "disabled",
		CertSource:       "gms_cache",
		CertBuild:        "a12-20261222",
		Certification:    baseCert,
	}, now, "a12-20261222")
	if snap.Certification.Status != "certified" || snap.AppScanStatus != "disabled" {
		t.Fatalf("unexpected cert/scan state: %+v", snap)
	}
	if snap.Integrity.Basic != VerdictUnmeasured || snap.Integrity.Device != VerdictUnmeasured ||
		snap.Integrity.Strong != VerdictUnmeasured || snap.Integrity.Virtual != VerdictUnmeasured {
		t.Fatalf("GMS cache must not imply Play Integrity verdicts: %+v", snap.Integrity)
	}

	// 2. Expired certification cache invalidates status.
	expired := baseCert
	expired.ExpiresAt = now - 10
	snapExpired := EvaluateCompatibility(CompatibilitySnapshot{
		Environment:      EnvIsolatedA12,
		BuildFingerprint: "a12-20261222",
		GMSAvailable:     true,
		CertBuild:        "a12-20261222",
		Certification:    expired,
	}, now, "a12-20261222")
	if snapExpired.Certification.Status != "unknown" || snapExpired.Certification.Kind != "expired" {
		t.Fatalf("expired cert not invalidated: %+v", snapExpired.Certification)
	}

	// 3. Missing GMS invalidates both certification and integrity.
	noGMS := EvaluateCompatibility(CompatibilitySnapshot{
		Environment:      EnvLite17Shared,
		BuildFingerprint: "lite17-b0",
		GMSAvailable:     false,
		CertBuild:        "lite17-b0",
		Certification:    baseCert,
		Integrity: IntegritySnapshot{
			Basic:            VerdictPass,
			Source:           "play_integrity_check",
			BuildFingerprint: "lite17-b0",
			MeasuredAt:       now - 60,
			ExpiresAt:        now + 3600,
		},
	}, now, "lite17-b0")
	if noGMS.Certification.Status != "unknown" || noGMS.Certification.Kind != "no_gms" {
		t.Fatalf("missing GMS must invalidate cert: %+v", noGMS.Certification)
	}
	if noGMS.Integrity.Basic != VerdictUnmeasured {
		t.Fatalf("missing GMS must invalidate integrity: %+v", noGMS.Integrity)
	}

	// 4. Changing build invalidates prior cert and integrity until re-measured.
	changed := EvaluateCompatibility(CompatibilitySnapshot{
		Environment:      EnvIsolatedA12,
		BuildFingerprint: "a12-old",
		GMSAvailable:     true,
		CertBuild:        "a12-old",
		Certification:    baseCert,
		Integrity: IntegritySnapshot{
			Basic:            VerdictPass,
			Device:           VerdictPass,
			Source:           "play_integrity_check",
			BuildFingerprint: "a12-old",
			MeasuredAt:       now - 60,
			ExpiresAt:        now + 3600,
		},
	}, now, "a12-new")
	if changed.Certification.Status != "unknown" || changed.Certification.Kind != "build_changed" {
		t.Fatalf("build change must invalidate cert: %+v", changed.Certification)
	}
	if changed.Integrity.Basic != VerdictUnmeasured || changed.Integrity.Device != VerdictUnmeasured {
		t.Fatalf("build change must invalidate integrity: %+v", changed.Integrity)
	}
}

func TestCompatibilityMatrix_IsolatesBuildsAndRecommendsStrictly(t *testing.T) {
	const now int64 = 1_760_000_000
	m := NewCompatibilityMatrix()

	kA12 := APKCheckKey{
		Package: "com.example.bank", Version: "1.0.0", InstallSource: "play_store",
		Environment: EnvIsolatedA12, BuildID: "a12-20261222", Action: "login",
	}
	kLite := APKCheckKey{
		Package: "com.example.bank", Version: "1.0.0", InstallSource: "play_store",
		Environment: EnvLite17Shared, BuildID: "lite17-du", Action: "login",
	}
	kPhys := APKCheckKey{
		Package: "com.example.bank", Version: "1.0.0", InstallSource: "play_store",
		Environment: EnvPhysical, BuildID: "pixel9-stock", Action: "login",
	}

	m.Record(APKCheckResult{Key: kA12, Verdict: VerdictFail, Reason: "strong_integrity_required", MeasuredAt: now - 30})
	m.Record(APKCheckResult{Key: kLite, Verdict: VerdictBlocked, Reason: "vm_rejected", MeasuredAt: now - 20})

	// Before physical is measured, failing VMs suggest trying physical without claiming pass.
	if env, reason := m.RecommendEnvironment("com.example.bank", "1.0.0", "login", now); env != EnvPhysical || reason != "vm_incompatible_try_physical" {
		t.Fatalf("got (%q, %q), want physical fallback", env, reason)
	}

	// Recording pass on physical does not overwrite VM builds.
	m.Record(APKCheckResult{Key: kPhys, Verdict: VerdictPass, ControlMode: "direct_device", MeasuredAt: now - 10})
	if rA12, _ := m.Get(kA12, now); rA12.Verdict != VerdictFail {
		t.Fatalf("A12 record mutated by physical check: %+v", rA12)
	}
	if env, reason := m.RecommendEnvironment("com.example.bank", "1.0.0", "login", now); env != EnvPhysical || reason != "verified_pass" {
		t.Fatalf("got (%q, %q), want verified physical pass", env, reason)
	}
	// Version upgrade must not inherit old pass.
	if env, reason := m.RecommendEnvironment("com.example.bank", "1.0.1", "login", now); env != "" || reason != "unmeasured" {
		t.Fatalf("new version inherited old pass: (%q, %q)", env, reason)
	}
}

func TestParseGuestSecurity_SelfSignedAVBNeverImpliesGoogleAttestation(t *testing.T) {
	raw := `SELINUX=Enforcing
VBOOT=green
VBMETA=locked
FP=google/vsoc_arm64_only/vsoc_arm64_only:12/SQ3A.220705.004/20261222:userdebug/test-keys
GMS=package:/system/priv-app/PrebuiltGmsCore/PrebuiltGmsCore.apk
KEYMINT=42	android.hardware.security.keymint.IKeyMintDevice/default: [android.hardware.security.keymint.IKeyMintDevice]
`
	st := ParseGuestSecurity(raw)
	if st.SELinux != "enforcing" || st.VerifiedBoot != "green" || st.VBMetaState != "locked" {
		t.Fatalf("unexpected boot/selinux state: %+v", st)
	}
	if !st.GMSInstalled || !st.KeyMintAvailable || st.KeyMintService == "" {
		t.Fatalf("expected GMS and KeyMint detected: %+v", st)
	}
	if st.GoogleAttested {
		t.Fatal("self-signed green/locked AVB must never imply GoogleAttested=true")
	}
}
