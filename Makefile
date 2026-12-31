# SPDX-License-Identifier: AGPL-3.0-or-later
SHELL           := /bin/bash
APP_NAME        := AnyProfile
ARCH            ?= $(shell if [ "$$(sysctl -n hw.optional.arm64 2>/dev/null)" = "1" ]; then echo aarch64-apple-darwin; else echo x86_64-apple-darwin; fi)
SWIFT_TARGET    := $(if $(filter aarch64-apple-darwin,$(ARCH)),arm64-apple-macos13.0,x86_64-apple-macos13.0)
export MACOSX_DEPLOYMENT_TARGET := 13.0
VERSION         ?= $(shell python3 -c 'import json; print(json.load(open("apps/desktop/src-tauri/tauri.conf.json"))["version"])')
CARGO_TARGET    ?= $(shell cargo metadata --format-version 1 --no-deps 2>/dev/null | python3 -c 'import sys,json; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null || echo target)
FURY_TARGET     ?= $(shell cargo metadata --manifest-path tools/fury-config/Cargo.toml --format-version 1 --no-deps 2>/dev/null | python3 -c 'import sys,json; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null || echo tools/fury-config/target)
VIEW_WIN_TARGET ?= $(shell cargo metadata --manifest-path tools/anyprofile-view-win/Cargo.toml --format-version 1 --no-deps 2>/dev/null | python3 -c 'import sys,json; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null || echo tools/anyprofile-view-win/target)
APP             := $(CARGO_TARGET)/$(ARCH)/release/bundle/macos/$(APP_NAME).app
FURY_CONFIG     := $(FURY_TARGET)/$(ARCH)/release/fury-config
ANYPROFILE_VIEW := build/anyprofile-view
SIGN_ID         ?= $(shell security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n 1 | grep . || (security find-identity -v -p codesigning 2>/dev/null | grep -q '"AnyProfile Dev"' && echo 'AnyProfile Dev' || echo -))
SIGN_FLAGS      ?=

MAC_BIN         := build/bin
.PHONY: dev build build-windows frontend fury-config anyprofile-view prop-seal cli dmg test lint smoke qa local-build local-smoke local-qa

frontend:
	npm --prefix frontend run typecheck && npm --prefix frontend run build

fury-config:
	cargo build --manifest-path tools/fury-config/Cargo.toml --release --target $(ARCH) --locked

anyprofile-view: tools/anyprofile-view/main.swift
	@mkdir -p build
	swiftc -O -target $(SWIFT_TARGET) -framework AppKit -framework AVFoundation -framework CoreGraphics \
		-framework CoreImage -framework ImageIO -framework Metal -framework QuartzCore \
		tools/anyprofile-view/main.swift -o $(ANYPROFILE_VIEW)

prop-seal:
	@mkdir -p crates/mobile-engine/embed
	cargo zigbuild --release --target aarch64-unknown-linux-musl -p ap-prop-seal
	gzip -9 -n -c $(CARGO_TARGET)/aarch64-unknown-linux-musl/release/ap-prop-seal > crates/mobile-engine/embed/ap-prop-seal-arm64.gz
	cargo zigbuild --release --target x86_64-unknown-linux-musl -p ap-prop-seal
	gzip -9 -n -c $(CARGO_TARGET)/x86_64-unknown-linux-musl/release/ap-prop-seal > crates/mobile-engine/embed/ap-prop-seal-amd64.gz

cli:
	cargo build --locked --release --target $(ARCH) -p anyprofile-cli
	@mkdir -p build
	cp $(CARGO_TARGET)/$(ARCH)/release/anyprofile-cli build/anyprofile-cli
	@bad=$$(otool -L build/anyprofile-cli | tail -n +2 | awk '{print $$1}' | grep -vE '^(/System/Library/|/usr/lib/|@executable_path/|@loader_path/)' || true); \
	if [ -n "$$bad" ]; then echo "Disallowed non-system dylibs in build/anyprofile-cli: $$bad" >&2; exit 1; fi

dev: fury-config
	cd apps/desktop/src-tauri && cargo tauri dev

build: frontend fury-config anyprofile-view
	rm -rf "$(APP)"
	cd apps/desktop/src-tauri && cargo tauri build --target $(ARCH) --bundles app
	cp "$(FURY_CONFIG)" "$(APP)/Contents/Resources/fury-config"
	cp "$(ANYPROFILE_VIEW)" "$(APP)/Contents/Resources/anyprofile-view"
	# Reject non-system dylibs (e.g. Homebrew) and wrong CPU slices before signing.
	@want_arch="$(if $(filter aarch64-apple-darwin,$(ARCH)),arm64,x86_64)"; \
	bad=0; while IFS= read -r -d '' f; do \
		file -b "$$f" | grep -q 'Mach-O' || continue; \
		lipo -archs "$$f" | grep -qw "$$want_arch" || { echo "Wrong arch in $$f (want $$want_arch): $$(lipo -archs "$$f")" >&2; bad=1; }; \
		deps=$$(otool -L "$$f" | tail -n +2 | awk '{print $$1}' | grep -vE '^(/System/Library/|/usr/lib/|@executable_path/|@loader_path/)' || true); \
		if [ -n "$$deps" ]; then echo "Disallowed non-system dylibs in $$f: $$deps" >&2; bad=1; fi; \
	done < <(find "$(APP)" -type f -print0); exit $$bad
	# Sign inside-out without --deep so each helper retains its own entitlements.
	codesign --force $(SIGN_FLAGS) --sign "$(SIGN_ID)" "$(APP)/Contents/Resources/fury-config"
	codesign --force $(SIGN_FLAGS) --entitlements tools/anyprofile-view/entitlements.plist --sign "$(SIGN_ID)" "$(APP)/Contents/Resources/anyprofile-view"
	codesign --force $(SIGN_FLAGS) --entitlements build/darwin/entitlements.plist --sign "$(SIGN_ID)" "$(APP)"
	codesign --verify --deep --strict "$(APP)"
	@mkdir -p "$(MAC_BIN)"
	rm -rf "$(MAC_BIN)/$(APP_NAME).app"
	ditto "$(APP)" "$(MAC_BIN)/$(APP_NAME).app"
	codesign --verify --deep --strict "$(MAC_BIN)/$(APP_NAME).app"

local-build:
	@test "$$(uname -s)" = Darwin || { echo 'Use make build-windows on Windows'; exit 1; }
	$(MAKE) build cli MAC_BIN=build/bin/local-qa SIGN_ID=- SIGN_FLAGS=
	@set -eu; cd build/bin/local-qa; tmp=$$(mktemp -d ./pack.XXXXXX); trap 'rm -rf "$$tmp"' EXIT; \
	ditto -c -k --norsrc --noextattr --keepParent AnyProfile.app "$$tmp/AnyProfile-local.zip"; \
	unzip -tq "$$tmp/AnyProfile-local.zip"; mv "$$tmp/AnyProfile-local.zip" .; \
	shasum -a 256 AnyProfile-local.zip

local-smoke:
	@set -eu; app=build/bin/local-qa/AnyProfile.app; \
	codesign --verify --deep --strict "$$app"; \
	if ioreg -n Root -d1 | grep -q '"CGSSessionScreenIsLocked"=Yes'; then \
		echo 'Unlock the Mac and run make local-smoke. GUI smoke did not run.' >&2; exit 1; \
	fi; \
	exe=$$(plutil -extract CFBundleExecutable raw "$$app/Contents/Info.plist"); \
	data=$$(mktemp -d); trap 'rm -rf "$$data"' EXIT; \
	ANYPROFILE_DATA_DIR="$$data" "$$app/Contents/MacOS/$$exe" --smoke-test --smoke-page mobile

local-qa: local-build
	$(MAKE) local-smoke

dmg: build
	scripts/make-dmg.sh "$(APP)" build/bin/AnyProfile-macos-arm64.dmg

build-windows: frontend
	RUSTFLAGS="-C target-feature=+crt-static" cargo build --manifest-path tools/fury-config/Cargo.toml --release --locked
	RUSTFLAGS="-C target-feature=+crt-static" cargo build --manifest-path tools/anyprofile-view-win/Cargo.toml --release --locked
	mkdir -p apps/desktop/src-tauri/resources
	cp "$(FURY_TARGET)/release/fury-config.exe" apps/desktop/src-tauri/resources/fury-config.exe
	cp "$(VIEW_WIN_TARGET)/release/anyprofile-view-win.exe" apps/desktop/src-tauri/resources/anyprofile-view.exe
	cd apps/desktop/src-tauri && cargo tauri build --target x86_64-pc-windows-msvc --bundles nsis --config tauri.windows.conf.json
	bash scripts/stage-nsis.sh "$(CARGO_TARGET)/x86_64-pc-windows-msvc/release"

test:
	cargo test --workspace
	cd frontend && npm run typecheck && npm test

lint:
	cargo clippy --workspace --all-targets -- -D warnings
	cd frontend && npm run typecheck

smoke: frontend
	cargo run -p anyprofile-desktop -- --smoke-test

qa:
	/Users/dobby/.agents/skills/desktop-qa/scripts/run-desktop-qa.sh .
