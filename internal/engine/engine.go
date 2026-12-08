// SPDX-License-Identifier: AGPL-3.0-or-later

package engine

import (
	"context"
	"fmt"

	"github.com/D0bby999/anyprofile/internal/store"
)

type Version struct {
	Engine   string `json:"engine"`
	Version  string `json:"version"`
	Chromium string `json:"chromium"`
}

type Status struct {
	Version
	Installed bool   `json:"installed"`
	Problem   string `json:"problem"`
}

type Progress func(done, total int64)

type Runtime struct {
	UserDataDir string
	RelayPort   int
	CDP         bool
	CDPPipe     bool
	CookieKey   []byte
	StartURLs   []string
	FreshStart  bool
	Extensions  []string
}

type LaunchSpec struct {
	Binary   string
	Args     []string
	Env      []string
	EnvUnset []string
	Pipes    [][]byte
	CDPPipe  bool
	Warning  string
}

type Identity struct {
	PersonaID string
	Platform  string
	Meta      store.EngineMeta
	SeedHex   string
}

type SeedComposer interface {
	ComposeIdentity(ctx context.Context, version string, roll uint64) (Identity, error)
}

func WindowName(p store.Profile) string {
	if p.Serial > 0 {
		return fmt.Sprintf("#%d %s", p.Serial, p.Name)
	}
	return p.Name
}

type PrimaryLanguageProbe interface {
	ProbeSeesPrimaryLanguageOnly() bool
}

type Engine interface {
	ID() string
	Releases() []Release
	Status(ctx context.Context, version string) Status
	Install(ctx context.Context, version string, progress Progress) error
	Remove(version string) error
	NewIdentity(ctx context.Context, roll uint64) (Identity, error)
	UsesCookieKey() bool
	PrepareProfile(p store.Profile, rt Runtime) error
	BuildLaunch(ctx context.Context, p store.Profile, rt Runtime) (LaunchSpec, error)
}
