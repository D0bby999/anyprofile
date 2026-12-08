// SPDX-License-Identifier: AGPL-3.0-or-later

package site

import (
	_ "embed"
	"encoding/json"
	"strings"
	"sync"
)

const Other = "other"

type Site struct {
	ID        string            `json:"id"`
	Name      string            `json:"name"`
	Group     string            `json:"group"`
	Domains   []string          `json:"domains"`
	StartURL  string            `json:"startUrl"`
	StartURLs map[string]string `json:"startUrls,omitempty"`
	Icon      string            `json:"icon"`
	Color     string            `json:"color"`
	Custom    bool              `json:"custom"`
}

func (s Site) StartURLFor(cc string) string {
	if u, ok := s.StartURLs[strings.ToUpper(cc)]; ok {
		return u
	}
	return s.StartURL
}

func (s Site) IsStartURL(u string) bool {
	if u == "" {
		return false
	}
	if u == s.StartURL {
		return true
	}
	for _, v := range s.StartURLs {
		if u == v {
			return true
		}
	}
	return false
}

//go:embed catalog.json
var catalogJSON []byte

var (
	once    sync.Once
	builtin []Site
)

func Builtin() []Site {
	once.Do(func() {
		if err := json.Unmarshal(catalogJSON, &builtin); err != nil {
			panic("site catalog: " + err.Error())
		}
	})
	return append([]Site(nil), builtin...)
}
