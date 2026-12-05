default:
    @just --list

check:
    cargo fmt --all --check
    cargo clippy --locked --workspace --all-targets -- -D warnings

build:
    cargo build --workspace --release --locked

test:
    cargo test --workspace --locked
    cargo build --locked
    python3 tests/end_to_end.py

audit:
    cargo deny check advisories licenses sources
    gitleaks git --redact
