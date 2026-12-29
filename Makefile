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

.PHONY: dev build build-windows frontend fury-config anyprofile-view prop-seal cli dmg test lint smoke qa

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
	cargo build --release --target $(ARCH) -p anyprofile-cli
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
	@mkdir -p build/bin
	rm -rf build/bin/$(APP_NAME).app
	ditto "$(APP)" build/bin/$(APP_NAME).app
	codesign --verify --deep --strict build/bin/$(APP_NAME).app

dmg: build
	scripts/make-dmg.sh "$(APP)" build/bin/AnyProfile-macos-arm64.dmg

build-windows: frontend
	RUSTFLAGS="-C target-feature=+crt-static" cargo build --manifest-path tools/fury-config/Cargo.toml --release --locked
	RUSTFLAGS="-C target-feature=+crt-static" cargo build --manifest-path tools/anyprofile-view-win/Cargo.toml --release --locked
	mkdir -p apps/desktop/src-tauri/resources
	cp "$(FURY_TARGET)/release/fury-config.exe" apps/desktop/src-tauri/resources/fury-config.exe
	cp "$(VIEW_WIN_TARGET)/release/anyprofile-view-win.exe" apps/desktop/src-tauri/resources/anyprofile-view.exe
	cd apps/desktop/src-tauri && cargo tauri build --target x86_64-pc-windows-msvc --bundles nsis --config tauri.windows.conf.json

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
