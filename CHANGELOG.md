# Changelog

Versions follow [semantic versioning](https://semver.org). Before 1.0, a minor version may break compatibility.

## 0.2.0

A rebuild. It does less than 0.1.0 on purpose. **Pre-release:** nobody outside the project has tested it yet.

**What it does:** reads one folder, answers questions with a local Ollama model, proposes exact edits, and writes them only after you approve that diff.

**New**
- One Rust binary. No Python, Node or IPC.
- Proposals bound to a digest; approval works once; stale files are refused.
- File access through directory handles that never follow links.
- Run history with accurate states, crash recovery and retention.
- Builds for Linux, macOS and Windows on x86_64 and arm64, with checksums and build provenance.

**Removed:** web search and fetch, shell, package installation, project checks, custom Python tools, missions, the daemon, WhatsApp, Gmail setup, RSS, the dashboard, hardware suggestions, the install and deploy scripts.

**Fixed, from 0.1.0:** a failed judge reply counted as success; refused operations were logged as executed; audit write failures were ignored; an approval given after five minutes still wrote the file although the agent had been told no; long files were silently cut before being rewritten; the agent and the runtime used different folders.

**Upgrading from 0.1.0:** nothing is migrated. Run `jarvs init`. Old state is left where it was.
