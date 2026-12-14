# jarvS

A personal AI agent that runs on your own machine, where the model never gets the last word.

A Python agent (LangGraph, with a local model from Ollama) decides what it wants to do. A Rust runtime decides whether that happens: it allows the call, holds it for your approval, or denies it. I split it that way because I didn't want a model to be the thing that controls my files and shell.

It's an early release, v0.1.0.

![The read-only dashboard after a task](assets/screenshots/dashboard.png)

## A recorded run

On an Apple M3 with 8 GB and a 3B model, the agent tries to write a file outside its workspace. The call waits for approval, the workspace guard still blocks it after I approve, the retry is denied, and each decision goes into the audit log. The full session is in [docs/DEMO.md](docs/DEMO.md).

```console
$ jarvs run 'Create a file named hello.txt in the workspace containing the text: hello from jarvS'
  [start] graph
  tool get_system_state: Executed
  approval needed: write_file(content=<16 chars>, path=".../jarvS/hello.txt")  -> `jarvs approve 18e7…` or `jarvs deny 18e7…`
  tool write_file: Executed            # approved, but outside the workspace: nothing written
  approval needed: write_file(...)     # model retries
  tool write_file: Denied
status: Incomplete, 3 tool call(s)
```

## Quick start

You need Rust 1.85+, Python 3.11+, Ollama and Git.

```bash
git clone https://github.com/aymane-amounas/jarvS.git jarvs
cd jarvs
cargo build --release
python3 -m venv .venv
.venv/bin/pip install -r requirements.txt
cp env.example .env
cp missions.example.yaml missions.yaml
ollama pull qwen3:4b
```

Set the models in `.env`:

```env
JARVIS_PLAN_MODEL=qwen3:4b
JARVIS_FAST_MODEL=qwen3:4b
```

Then:

```bash
./target/release/jarvs run "Summarize my project status"
```

| Command | What it does |
|---|---|
| `jarvs run "task"` | Run a task |
| `jarvs daemon` | Run the background worker |
| `jarvs status`, `jarvs hardware` | Runtime and machine info |
| `jarvs tools`, `jarvs config show` | Permissions and configuration |
| `jarvs approvals`, `jarvs approve <id>`, `jarvs deny <id>` | Handle pending actions |

## How it fits together

```mermaid
flowchart TD
    U["You or WhatsApp"] --> R["Rust runtime: permissions, approvals, tools, audit log"]
    R <-->|JSON over IPC| P["Python agent: plan, act, check, report"]
    P <--> M[("SQLite memory")]
    P <--> O["Ollama"]
```

The Python side never runs a native tool itself. It asks over IPC ([protocol](docs/IPC_PROTOCOL.md)) and Rust answers.

## What the runtime enforces

Files stay inside one workspace, and the path is checked again after approval. Sensitive actions need a human. Shell execution is denied. The web fetch tool refuses private and metadata addresses. Web content is treated as data, not instructions. The audit log records decisions, not message bodies or file contents.

Limits and platform differences are in [docs/SECURITY.md](docs/SECURITY.md) and [docs/PROJECT_AUDIT.md](docs/PROJECT_AUDIT.md).

## What works today

| Part | State |
|---|---|
| Rust runtime, permissions, workspace guard, audit log | Built and tested |
| Web search and fetch | Built and tested |
| Local inference with separate planning and fast models | Built, one recorded run |
| Recurring missions, SQLite memory, read-only dashboard | Built |
| Custom Python tools in an OS sandbox | Experimental. macOS and Linux only, not independently assessed |
| WhatsApp messaging | Experimental. The older channel loop runs outside the Rust gate |
| Email and browser automation | Planned |

CI runs the Rust and Python tests on Linux, macOS and Windows. The only setup I've run end to end is an Apple M3 with macOS and `qwen2.5-coder:3b`, so treat the others as untested with a live model.

## More

[Architecture](docs/ARCHITECTURE.md), [memory](docs/MEMORY.md), [status](docs/IMPLEMENTATION_STATUS.md), [roadmap](docs/ROADMAP.md), [third-party licenses](docs/THIRD_PARTY.md), [contributing](CONTRIBUTING.md).

venusAgent is a separate Rust runtime of mine built on the same idea. It shares no code with jarvS and is private for now.

## License

The Aymane Amounas Noncommercial Attribution License 1.0 applies to this
version. See [LICENSE](LICENSE) for noncommercial permissions, commercial-use
restrictions, required attribution for source and binary distributions,
third-party terms, and the exception for private employee experimentation
unconnected to employer work, resources, accounts, data, or benefit. See
[NOTICE](NOTICE) for notice guidance and [CONTRIBUTING.md](CONTRIBUTING.md) for
contributor terms.

Required attribution:

> Based on jarvS by Aymane Amounas<br>
> <https://github.com/aymane-amounas/jarvS>

Because commercial use is restricted, this is source-available software, not
OSI-approved open-source software.

Earlier versions distributed under Apache License 2.0 remain available under
that license.

Copyright © 2026 Aymane Amounas.

---

<sub>Built by [lethebyte](https://github.com/aymane-amounas)</sub>
