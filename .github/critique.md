# Ether Repository Review Standards

This repository adheres to strict hexagonal architecture, open-core, and deterministic-contract guidelines:

## 1. Hexagonal Architecture & Dependency Inversion

- **Layer Separation**:
  - `crates/ether-core/src/domain/`: Pure domain entities, value objects, lifecycle events, and error types. No serialization derives, no I/O, and no infrastructure imports.
  - `crates/ether-core/src/ports/`: Port traits (`ContainerRuntime`, `SandboxStateRepository`, `EventSink`). Depends only on `domain`.
  - `crates/ether-core/src/application/`: Use-case orchestrators that depend strictly on `domain` and `ports`. Zero `std::fs`, `std::net`, `std::process`, `tokio::fs`, `tokio::net`, or `serde` imports.
  - `crates/ether-core/src/infrastructure/`: Concrete adapters (manifest loader, JSONL event sink, Unix socket transport).
  - `crates/ether-cli/`: Presentation only. Parses arguments, renders output, and contains no business logic.
- **Fitness Verification**: Boundary invariants are enforced by `crates/ether-core/tests/architecture.rs`.

## 2. Open-Core Feature Discipline

- Both `ether-core` and `ether-cli` declare `default = ["oss"]`, `oss = []`, and `pro = []`.
- The CLI depends on `ether-core` with `default-features = false` and forwards `oss` and `pro`.
- `BuildEdition` is the single compile-time edition authority. `--features pro` must compile using only public, FOSS code and no private submodules.
- `ether-core` must never depend on `clap`, `ether-cli`, or private path dependencies.

## 3. Pure-Rust Dependency Policy

- The dependency tree for `--workspace --all-features` must contain zero `openssl-sys` and no native TLS/C bindings.
- `http` is acceptable as a pure-Rust HTTP primitive; TLS or OpenSSL-backed HTTP clients are not.

## 4. Deterministic Output Contracts

- CLI `--json` output is one compact line with one trailing newline and fixed envelope field order: `ok`, `command`, `sandbox_id`, `timestamp`, `data`, `error`. `timestamp` is fixed to `null` in Phase 1 so output stays byte-identical across runs. No environment data or unordered maps. Successes emit `ok: true`, `error: null`; failures emit `ok: false`, `data: null`, and `error: { code, message }` with stable codes (e.g. `invalid_manifest`, `manifest_parse`, `manifest_read`, `workspace`). `sandbox_id` is `"ether"` (or the manifest sandbox name) for `up` and `null` for `doctor`, `init`, `down`, `status`, and `prune`.
- Command payloads are nested under `data`: stub commands emit `{ status: "stub", worktree, edition }`; `up` adds `manifest_source` (`"file"` or `"zero-file-default"`); `init` emits `{ manifest: ".ether.toml", gitignore: ".gitignore", manifest_written, gitignore_updated }`; `doctor` emits `edition`, `status` (`ok` / `degraded` / `unavailable`), `engine`, `version`, `socket_path`, `rootless`, `arch` (`x86_64` / `aarch64`), `os`, and `warnings`. Unavailable runtimes are valid diagnostics and still exit 0. Invalid manifests return a failure envelope and exit non-zero.
- JSONL lifecycle events use fixed key order (`schema_version`, `sandbox_id`, `kind`), compact serialization, one trailing newline per event, and snake_case kinds.
- Application call ordering (event emission, runtime calls, repository persistence) is pinned by recording fakes.

## 5. Testing & Verification

- 100% test pass rate under both default (`oss`) and `--features pro` builds.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` are required quality gates.
- Workflows are validated with `rhysd/actionlint@v1.7.12`.
- Prefer unit/application tests with fakes over real OS side effects in Phase 1 stubs.
