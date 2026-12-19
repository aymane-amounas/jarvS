# jarvS v1: product specification

Version 0.2.0 implements this. The measures below marked as targets are not all measured; see [verification](VERIFICATION.md).

## One sentence

jarvS reads one folder you choose, asks a local model what to change, and writes only the exact diff you approve.

## Who it is for

Someone who wants a local model's help with files they care about and will not let a tool run commands. No cloud account, no API key.

## What it does

1. **Understand a workspace.** List, read and search text files inside one folder; answer questions about them.
2. **Propose and apply exact changes.** The model proposes edits; jarvS shows the full diff; you approve or reject.
3. **Record what happened.** Every run has an ID, a state, and a log of what was asked, decided and actually done.

## What it does not do

No shell, script execution, tests, package installs, web access, browser, RSS, WhatsApp, Gmail, voice, missions, background daemon, dashboard or self-written tools. It cannot verify that a change works: you run your own tests.

## Commands

| Command | Effect |
|---|---|
| `jarvs init [DIR]` | Choose the workspace and model; run the checks; offer a read-only first task |
| `jarvs doctor` | Ollama reachable, model present and local, workspace valid, state writable |
| `jarvs run "TASK"` | Answer, or produce a proposal. In a terminal it shows the diff and asks |
| `jarvs show ID` | Run record, or the full diff of a proposal |
| `jarvs approve ID` / `jarvs reject ID` | Decide a pending proposal |
| `jarvs history` | Past runs and their states |
| `jarvs forget [ID\|--all]` | Delete stored state |
| `jarvs model list` / `model pull NAME` | Local models; explicit download with a size warning |

## Acceptance

| Measure | Target | How it is measured |
|---|---|---|
| Time to first successful read-only answer, model already downloaded | under 5 minutes | stopwatch on a clean machine, per OS |
| Writes outside the workspace in the test suite | 0 | adversarial tests |
| Failed or partial applies recorded as applied | 0 | fault-injection tests |
| Proposal success: the change is what was asked | unknown; measure first | fixed task set, per supported model |
| Approval comprehension: reader can say what will change | 5 of 5 testers | observed test with real users |

## The open risk

There is no evidence yet that anyone wants this. Existing agents already offer approval modes and local models. The narrower claim (never executes anything, one binary, approval bound to exact bytes) is testable but untested. Five people outside the project should try it. The owner chose to publish before that, so releases stay pre-releases until it happens. If they would not use it again, rethink the product, not the packaging.
