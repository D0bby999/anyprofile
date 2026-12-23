// SPDX-License-Identifier: AGPL-3.0-or-later

package physical

import (
	"context"
	"errors"
	"testing"
)

func TestParseAndSelectUSBFirstStrictAllowlist(t *testing.T) {
	raw := `List of devices attached
R5CT123456A            device usb:1-1 product:cheetah model:Pixel_7_Pro device:cheetah
192.168.1.42:5555      device product:cheetah model:Pixel_7_Pro device:cheetah
STRANGER999            device usb:1-2 product:other model:Other
`
	attached := ParseDevices(raw)
	if len(attached) != 3 {
		t.Fatalf("parsed %d devices, want 3", len(attached))
	}

	// Never auto-connect unknown device even if it is the only USB device.
	empty := NewRegistry()
	if _, err := empty.Select(attached, ""); !errors.Is(err, ErrDeviceNotFound) {
		t.Fatalf("empty registry selected device: %v", err)
	}
	if _, err := empty.Select(attached, "STRANGER999"); !errors.Is(err, ErrDeviceNotApproved) {
		t.Fatalf("unapproved target allowed: %v", err)
	}

	// When both USB and Wi-Fi are approved, prefer USB first.
	reg := NewRegistry("192.168.1.42:5555", "R5CT123456A")
	got, err := reg.Select(attached, "")
	if err != nil || got.Serial != "R5CT123456A" || got.Transport != TransportUSB {
		t.Fatalf("got %+v (%v), want USB R5CT123456A", got, err)
	}

	// Unplug USB cable -> target USB serial reports disconnected; auto-select falls back to approved Wi-Fi.
	afterUnplug := ParseDevices("192.168.1.42:5555\tdevice model:Pixel_7_Pro\nSTRANGER999\tdevice usb:1-2\n")
	if _, err := reg.Select(afterUnplug, "R5CT123456A"); !errors.Is(err, ErrDeviceDisconnected) {
		t.Fatalf("unplugged target err=%v, want ErrDeviceDisconnected", err)
	}
	got, err = reg.Select(afterUnplug, "")
	if err != nil || got.Serial != "192.168.1.42:5555" || got.Transport != TransportWiFi {
		t.Fatalf("wifi fallback got %+v (%v)", got, err)
	}

	// Revoked USB debugging authorization fails cleanly; reconnect restores exact serial.
	revoked := ParseDevices("R5CT123456A\tunauthorized usb:1-1\n")
	if _, err := reg.Select(revoked, "R5CT123456A"); !errors.Is(err, ErrDeviceUnauthorized) {
		t.Fatalf("revoked auth err=%v, want ErrDeviceUnauthorized", err)
	}
	reconnected := ParseDevices("R5CT123456A\tdevice usb:1-1 model:Pixel_7_Pro\n")
	got, err = reg.Select(reconnected, "R5CT123456A")
	if err != nil || got.Serial != "R5CT123456A" {
		t.Fatalf("reconnect failed: %+v (%v)", got, err)
	}

	// Revoking owner approval blocks even an attached authorized phone.
	reg.Revoke("R5CT123456A")
	if _, err := reg.Select(reconnected, "R5CT123456A"); !errors.Is(err, ErrDeviceNotApproved) {
		t.Fatalf("revoked owner approval still allowed: %v", err)
	}
}

func TestPairWiFiRejectsUnapprovedOrBadEndpoint(t *testing.T) {
	reg := NewRegistry()
	if err := reg.PairWiFi(context.Background(), "adb", "bad", "123456", "192.168.1.10:5555"); !errors.Is(err, ErrInvalidEndpoint) {
		t.Fatalf("bad pair addr: %v", err)
	}
	if err := reg.PairWiFi(context.Background(), "adb", "192.168.1.10:37001", "123456", "192.168.1.10:5555"); !errors.Is(err, ErrDeviceNotApproved) {
		t.Fatalf("unapproved wifi connect: %v", err)
	}
}

func TestSecureWindowHaltsMirrorAndControl(t *testing.T) {
	dumpsys := `Window #3 Window{abc u0 com.bank.app/MainActivity}:
    mAttrs={(0,0)(fillxfill) sim={adjust=pan} ty=BASE_APPLICATION fl=LAYOUT_IN_SCREEN FLAG_SECURE}`
	if !WindowHasSecureFlag(dumpsys) {
		t.Fatal("expected FLAG_SECURE detection")
	}
	stopped := 0
	sess := NewSession(AttachedDevice{Serial: "R5CT123456A", Transport: TransportUSB, State: "device"})
	sess.OnStopCallback = func() { stopped++ }

	sess.ApplyScreenPolicy(true)
	if sess.Streaming || sess.RemoteControl || sess.ControlMode != ControlDirectOnDevice || stopped != 1 {
		t.Fatalf("secure app did not stop mirroring/control: %+v stopped=%d", sess, stopped)
	}
	// Idempotent stop does not double-fire callback.
	sess.ApplyScreenPolicy(true)
	if stopped != 1 {
		t.Fatalf("callback fired twice: %d", stopped)
	}
	// Leaving secure screen restores remote mode.
	sess.ApplyScreenPolicy(false)
	if !sess.Streaming || !sess.RemoteControl || sess.ControlMode != ControlRemote {
		t.Fatalf("expected remote mode restored: %+v", sess)
	}
}
