// SPDX-License-Identifier: AGPL-3.0-or-later

package store

import "testing"

func TestMigrateLegacyAPKAccounts(t *testing.T) {
	labels := map[string]string{"clone": "Game", "personal": "Game", "trash": "Game", "ambiguous": "Shared", "reused": "New", "missing": "Unknown"}
	s, _ := upgradeFrom(t, 35, func(o *Store) {
		for _, a := range []MobileAPK{
			{Package: "com.demo.game", Label: "Game"},
			{Package: "com.demo.a", Label: "Shared"},
			{Package: "com.demo.b", Label: "Shared"},
			{Package: "com.demo.new", Label: "New", InstalledAt: "2999-01-01T00:00:00Z"},
		} {
			if err := o.UpsertMobileAPK(&a); err != nil {
				t.Fatal(err)
			}
		}
		for id, label := range labels {
			d := MobileDevice{ID: id, Name: id, Driver: "vm", Platform: "darwin", Notes: "APK: " + label}
			if id != "personal" {
				d.Tags = []string{"afk-game"}
			}
			insertLegacyDevice(t, o, d)
		}
		if err := o.TrashMobileDevice("trash"); err != nil {
			t.Fatal(err)
		}
	})
	if d, err := s.GetMobileDevice("clone"); err != nil || len(d.Tags) != 1 || d.Tags[0] != "afk-game" {
		t.Fatalf("label-only ownership changed: %+v, %v", d, err)
	}
	for id, label := range labels {
		if d, err := s.GetMobileDevice(id); err != nil || d.APKPackage != "" || d.Notes != "APK: "+label {
			t.Fatalf("unexpected migration for %s: %+v, %v", id, d, err)
		}
	}
}
