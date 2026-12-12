// SPDX-License-Identifier: AGPL-3.0-or-later

package mobile

import (
	"context"
	"errors"
	"testing"
)

type namedFake struct {
	*fakeDriver
	drvName  string
	availErr error
	starts   int
}

func newNamedFake(name string) *namedFake {
	return &namedFake{fakeDriver: newFake(), drvName: name}
}

func (n *namedFake) Name() string     { return n.drvName }
func (n *namedFake) Available() error { return n.availErr }
func (n *namedFake) Start(ctx context.Context, d Device, o StartOptions) (Run, error) {
	n.starts++
	return n.fakeDriver.Start(ctx, d, o)
}

func (n *namedFake) CloneDevice(_ context.Context, _, dst Device, resetGoogleIDs bool) (string, string, error) {
	if !resetGoogleIDs {
		return "", "", errors.New("missing reset option")
	}
	return dst.ID, n.drvName, nil
}

func TestMuxCloneUsesSourceDriver(t *testing.T) {
	mux := NewMux("ldplayer", newNamedFake("avo"), newNamedFake("ldplayer"))
	ref, driver, err := mux.CloneDevice(context.Background(), Device{Driver: "avo"}, Device{ID: "copy"}, true)
	if err != nil || ref != "copy" || driver != "avo" {
		t.Fatalf("clone = %s, %s, %v", ref, driver, err)
	}
}

func TestMuxDriverRoutesByDeviceAndSwitchesDefault(t *testing.T) {
	avo := newNamedFake("avo")
	ld := newNamedFake("ldplayer")
	mux := NewMux("avo", avo, ld)

	if mux.Name() != "avo" {
		t.Fatalf("default = %q, want avo", mux.Name())
	}
	if !mux.SupportsDriver("avo") || !mux.SupportsDriver("ldplayer") || mux.SupportsDriver("unknown") {
		t.Fatal("SupportsDriver mismatch")
	}

	if err := mux.SetDefaultDriver("ldplayer"); err != nil {
		t.Fatalf("SetDefaultDriver(ldplayer): %v", err)
	}
	if mux.Name() != "ldplayer" {
		t.Fatalf("default = %q, want ldplayer", mux.Name())
	}
	if err := mux.SetDefaultDriver("bogus"); err == nil {
		t.Fatal("expected error for unknown engine")
	}

	ctx := context.Background()
	if _, _, err := mux.Create(ctx, Device{ID: "d-avo", Driver: "avo"}); err != nil {
		t.Fatalf("create avo: %v", err)
	}
	if _, _, err := mux.Create(ctx, Device{ID: "d-ld", Driver: "ldplayer"}); err != nil {
		t.Fatalf("create ldplayer: %v", err)
	}
	if _, err := mux.Start(ctx, Device{ID: "d-avo", Driver: "avo"}, StartOptions{}); err != nil {
		t.Fatalf("start avo: %v", err)
	}
	if _, err := mux.Start(ctx, Device{ID: "d-ld", Driver: "ldplayer"}, StartOptions{}); err != nil {
		t.Fatalf("start ldplayer: %v", err)
	}
	if avo.starts != 1 || ld.starts != 1 {
		t.Fatalf("starts avo=%d ld=%d, want 1 and 1", avo.starts, ld.starts)
	}

	ld.availErr = errors.New("ldplayer missing")
	if mux.Available() == nil {
		t.Fatal("expected Available() error from default ldplayer")
	}
	_ = mux.SetDefaultDriver("avo")
	if err := mux.Available(); err != nil {
		t.Fatalf("expected avo Available() == nil, got %v", err)
	}
}
