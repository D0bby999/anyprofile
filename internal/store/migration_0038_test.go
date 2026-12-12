// SPDX-License-Identifier: AGPL-3.0-or-later

package store

import (
	"fmt"
	"os"
	"path/filepath"
	"testing"
)

func TestAPKUpgradeAndRollbackWithActiveReader(t *testing.T) {
	for _, version := range []int{35, 36, 37} {
		t.Run(fmt.Sprint(version), func(t *testing.T) {
			dir := t.TempDir()
			path := filepath.Join(dir, "qa.db")
			open := func(path string, ver int) *Store {
				s, err := openUpTo(path, filepath.Dir(path), ver)
				if err != nil {
					t.Fatal(err)
				}
				t.Cleanup(func() { s.Close() })
				return s
			}
			old := open(path, version)
			reader := open(path, version)
			tx, err := reader.db.Begin()
			if err != nil {
				t.Fatal(err)
			}
			defer tx.Rollback()
			var count int
			if err := tx.QueryRow(`SELECT COUNT(*) FROM mobile_devices`).Scan(&count); err != nil || count != 0 {
				t.Fatal("cannot pin pre-write snapshot", err)
			}
			const pkg = "com.example.game"
			if err := old.UpsertMobileAPK(&MobileAPK{Package: pkg, Label: "Game"}); err != nil {
				t.Fatal(err)
			}
			d := MobileDevice{ID: "phone", Name: "Renamed", Driver: "avo", Platform: "darwin", Notes: "__anyprofile_apk_acc__:" + pkg, Tags: []string{"apk-acc"}}
			insertLegacyDevice(t, old, d)
			if err := old.TrashMobileAPK(pkg); err != nil {
				t.Fatal(err)
			}
			if _, err := old.db.Exec(`PRAGMA busy_timeout=10`); err != nil {
				t.Fatal(err)
			}
			if err := old.migrate(dir, true, 38); err != nil {
				t.Fatal(err)
			}
			if got, err := old.GetMobileDevice(d.ID); err != nil || got.APKPackage != "" || got.Notes != d.Notes {
				t.Fatalf("unexpected ownership after migration: %v", err)
			}
			backups, err := filepath.Glob(filepath.Join(dir, fmt.Sprintf("anyprofile-v%d-*.db", version)))
			if err != nil || len(backups) != 1 {
				t.Fatalf("migration backups: %v %v", backups, err)
			}
			restored := filepath.Join(t.TempDir(), "rollback.db")
			if err := os.Rename(backups[0], restored); err != nil {
				t.Fatal(err)
			}
			rollback := open(restored, version)
			var schema int
			if err := rollback.db.QueryRow(`SELECT MAX(version) FROM schema_version`).Scan(&schema); err != nil || schema != version {
				t.Fatalf("rollback schema %d: %v", schema, err)
			}
			var notes, deleted string
			if err := rollback.db.QueryRow(`SELECT notes FROM mobile_devices WHERE id=?`, d.ID).Scan(&notes); err != nil || notes != d.Notes {
				t.Fatalf("rollback lost committed guest: %v", err)
			}
			if err := rollback.db.QueryRow(`SELECT deleted_at FROM mobile_apks WHERE package=?`, pkg).Scan(&deleted); err != nil || deleted == "" {
				t.Fatalf("rollback lost APK trash state: %v", err)
			}
		})
	}
}
