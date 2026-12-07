# One check command for this repo: format, lint, tests.
# Portable make (GNU and BSD), so it runs on Linux and macOS alike.

.PHONY: check fmt build test run

check:
	cargo fmt --all -- --check
	cargo clippy --all-targets --locked -- -D warnings
	cargo test --locked

fmt:
	cargo fmt --all

build:
	cargo build --locked

test:
	cargo test --locked

run:
	cargo run --locked -- serve
