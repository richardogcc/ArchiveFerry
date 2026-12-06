default:
    @just --list

check:
    cargo fmt --all --check
    cargo clippy --locked --workspace --all-targets -- -D warnings

build:
    cargo build --workspace --release --locked

web-build:
    npm --prefix apps/web run build

desktop-check: web-build
    cargo clippy --locked --manifest-path apps/desktop/src-tauri/Cargo.toml -- -D warnings

desktop: web-build
    cargo run --release --locked --manifest-path apps/desktop/src-tauri/Cargo.toml

bundle:
    python3 scripts/bundle_desktop.py

test:
    cargo test --workspace --locked
    cargo build --locked
    python3 tests/end_to_end.py

audit:
    cargo deny check advisories licenses sources
    gitleaks git --redact

package:
    python3 scripts/package.py

release-dry-run: check test audit package
    python3 scripts/validate_sboms.py

release version:
    just check
    just audit
    python3 scripts/publish.py "{{version}}"

benchmark files="1000": build
    python3 benchmarks/local.py --files "{{files}}"
