# Verification

Record of what was run for 0.2.0, on 2026-12-19. "CI" is the matrix in [`.github/workflows/ci.yml`](../.github/workflows/ci.yml).

## Repeat it

```bash
cargo fmt --all --check
```

```bash
cargo clippy --all-targets --locked -- -D warnings
```

```bash
cargo test --all --locked
```

```bash
python3 scripts/eval.py target/release/jarvs qwen2.5-coder:3b
```

## Results

| Check | Where | Result |
|---|---|---|
| fmt, clippy, unit and end-to-end tests, release build, packaged smoke test | CI: Linux x86_64 and aarch64 (musl), macOS arm64 and x86_64, Windows x86_64 and aarch64 | required to pass before merge and again before publishing |
| Tests on a case-insensitive APFS volume | macOS arm64, local | passed |
| Junctions are not followed | CI, both Windows targets | passed |
| Setup, type-ahead refused, approval by code, doctor | macOS arm64 in a real terminal, `qwen2.5-coder:3b` | passed |
| Dependency advisories (`cargo audit`) | local | none after upgrading `serde_json`, `serde` and SQLite |
| Model tasks | macOS arm64, Ollama 0.40 | see the README table |
| Independent review by a second agent that did not write the code | macOS arm64 | 4 blockers and 14 other findings, fixed, most with tests (the terminal prompt was checked by hand); not a human or third-party audit |

## Not verified

- A real model on Linux, Windows or Intel macOS.
- Time to first result on a clean machine.
- A process killed in the middle of writing (the state is simulated in tests).
- Disk full.
- Power loss.
- Any user other than the author.
- Fuzzing.
