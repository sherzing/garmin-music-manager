# One check command for this repo: format, lint, tests.
# Portable make (GNU and BSD), so it runs on Linux and macOS alike.

.PHONY: check check-desktop check-remote fmt build test run install package

check:
	cargo fmt --all -- --check
	cargo clippy --all-targets --locked -- -D warnings
	cargo test --locked
	sh packaging/test-setup.sh

fmt:
	cargo fmt --all

build:
	cargo build --locked

test:
	cargo test --locked

run:
	cargo run --locked -- serve

# Installs the gmm program for this user (into ~/.cargo/bin, or the folder
# named with ROOT=<folder>, which gets a bin/ below it).
# The desktop app (desktop/, the program `wristband`): lint, tests, and the
# self-check, which opens its window and reads the page back (spec 04 WA8).
# Needs the system's window and web-view libraries. macOS has them. On
# Ubuntu: libwebkit2gtk-4.1-dev and libgtk-3-dev, and xvfb where there is no
# screen. `make check` leaves the desktop app out, so it runs everywhere.
check-desktop:
	cargo clippy -p wristband --all-targets --locked -- -D warnings
	cargo test -p wristband --locked
	cargo build -p wristband --locked
	sh desktop/self-check.sh target/debug/wristband

install:
	root="$(ROOT)"; cargo install --path . --locked --force $${root:+--root "$$root"}

# Runs the checks on another computer over SSH, for the other operating
# system: make check-remote REMOTE=<ssh host>
# That computer needs a clone of this repo (REMOTE_DIR, below its home
# folder), cargo, ffmpeg and a Chromium or Chrome. The host is given on the
# command line or in the environment, so no machine name is kept here.
REMOTE_DIR ?= dev/garmin-music-manager
# What to make there: REMOTE_MAKE="check check-desktop" adds the desktop app.
REMOTE_MAKE ?= check
check-remote:
	@test -n "$(REMOTE)" || { echo "usage: make check-remote REMOTE=<ssh host> [REMOTE_DIR=<clone below the home folder>]"; exit 2; }
	ssh -o BatchMode=yes $(REMOTE) 'export PATH="/opt/homebrew/bin:/usr/local/bin:$$HOME/.cargo/bin:$$PATH"; cd "$(REMOTE_DIR)" && git pull -q --ff-only && make $(REMOTE_MAKE)'

# Makes the package to copy to another computer of the same kind:
# dist/garmin-music-manager-<version>-<os>-<arch>.tar.gz with gmm, setup.sh,
# an example config, a README and VERSION. Builds the release program first;
# with BIN=<a gmm program> it packs that file instead. DIST=<folder> puts the
# archive elsewhere.
DIST ?= dist
package:
	@bin="$(BIN)"; \
	if [ -z "$$bin" ]; then cargo build --release --locked || exit 1; bin=target/release/gmm; fi; \
	sh packaging/package.sh "$$bin" "$(DIST)"
