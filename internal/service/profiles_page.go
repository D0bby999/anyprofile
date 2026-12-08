// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import "github.com/D0bby999/anyprofile/internal/store"

type ProfilePage struct {
	Rows  []ProfileRow `json:"rows"`
	Total int          `json:"total"`
}

func (s *Service) ListProfilesPage(f store.ProfileFilter, limit, offset int) (ProfilePage, error) {
	total, err := s.Store.CountProfiles(f)
	if err != nil {
		return ProfilePage{}, err
	}
	f.Limit, f.Offset = limit, offset
	rows, err := s.ListProfiles(f)
	if err != nil {
		return ProfilePage{}, err
	}
	return ProfilePage{Rows: rows, Total: total}, nil
}
