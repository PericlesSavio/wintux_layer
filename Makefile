.PHONY: build check check-games format lint test test-release

build:
	cargo build --release --locked

# Everything that must pass before each version.
check: format lint test test-release

format:
	cargo fmt --all --check
	rustfmt --check --edition 2024 crates/app/tests/programs/*.rs

lint:
	cargo clippy --workspace --all-targets --locked -- -D warnings

test:
	cargo test --workspace --locked

test-release:
	cargo test --workspace --locked --release

# Real games, which are not in the repository, against approved pictures.
check-games: build
	games/check.py $(ARGS)
