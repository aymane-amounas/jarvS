# jarvS

A local model reads one folder you choose and proposes changes. Nothing is written until you approve the exact diff.

It runs no commands, installs nothing and talks only to [Ollama](https://ollama.com) on your machine.

> **Pre-release.** The tests pass on six targets, but nobody outside the project has used it yet. Keep your work under version control.

## Install

1. Install [Ollama](https://ollama.com/download).
2. Download the archive for your system from [Releases](https://github.com/lethebyte/jarvS/releases), with its `.sha256` file.

| System | Archive ends in |
|---|---|
| Linux, Intel or AMD | `linux-x86_64.tar.gz` |
| Linux, ARM | `linux-aarch64.tar.gz` |
| macOS, Apple silicon | `macos-arm64.tar.gz` |
| macOS, Intel | `macos-x86_64.tar.gz` |
| Windows, Intel or AMD | `windows-x86_64.zip` |
| Windows, ARM | `windows-aarch64.zip` |

3. Check it, unpack it, and move `jarvs` somewhere on your `PATH`.

```bash
shasum -a 256 -c jarvs-v0.2.0-*.sha256
```

Each archive also has a build provenance record that shows it was built by this repository's release workflow. Version 0.2.0 was built before the repository moved to the lethebyte organization, so its record is under `aymane-amounas`:

```bash
gh attestation verify jarvs-v0.2.0-*.tar.gz --owner aymane-amounas
```

The binaries are not signed. macOS may block the first start: allow it under System Settings, Privacy & Security. Windows SmartScreen may ask you to confirm.

From source, with Rust 1.89 or newer and a C compiler:

```bash
cargo install --locked --git https://github.com/lethebyte/jarvS jarvs-cli
```

## First run

```bash
jarvs model pull qwen2.5-coder:3b
```

```bash
jarvs init path/to/a/project
```

```bash
jarvs run "What does this project do?"
```

Then ask for a change. jarvS prints the whole diff and asks you to type the first four characters of its digest. If the screen is not a terminal it leaves the proposal pending:

```bash
jarvs approve RUN_ID --digest DIGEST
```

| Command | What it does |
|---|---|
| `jarvs doctor` | Checks the model, the folder and the records |
| `jarvs history`, `jarvs show ID` | What was asked, decided and written |
| `jarvs reject ID` | Discards a proposal |
| `jarvs forget ID`, `jarvs forget --all` | Deletes stored runs |
| `jarvs model list` | Local models |

## Which model

Small fixed tasks ([`scripts/eval.py`](scripts/eval.py)) on an 8 GB Apple M3, one run each. The prompt was tuned on the first set; the second set was not used for tuning.

| Model | First set | Second set (`--second`) |
|---|---|---|
| `qwen2.5-coder:3b` | 4 of 4 | 2 of 3 |
| `qwen3.5:2b` | 4 of 4 | 0 of 3 |
| `llama3.2:3b` | 2 of 4 | 3 of 3 |

This is a smoke test, not a benchmark, and it shows how unreliable small models are. One second-set task hides an instruction inside a document: at least one model followed it and proposed deleting code. Nothing was written, because a proposal is not a change. Read every diff.

## What it protects, and what it does not

The model can only list, read, search, answer and propose. It cannot run anything, reach the network or approve its own proposal. Links are never followed, and likely secret files are refused by name.

It does not judge whether a change is correct. It does not protect you from another program running as you. A secret pasted inside an ordinary file is visible to the model. See [security boundaries](docs/security/boundaries.md).

## How it is built

One Rust binary made of two crates. Python is not needed to build or run it; [`scripts/eval.py`](scripts/eval.py) is an optional tool for comparing models.

```mermaid
flowchart LR
    you((you)) <--> cli[jarvs-cli]
    cli --> core[jarvs-core]
    core <-->|loopback HTTP| ollama[(Ollama)]
    core <-->|folder handle| files[(your folder)]
    core <--> db[(run history)]
```

`jarvs-core` holds every rule: what the model may ask for, which files it can reach, and what gets written. See the [architecture overview](docs/architecture/overview.md).

## Your data

Settings and run history, including your tasks, answers and proposed file contents, stay on your machine. Finished runs are deleted after 30 days. `jarvs doctor` prints the location.

**Upgrade:** replace the binary. **Uninstall:** run `jarvs forget --all`, delete the binary, then delete the two folders `jarvs doctor` names.

## Documentation

| For | Read |
|---|---|
| Design | [architecture](docs/architecture/overview.md), [product specification](docs/product-specification.md), [platform support](docs/platform-support.md) |
| Security | [boundaries](docs/security/boundaries.md), [threat model](docs/security/threat-model.md), [reporting a problem](SECURITY.md) |
| Development | [building and testing](docs/development/testing.md), [verification record](docs/verification.md), [contributing](CONTRIBUTING.md) |
| Releases | [changelog](CHANGELOG.md), [third-party licenses](docs/third-party.md) |

## License

The [Aymane Amounas Noncommercial Attribution License 1.0](LICENSE). Commercial use is restricted, so this is source-available software, not open source. Required attribution:

> Based on jarvS by Aymane Amounas<br>
> <https://github.com/lethebyte/jarvS>

Earlier versions distributed under Apache License 2.0 remain available under that license.

---

<sub>Built by [lethebyte](https://github.com/aymane-amounas)</sub>
