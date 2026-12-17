// SPDX-License-Identifier: AGPL-3.0-or-later

package store

import "database/sql"

const SettingOnOpen = "on_open"

const SettingProfileOrder = "profile_order"

const SettingMaxConcurrentLaunches = "max_concurrent_launches"

const SettingAgentMuteAudio = "agent_mute_audio"

func (s *Store) GetSetting(key string) (string, error) {
	var v string
	err := s.db.QueryRow(`SELECT value FROM settings WHERE key = ?`, key).Scan(&v)
	if err == sql.ErrNoRows {
		return "", nil
	}
	return v, err
}

func (s *Store) SetSetting(key, value string) error {
	_, err := s.db.Exec(`INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT(key) DO UPDATE SET value = excluded.value`, key, value)
	return err
}
