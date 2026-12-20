# jarvS v1: platform support

Each target is tested, built and smoke-tested natively in CI before it is released. No target has been tried with a real model except macOS arm64.

| Target | CI runner (native) | Artifact | Minimum OS (not verified) |
|---|---|---|---|
| Linux x86_64, static musl | `ubuntu-22.04` | `.tar.gz` | kernel 5.6 |
| Linux aarch64, static musl | `ubuntu-22.04-arm` | `.tar.gz` | kernel 5.6 |
| macOS arm64 | `macos-15` | `.tar.gz` | 14 |
| macOS x86_64 | `macos-15-intel` | `.tar.gz` | 14 |
| Windows x86_64 | `windows-2025` | `.zip` | Windows 10 22H2 |
| Windows arm64 | `windows-11-arm` | `.zip` | Windows 11 |

- The arm64 Linux, arm64 Windows and Intel macOS labels are listed in GitHub's [runner reference data](https://github.com/github/docs/blob/main/data/reusables/actions/supported-github-runners.md) (checked December 2026).
- Minimum versions are proposals. Each must be checked against what Ollama supports on that OS, and tested, before it is published.
- Intel macOS is the first candidate to drop if runners or Ollama stop supporting it.
- Ollama is a separate install and is not bundled.

## Releases

- A plain GitHub Actions workflow builds the archives: all six targets have native runners and no installers are generated. `cargo-dist` was considered and not spiked; revisit it for package managers.
- Each release: semantic version, changelog, SHA-256 per archive, `jarvs --version` with commit hash, install, upgrade and uninstall steps.
- Unsigned at first. macOS and Windows will warn; the docs say so. Signing needs certificates the owner does not have in this repository.
- The database carries a schema version and an older binary refuses a newer database. Rollback means installing the previous version with an empty data folder; no migration exists yet.
- Tags and releases are created only when the owner says so.
