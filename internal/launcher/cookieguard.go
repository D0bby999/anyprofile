// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"time"

	"github.com/D0bby999/anyprofile/internal/store"
)

const (
	cookieBackupKeep   = 3
	cookieBackupMaxAge = 14 * 24 * time.Hour
	cookieLostShare    = 0.75
)

type cookieState struct {
	Count  int       `json:"count"`
	Backup string    `json:"backup"`
	At     time.Time `json:"at"`
}

func (l *Launcher) cookieGuard(prof store.Profile, udd string) {
	if l.log == nil {
		return
	}
	db := filepath.Join(udd, "Default", "Cookies")
	n, err := countCookies(db)
	if err != nil {
		l.log.Debug("cookie jar unreadable", "profile", prof.ID, "err", err)
		return
	}
	dir := filepath.Join(l.dirs.Logs(), "cookie-backups")
	statePath := filepath.Join(dir, prof.ID+".json")
	var prev cookieState
	if b, err := os.ReadFile(statePath); err == nil {
		_ = json.Unmarshal(b, &prev)
	}
	if prev.Count > 0 && float64(n) < float64(prev.Count)*(1-cookieLostShare) {
		if l.restoreJar(prof, dir, db, prev) {
			n = prev.Count
		}
	}
	if n == 0 {
		return
	}
	if err := l.backUpJar(prof, dir, db, statePath, n); err != nil {
		l.log.Warn("cookie backup", "profile", prof.ID, "err", err)
	}
}

func (l *Launcher) restoreJar(prof store.Profile, dir, db string, prev cookieState) bool {
	if prev.Backup == "" || time.Since(prev.At) > cookieBackupMaxAge {
		return false
	}
	src := filepath.Join(dir, prev.Backup)
	if _, err := os.Stat(src); err != nil {
		return false
	}
	aside := filepath.Join(dir, fmt.Sprintf("%s-emptied-%s.db", prof.ID, time.Now().UTC().Format("20060102-150405")))
	if err := copyFile(db, aside); err != nil {
		l.log.Warn("keep the emptied cookie jar", "profile", prof.ID, "err", err)
	}
	os.Remove(db + "-journal")
	if err := copyFile(src, db); err != nil {
		l.log.Warn("restore cookie jar", "profile", prof.ID, "err", err)
		return false
	}
	l.log.Warn("cookie jar was emptied between launches; the last copy is back",
		"profile", prof.ID, "cookies", prev.Count, "backup", prev.Backup)
	return true
}

func (l *Launcher) backUpJar(prof store.Profile, dir, db, statePath string, n int) error {
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return err
	}
	name := fmt.Sprintf("%s-%s.db", prof.ID, time.Now().UTC().Format("20060102-150405"))
	tmp := filepath.Join(dir, "."+name+".tmp")
	if err := copyFile(db, tmp); err != nil {
		os.Remove(tmp)
		return err
	}
	if err := os.Rename(tmp, filepath.Join(dir, name)); err != nil {
		os.Remove(tmp)
		return err
	}
	pruneJars(dir, prof.ID)
	b, err := json.Marshal(cookieState{Count: n, Backup: name, At: time.Now()})
	if err != nil {
		return err
	}
	return os.WriteFile(statePath, b, 0o600)
}

func pruneJars(dir, profileID string) {
	matches, err := filepath.Glob(filepath.Join(dir, profileID+"-*.db"))
	if err != nil || len(matches) <= cookieBackupKeep {
		return
	}
	sort.Sort(sort.Reverse(sort.StringSlice(matches)))
	for _, old := range matches[cookieBackupKeep:] {
		os.Remove(old)
	}
}

func countCookies(path string) (int, error) {
	if _, err := os.Stat(path); err != nil {
		if os.IsNotExist(err) {
			return 0, nil
		}
		return 0, err
	}
	db, err := sql.Open("sqlite", "file:"+path+"?_pragma=busy_timeout(2000)")
	if err != nil {
		return 0, err
	}
	defer db.Close()
	var n int
	if err := db.QueryRow(`SELECT count(*) FROM cookies`).Scan(&n); err != nil {
		return 0, err
	}
	return n, nil
}

func copyFile(src, dst string) error {
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(dst, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o600)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		os.Remove(dst)
		return err
	}
	return out.Close()
}
