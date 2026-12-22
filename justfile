# tessari-chat — daily commands (run from the workspace root)

# Debug build
build:
    cargo build

# Release build (needed before bundling)
release:
    cargo build --release

# Run the app from cargo (debug)
run: build
    cargo run -p tessari-chat-app

# Build the macOS .app bundle (implies release; refuses stale binaries)
bundle: release
    sh deploy/macos/build-app-bundle.sh

# Build the bundle and open it
launch: bundle
    open target/tessari-chat.app

# Stop the app and any embedded llama-server it spawned
stop:
    -pkill -f "tessari-chat.app"
    -pkill -f "llama-server"

# Full quality gate: format, lint with warnings denied, all tests
check: fmt
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo test --workspace

# Format check only
fmt:
    cargo fmt --all --check

# Apply formatting
fmt-fix:
    cargo fmt --all

# Workspace structure canon conformance (exit 0 = conforms)
# Waivers (recorded project decisions):
# - RS-MOD-THINLIB: constants/observability are thin crates by design (version + theme tokens)
# - RS-DEP-INFRASTRUCTURE: infrastructure -> core edge is the engine adapter seam
structure:
    python3 /opt/work/code/ai-agent-framework/skills/bgv-rust-developer/assets/tools/rust_structure_check.py \
        --kind library --prefix tessari-chat \
        --waive "RS-MOD-THINLIB:constants crate is a thin version/constants lib by design" \
        --waive "RS-MOD-THINLIB:observability crate is a thin logging shim by design" \
        --waive "RS-DEP-INFRASTRUCTURE:engine adapters in infrastructure implement core Engine trait"

# Clean build artifacts
clean:
    cargo clean

# Push dev (requires BGV_ALLOW_PUSH=1 per session authorization)
push:
    BGV_ALLOW_PUSH=1 git push origin dev
