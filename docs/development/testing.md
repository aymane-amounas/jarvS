# Building and testing

You need Rust 1.89 or newer and a C compiler (SQLite is built from source). Python is not needed to build or run jarvS.

```bash
cargo build --release
```

```bash
cargo fmt --all --check
```

```bash
cargo clippy --all-targets --locked -- -D warnings
```

```bash
cargo test --all --locked
```

Unit tests sit beside the code in `crates/jarvs-core/src`. `crates/jarvs-cli/tests/cli.rs` runs the real binary against a scripted model server, so no model is needed.

## Trying real models

With Ollama running (Python 3.9 or newer):

```bash
python3 scripts/eval.py target/release/jarvs qwen2.5-coder:3b
```

Add `--second` for the tasks that were not used to tune the prompt.

## Releasing

1. Set the version in `Cargo.toml` and add its section to `CHANGELOG.md`.
2. Merge to `main` with CI passing.
3. Push a tag `vX.Y.Z`. The [release workflow](../../.github/workflows/release.yml) builds, tests and smoke-tests all six targets, attests the archives and publishes a pre-release.
