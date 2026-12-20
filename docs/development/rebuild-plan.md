# jarvS v1: rebuild plan

Owner approval to carry out all phases was given on 2026-12-19.

## Baseline (commit `1d37ec6`, macOS arm64, 2026-12-19)

`cargo test --all --locked`: 46 passed, 1 ignored (live network). `cargo clippy -D warnings` and `cargo fmt --check`: clean. `pytest`: 32 passed, 1 skipped (LangGraph not installed). CI on `main`: passing.

## What was confirmed in v0.1.0

| Finding | How it was checked |
|---|---|
| Agent home (checkout) and Rust workspace (data dir) differ | code: `runtime.py`, `paths.rs` |
| A judge reply with a missing or unknown verdict counts as `done` | reproduced |
| A refused out-of-workspace read is logged as `executed` | reproduced |
| With an unwritable audit log, an approved write still happens silently | reproduced |
| The worker gives up on a tool after 300 s; approval waits 600 s, so a late approval acts after the agent was told no | code: `ipc_worker.py`, `config.rs` |
| File reads are cut at 20,000 bytes with no marker, so a rewrite can lose the rest | code: `tools.rs` |
| Any path containing `token` or `secret` is refused, including `tokenizer.rs` | code: `workspace.rs` |
| The configured Ollama host is not passed to the Python agent | code: `worker.rs`, `llm.py` |
| Approval text hides content and truncates paths at 120 characters | code: `approvals.rs` |
| Approved package install and test runs execute code with the account's rights | code |
| Release archives omit the Python worker | code: `release.yml` |

## Order of work

1. Rust-only core: workspace, actions, proposals, store, model client, loop.
2. Adversarial and end-to-end tests with a fake model server; then real local models.
3. CI on six native targets; release workflow.
4. Documentation, independent review, fixes.
5. Merge and publish as a **pre-release**.

The five-person user test in the product specification has not happened. Until it does, releases stay pre-releases.

## Unresolved risks

- Small local models may produce poor proposals. Measure it.
- Windows filesystem behaviour is only as good as the Windows tests.
- No signing certificates, so macOS and Windows will warn.
- License is unchanged; its noncommercial terms limit adoption. Owner decision.
