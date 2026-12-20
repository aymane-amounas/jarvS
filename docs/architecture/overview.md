# Architecture

Implemented in 0.2.0. The v0.1.0 design is in this file's history at commit `1d37ec6`.

## Decision: one Rust binary, no Python

```
you ── jarvs (one process)
        ├─ agent loop ──HTTP, loopback only──> Ollama
        ├─ policy: what the model may ask for
        ├─ workspace: directory-handle access
        ├─ proposals: diff, digest, approve, apply
        └─ store: SQLite (runs, events, proposals)
```

| | Keep Python + LangGraph | Rust only |
|---|---|---|
| What it gives | An existing graph of decide, plan, act, check, reflect, report | A loop of model turn, validated tool call, result |
| Used in v0.1 | The graph. The checkpointer writes state nothing ever resumes | |
| Ship | Interpreter, venv, unpinned packages, per-OS | One executable |
| Boundary | IPC protocol, two processes, two workspace settings, two Ollama settings | A function call |

Nothing in the three v1 features needs Python. Revisit only if a measured task success rate shows the simple loop is not enough.

Cost of the change: the planner is rewritten and prompts must be re-tuned on small models. That is the main technical unknown, so Phase 2 measures it first.

## The loop

1. The system prompt is fixed in the binary. File contents arrive only as tool results.
2. Each turn the model returns one JSON object matching a schema sent in Ollama's `format` field. Rust validates it again; schema enforcement by the model server is not trusted.
3. Actions: `list`, `read` (with range), `search`, `propose`, `answer`. That is all.
4. `propose` contains exact-match replacements or new files. Deletion and rename are out of v1.
5. A run ends at `answer` or `propose`, or when a budget is hit (20 turns, 10 minutes). Repeating an action is refused, and three refusals in a row end the run.

There is no model judge and no "success" state.

## Run states

```
running ─> answered
        ─> pending ─> applying ─> applied | partially_applied | apply_failed
                   ─> rejected | expired | stale
        ─> failed | cancelled | timed_out | interrupted
```

`pending` holds no waiting process, so there is no approval timeout to race and nothing to resume after a restart.

## Applying a proposal

1. In one transaction: check `pending`, recompute the digest, write the intent event, set `applying`.
2. Per file: open the parent through the workspace handle, hash the current file, refuse if it differs.
3. Write a temporary file with create-new (never follow an existing entry), copy permissions, sync, rename.
4. Record that file's actual result. The final state is derived from those records.

## Crates

| Crate | Does | Depends on |
|---|---|---|
| [`jarvs-cli`](../../crates/jarvs-cli) | The `jarvs` command: arguments, prompts, output. No file or model logic of its own | `jarvs-core` |
| [`jarvs-core`](../../crates/jarvs-core) | Everything else, including every security boundary | third-party crates only |

There are two crates because there is one real boundary: what the user types at, and what enforces the rules.

## Modules in `jarvs-core`

```mermaid
flowchart TD
    cli[jarvs-cli] --> agent
    cli --> store
    cli --> config
    agent[agent: loop and budgets] --> ollama[ollama: loopback model client]
    agent --> action[action: what the model may ask]
    agent --> proposal[proposal: exact bytes and digest]
    agent --> store[store: runs, approval, apply, recovery]
    agent --> workspace[workspace: all user file access]
    store --> proposal
    store --> workspace
    proposal --> action
    proposal --> workspace
    proposal --> render[render: safe terminal text]
    config[config: one folder, model, endpoint] --> workspace
```

| Concern | Owner |
|---|---|
| Reading and writing user files | `workspace.rs` only |
| Talking to Ollama | `ollama.rs` only |
| What a model reply may mean | `action.rs` |
| Approving and applying | `store.rs` (`approve`), using `proposal.rs` |
| What the terminal shows | `render.rs` |

## Dependencies

| Crate | Why |
|---|---|
| `clap` | commands |
| `serde`, `serde_json`, `toml` | config and model messages |
| `ureq` without TLS | loopback HTTP only |
| `cap-std` | handle-relative file access. Windows behaviour must be proven by our tests before we claim it |
| `rusqlite` (bundled) | atomic state changes across concurrent processes and crashes |
| `sha2` | approval digest and log chain |
| `similar` | diffs |
| `directories` | config and data locations |
| `ctrlc` | cancellation |

`sysinfo` goes.
