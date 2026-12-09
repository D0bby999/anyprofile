// SPDX-License-Identifier: AGPL-3.0-or-later

package anybrowser

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/store"
)

const seedDraws = 24

var errEngineMissing = errors.New("engine binary is not installed")

const canvasNoiseForNewProfiles = true

type Composition struct {
	Servable bool
	Cores    int
	MemGiB   int
}

var (
	compositionCPU   = regexp.MustCompile(`(?m)^cpu\s+\S+\s+\S+\s+(.+)$`)
	compositionMem   = regexp.MustCompile(`(?m)^memory\s+\S+\s+\S+\s+(.+)$`)
	compositionCores = regexp.MustCompile(`cores-(\d+)`)
	compositionGiB   = regexp.MustCompile(`gib-(\d+)`)
)

func ParseComposition(out string) (Composition, error) {
	cpu := compositionCPU.FindStringSubmatch(out)
	if cpu == nil {
		return Composition{}, errors.New("explain output has no cpu line")
	}
	value := cpu[1]
	if strings.Contains(value, "inherited") {
		return Composition{}, nil
	}
	cores := compositionCores.FindStringSubmatch(value)
	if cores == nil {
		return Composition{}, fmt.Errorf("unrecognised cpu composition %q", value)
	}
	n, err := strconv.Atoi(cores[1])
	if err != nil || n <= 0 {
		return Composition{}, fmt.Errorf("unrecognised cpu core count %q", cores[1])
	}
	c := Composition{Servable: true, Cores: n}
	if mem := compositionMem.FindStringSubmatch(out); mem != nil {
		if gib := compositionGiB.FindStringSubmatch(mem[1]); gib != nil {
			if g, err := strconv.Atoi(gib[1]); err == nil && g > 0 {
				c.MemGiB = g
			}
		}
	}
	return c, nil
}

func (c Composition) Complete() bool { return c.Servable && c.MemGiB > 0 }

func drawServable(draw func() string, compose func(seed string) (Composition, error), attempts int) (string, Composition, bool, error) {
	for i := 0; i < attempts; i++ {
		seed := draw()
		if seed == "" {
			return "", Composition{}, false, nil
		}
		c, err := compose(seed)
		if err != nil {
			return "", Composition{}, false, err
		}
		if c.Servable {
			return seed, c, true, nil
		}
	}
	return "", Composition{}, false, nil
}

func (a *AnyBrowser) ComposeIdentity(ctx context.Context, version string, roll uint64) (engine.Identity, error) {
	cores, mem := a.hostInfo()
	host := store.EngineMeta{HWC: cores, MemGiB: mem, CanvasNoise: canvasNoiseForNewProfiles}
	if !a.composeSeeds {
		return engine.Identity{PersonaID: a.persona, Platform: platform, Meta: host}, nil
	}
	seed, comp, ok, err := drawServable(randomSeed, func(seed string) (Composition, error) {
		c, err := a.compose(ctx, version, seed)
		if err != nil {
			return c, err
		}
		c.Servable = c.Complete()
		return c, nil
	}, seedDraws)
	if err := ctx.Err(); err != nil {
		return engine.Identity{}, err
	}
	if err != nil {
		if errors.Is(err, errEngineMissing) {
			return engine.Identity{}, errors.New("AnyBrowser is not installed; install it before creating a profile")
		}
		return engine.Identity{}, fmt.Errorf("compose profile identity: %w", err)
	}
	if !ok {
		// Low-spec hosts (e.g. 2-core Windows VMs) sit below every catalogue machine;
		// Chrome serves cpu/memory as host-inherited, so pin a seed with host specs.
		if cores < 4 || mem < 8 {
			if fallback := randomSeed(); fallback != "" {
				return engine.Identity{PersonaID: a.persona, Platform: platform, Meta: host, SeedHex: fallback}, nil
			}
		}
		return engine.Identity{}, errors.New("no machine this host can serve was found; refusing to pin an impossible one")
	}
	meta := store.EngineMeta{HWC: comp.Cores, MemGiB: comp.MemGiB, CanvasNoise: canvasNoiseForNewProfiles}
	if meta.HWC <= 0 {
		meta.HWC = cores
	}
	if meta.MemGiB <= 0 {
		meta.MemGiB = mem
	}
	return engine.Identity{PersonaID: a.persona, Platform: platform, Meta: meta, SeedHex: seed}, nil
}

func (a *AnyBrowser) compose(ctx context.Context, version, seed string) (Composition, error) {
	r, err := a.release(version)
	if err != nil {
		return Composition{}, err
	}
	bin := filepath.Join(a.dir(version), filepath.FromSlash(r.Bin))
	if _, err := os.Stat(bin); err != nil {
		return Composition{}, fmt.Errorf("%w: %s", errEngineMissing, bin)
	}
	dir, err := os.MkdirTemp("", "anyprofile-compose-")
	if err != nil {
		return Composition{}, err
	}
	defer os.RemoveAll(dir)
	if err := os.Chmod(dir, 0o700); err != nil {
		return Composition{}, err
	}
	runCtx, cancel := context.WithTimeout(ctx, 20*time.Second)
	defer cancel()
	cmd := exec.CommandContext(runCtx, bin,
		"--fingerprint="+seed,
		"--fingerprint-platform="+platform,
		"--fingerprint-explain",
		"--disable-gpu",
		"--no-first-run",
		"--hide-crash-restore-bubble",
		"--user-data-dir="+dir,
	)
	cmd.WaitDelay = 5 * time.Second
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	out, err := cmd.Output()
	if err != nil {
		return Composition{}, fmt.Errorf("fingerprint explain: %w: %s", err, strings.TrimSpace(stderr.String()))
	}
	return ParseComposition(string(out))
}

func randomSeed() string {
	b := make([]byte, 8)
	if _, err := rand.Read(b); err != nil {
		return ""
	}
	return hex.EncodeToString(b)
}
