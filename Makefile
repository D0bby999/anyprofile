# SPDX-License-Identifier: AGPL-3.0-or-later
WAILS       ?= $(shell command -v wails 2>/dev/null || echo $(HOME)/go/bin/wails)
GOVULNCHECK ?= $(shell command -v govulncheck 2>/dev/null || echo $(HOME)/go/bin/govulncheck)
FURY_CONFIG := tools/fury-config/target/release/fury-config
ANYPROFILE_VIEW := build/anyprofile-view
APP         := build/bin/AnyProfile.app
# The app's version, from wails.json; the in-app updater compares against it.
VERSION     ?= $(shell sed -n 's/.*"productVersion": *"\([^"]*\)".*/\1/p' wails.json)
LDFLAGS     := -X github.com/D0bby999/anyprofile/internal/update.Current=$(VERSION)
# The installed AnyMobile runtime, for `make mobile-bench`.
MOBILE_RUNTIME ?= $(HOME)/Library/Application Support/AnyProfile/mobile/runtime
BENCH_RUNS     ?= 3
BENCH_OUT      ?= build/mobile-bench

.PHONY: dev build build-windows fury-config anyprofile-view prop-seal cli test test-integration lint mobile-bench mobile-faststart

prop-seal:
	@mkdir -p internal/mobile/avo/embed
	CGO_ENABLED=0 GOOS=linux GOARCH=arm64 go build -trimpath -ldflags="-s -w" -o build/ap-prop-seal-arm64 ./cmd/ap-prop-seal
	gzip -9 -n -c build/ap-prop-seal-arm64 > internal/mobile/avo/embed/ap-prop-seal-arm64.gz
	CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -trimpath -ldflags="-s -w" -o build/ap-prop-seal-amd64 ./cmd/ap-prop-seal
	gzip -9 -n -c build/ap-prop-seal-amd64 > internal/mobile/avo/embed/ap-prop-seal-amd64.gz
	@rm -f build/ap-prop-seal-arm64 build/ap-prop-seal-amd64

cli:
	@mkdir -p build
	go build -o build/anyprofile-cli ./cmd/anyprofile-cli

fury-config:
	cd tools/fury-config && cargo build --release --locked

anyprofile-view: tools/anyprofile-view/main.swift
	@mkdir -p build
	swiftc -O -framework AppKit -framework AVFoundation -framework CoreGraphics \
		-framework CoreImage -framework ImageIO -framework Metal -framework QuartzCore \
		tools/anyprofile-view/main.swift -o $(ANYPROFILE_VIEW)

dev: fury-config
	$(WAILS) dev

# Signing identity: "AnyProfile Dev" from scripts/make-dev-cert.sh when it
# exists; ad hoc otherwise. Without an Apple Team ID, macOS still keys
# Keychain "Always Allow" to each build's cdhash, so a rebuild asks again,
# once, at launch (secrets.Vault: one Keychain item for every secret).
SIGN_ID ?= $(shell security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n 1 | grep . || (security find-identity -v -p codesigning 2>/dev/null | grep -q '"AnyProfile Dev"' && echo 'AnyProfile Dev' || echo -))
# A release signed with a Developer ID adds the hardened runtime and a secure
# timestamp, which notarization requires (release.yml sets both).
SIGN_FLAGS ?=

# wails build signs the bundle ad hoc; adding the helper breaks that seal,
# so the bundle is re-signed after the copy. --deep signs nested bundles but
# not a bare executable sitting in Resources: fury-config kept the ad hoc
# signature Rust gives arm64 binaries, and Apple's notary service rejected the
# archive for it. It is signed on its own first, then sealed by the bundle.
build: prop-seal fury-config anyprofile-view
	$(WAILS) build -clean -platform darwin/arm64 -ldflags "$(LDFLAGS)"
	cp $(FURY_CONFIG) $(APP)/Contents/Resources/fury-config
	cp $(ANYPROFILE_VIEW) $(APP)/Contents/Resources/anyprofile-view
	codesign --force $(SIGN_FLAGS) --sign "$(SIGN_ID)" $(APP)/Contents/Resources/fury-config
	codesign --force $(SIGN_FLAGS) --entitlements tools/anyprofile-view/entitlements.plist --sign "$(SIGN_ID)" $(APP)/Contents/Resources/anyprofile-view
	codesign --force --deep $(SIGN_FLAGS) --entitlements build/darwin/entitlements.plist --sign "$(SIGN_ID)" $(APP)
	codesign --verify --deep --strict $(APP)

# The disk image people download (open it, drag AnyProfile to Applications).
dmg: build
	scripts/make-dmg.sh $(APP) build/bin/AnyProfile-macos-arm64.dmg

# Windows x64 app and installer. Runs on Windows (Git Bash): fury-config needs
# the MSVC Rust toolchain and the installer NSIS. CI runs the same steps in
# .github/workflows/windows.yml. Output: build/bin/AnyProfile-amd64-installer.exe.
build-windows: prop-seal fury-config
	mkdir -p build/bin
	cp $(FURY_CONFIG).exe build/bin/fury-config.exe
	$(WAILS) build -platform windows/amd64 -nsis -ldflags "$(LDFLAGS)"

test: fury-config
	go test ./internal/... -count=1
	cd frontend && npm run typecheck && npm test

# Needs ANYPROFILE_TEST_FURY_APP=<path to a verified Fury.app>.
test-integration: fury-config
	go test -tags integration ./internal/launcher/ ./internal/service/ -count=1 -v

# Headless VM benchmark: create, boot, idle CPU/RSS, screenshot, stop, disk.
# Writes BENCH_RUNS JSON lines and a CSV under BENCH_OUT. Needs a runtime.
mobile-bench:
	RUNS=$(BENCH_RUNS) MOBILE_RUNTIME="$(MOBILE_RUNTIME)" scripts/mobile-bench.sh "$(BENCH_OUT)"

# Save/thaw one device five times, then prove a cold boot loses the RAM marker.
mobile-faststart:
	ANYPROFILE_MOBILE_RUNTIME="$(MOBILE_RUNTIME)" go test -tags vmintegration \
	  -run TestFastStart -count=1 -v -timeout 30m ./internal/mobile/vm/

lint:
	./scripts/check-spdx.sh
	gofmt -l . | (! grep .) || (echo "gofmt needed" >&2; exit 1)
	go vet ./...
	GOOS=windows GOARCH=amd64 CGO_ENABLED=0 go vet -tags "integration network keychain" ./...
	$(GOVULNCHECK) ./...
	cd frontend && npm audit --omit=dev
	cd tools/fury-config && cargo clippy --release --locked -- -D warnings
