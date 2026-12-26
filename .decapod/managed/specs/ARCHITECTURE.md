# Architecture

## Current Facts

`Cargo.toml` defines one Rust 2024 package named `jalapeno`, at version
`0.0.2`, with no dependencies and a narrow source whitelist for publication.
`src/lib.rs` exposes `audio` and `visual` under `#![forbid(unsafe_code)]`.
`audio::Tone` validates parameters and streams additive mono PCM16 WAV, and can
prepare an `audio::ToneStream` via `Tone::stream` / `Tone::stream_with_envelope`.
`audio::ToneStream` (prepared from `audio::StreamConfig` and optional
`audio::Envelope`) stores up to 32 pre-filtered below-Nyquist partials in a
fixed-size inline array and fills caller-provided `&mut [f32]` mono blocks with
retained phase and sample position. `visual::Icon` validates parameters, samples
harmonic contours and exports SVG. `src/main.rs` parses options and delegates
synthesis to this public library. Its output helper writes a temporary sibling
and installs it without replacement. There are no engine dependencies, recipe
parser, server or persistent application state; live consumers own stereo
interleaving/panning, mixing, spatialization and bounded-queue scheduling.

```text
CLI arguments -> src/main.rs -> audio::Tone -> streamed WAV
                             -> visual::Icon -> geometry / SVG
Rust / live engine consumers -> audio::ToneStream -> caller-owned &mut [f32] blocks
                             -> same public synthesis modules
```

## Direction

The Rust synthesis core is authoritative and engine agnostic. Start with one
publishable `jalapeno` package containing the useful core library and standalone
CLI. Split workspace packages only where dependency isolation or independent
adapter versioning requires it; logical boundaries are not mandatory crates.

```text
CLI / Rust consumers / Godot / Unity / Unreal / custom applications
                         |
                  Rust synthesis core
             audio          visual
                         |
            render buffers and optional exports
```

- `audio`: oscillators and partials, envelopes, modulation, effects, stereo mixing,
  note/tempo/track sequencing, automation, transitions and bounded streaming.
- `visual`: harmonic coefficients, paths, geometry, transforms, icons, UI states,
  patterns, animation, contour morphing and extensible procedural lettering.
- `render`: audio buffers, WAV, SVG, RGBA, optional PNG and explicit optional codecs.
- Recipe schema/validation: mathematical descriptions and deterministic seeded
  parameters shared by CLI and applications, not encoded audio/image payloads.
- `bindings/godot`: thin gdext GDExtension returning Godot images/textures, audio
  and geometry; all synthesis calls the core.
- `bindings/unity`: isolated portable C ABI plus thin C# native-plugin adapter.
- `bindings/unreal`: the same ABI with C++ wrappers; Rust owns no engine objects.

Core synthesis must require no daemon, server, database, network, telemetry or
external executable. Engine libraries, export codecs and heavyweight conveniences
must not enter the default core dependency graph. Prefer dependency-free math and
small feature-gated serialization/export tooling. No adapter reimplements algorithms.

## Concurrency and Runtime Model

Rendering is synchronous. Tone WAV export uses constant scratch storage (2048
bytes) and no per-sample allocation; `ToneStream` uses fixed inline storage for
up to 32 partials and performs no heap allocation, file I/O or blocking work in
`fill`, `reset`, `seek`, `release` or `set_envelope`. CLI parsing and icon
sampling allocate, and file exports block. No hard real-time OS scheduling
guarantee is claimed by the crate, though `ToneStream::fill` is non-allocating
and non-blocking for engine audio-producer paths. Icons have bounded sample
counts and canvas dimensions. No threads, async runtime or background process
are introduced.

## Topology

The diagram above describes current execution in one local process. The planned
core/adapter topology in Direction is future work, with no runtime network links.

### Decapod Governance & State Topology (`v0.204.0`, `#8`)

Repository governance follows Decapod's four-plane Terraform state/ops separation
(`[repo].backend = "local"`, `[state].backend = "sidecar"`, `private_only = true`):

- **Plane 1 (Project repository — declarative contract & signed specs):**
  `DecapodLabs/jalapeno` tracks `.decapod/config.toml`, `.decapod/governance.json`,
  and `.decapod/managed/specs/*`.
- **Planes 2 & 3 (Memoria sidecar repository — orchestration, knowledge & audit archive):**
  Private sibling bare Git repository `DecapodLabs/jalapeno.decapod` (local sibling
  `<parent>/jalapeno.decapod`, remote `https://github.com/DecapodLabs/jalapeno.decapod.git`,
  `private_only = true`), hosting `refs/decapod/frontier/active`, `refs/decapod/meta/manifest`,
  remote-CAS `refs/decapod/leases/*`, `refs/decapod/governance/*`, and the 36 verified
  `refs/decapod/migration/sqlite-export/*` table exports (38 refs pushed at cutover;
  `179,745` bytes raw Git objects / `1.3 MiB` on disk).
- **Plane 4 (Host-local custody witnesses — never committed):**
  Gitignored `.decapod/data/witnesses.db` (0 legacy witnesses migrated; never pushed to
  either `DecapodLabs/jalapeno` or `DecapodLabs/jalapeno.decapod`).
- **Retired SQLite baseline:** Legacy `.decapod/data/decapod.db` (`7,188,480` bytes /
  `6.9 MiB`, SHA-256 `fac386744f84b46a2912882889574e65d5395e31f6509477548934439a94f30c`)
  was migrated via `decapod state migrate` (`v0.204.0`) and retired to gitignored local
  backup `.decapod/data/decapod.db.pre-v1-backup` (`decapod state verify`: 36 tables,
  11,696 source rows -> 1,268 exported rows + 10,428 reclaimed ephemeral broker read-amplification
  rows / `3,926,917` bytes reclaimed, 0 row-count mismatches, 0 SHA-256 mismatches,
  `backup_sha256_intact = true`, `verified_ok = true`). No active `decapod.db` is recreated
  under normal sidecar operation.

## Execution Path

`main` matches help/version or parses `tone`/`icon` options, validates input, then
calls the corresponding core exporter. Numeric/usage errors exit 2; output I/O
errors exit 3. The temporary file is cleaned up on an ordinary export failure.

## Deployment Topology

Current use is `cargo run`/`cargo build` or a Rust dependency by path. CI runs the
same check script on Linux/macOS/Windows. Native Decapod readiness currently
uses a reviewed macOS ARM64 tool layout; it does not prove the hosted matrix ran.
`.release-plz.toml` configures Conventional Commit changelog/version PRs and the
`release-plz.yml` workflow runs only on `main` or a manual `main` dispatch. It uses
the shared DecapodLabs release-manager GitHub App for PR/tag operations and the
Actions `release` environment for the initial crates.io credential.
`release_always = false` limits publication to merging the intended
`release-plz-*` PR. Release-plz owns crate publication and version tags;
cargo-dist owns GitHub release artifacts. Its 0.32.0 `release.yml` builds shell
and PowerShell installers, platform archives and checksums for configured
targets. Reviewed local edits scope permissions, serialize releases and make
GitHub release upload retries idempotent; `dist-workspace.toml` requires these
edits to be reviewed on cargo-dist upgrades. `v0.0.1` is published on crates.io
and GitHub Releases, `0.0.2` is reauthored in a Decapod-governed PR superseding
uncheckpointed `release-plz` PR #6 (leaving crates.io/tag publication gated by
the release authority), and there is still no engine plugin.

## Data and Contracts

`Tone`, `Envelope`, `StreamConfig`, `ToneStream`, `Icon`, `Shape` and `Point`
are small public Rust synthesis types. They contain parameters or bounded
oscillator state, not recorded assets. There is no versioned JSON schema or
stable C ABI. Current argument, output and numeric contracts are in INTERFACES
and SEMANTICS. Existing output paths are never replaced by the CLI.

## Delivery Plan

Complete tones/icons, live `ToneStream` raw-float block synthesis, and
exact-candidate proof first, shipping `0.0.2` through the reviewed release
pipeline. Then add reusable richer synthesis, recipes and composition, the full
menu demo, and engines.

## Risks and Mitigations

Potential aliasing and discontinuities are addressed by omitting Nyquist partials
and applying short fades, without claiming perfect bandlimiting of envelopes.
Bounds limit duration/harmonics/geometry. Decoded-export and mathematical tests
protect real behavior. Specs distinguish the original roadmap from current code.

<!-- decapod:codebase-contract:start -->

## Codebase Contract Snapshot

- Core modules (4): `audio`, `lib`, `main`, `visual`
- Plugin/extension modules (0): none detected
- Build manifests (1): `Cargo.toml`
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `2e5e1198761149a53fd6389ff8c7bbe5c15e123476537a5bdc73101608cfb932`
- Significant implementation surfaces: `.github/` (4 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `scripts/` (2 files), `src/` (4 files), `tests/` (1 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->
