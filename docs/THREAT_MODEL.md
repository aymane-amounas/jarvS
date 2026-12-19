# jarvS v1: threat model

Status: proposed. Describes what v1 must enforce, not what the current code does.

## Assets

Files in the workspace; files outside it; the user's decision to change something; the run record.

## Trust

| Trusted | Untrusted |
|---|---|
| The jarvS binary, its config, the person at the terminal | Model output, workspace file names and contents, the Ollama response bytes |

The OS account is trusted. **A process already running as you can edit jarvS's config and state, run `jarvs approve`, or write your files directly. jarvS does not defend against it.** The Ollama daemon sees everything the model is given.

## Threats and controls

| Threat | Control | Test |
|---|---|---|
| Model asks for an action that does not exist | Closed Rust enum, strict schema, unknown fields rejected | malformed-output corpus |
| Path traversal, symlink or parent swap | All access relative to an open directory handle (`cap-std`); no check-then-open by path | swap-race tests on each OS |
| Windows path tricks: reparse points, `:` streams, reserved names, trailing dot or space | Reject by component before opening | Windows CI |
| Hard link to a file outside | Refuse files with more than one link (Unix and Windows) | link tests |
| Secrets sent to the model | Deny exact names and extensions (`.env*`, `*.pem`, `*.key`, `id_*`, `.ssh`, `.aws`, `.gnupg`, `.netrc`, `.npmrc`, `.git`). A name list cannot catch a secret inside an ordinary file | list tests |
| Approval of something other than what is shown | Proposal stored once; digest covers paths, before-hashes and new bytes; apply reads only the stored bytes | tamper and stale-file tests |
| Diff that lies on screen: terminal escapes, bidirectional overrides | Render control and bidi characters as visible escapes; never truncate a diff | hostile-content tests |
| File changed between proposal and approval | Compare before-hash at apply; refuse if different | concurrent-edit test |
| Approval reused | One state transition `pending → applying`, in one database transaction | double-approve test |
| Model overwrites a file it only partly read | Reads mark truncation; full rewrite allowed only after a full read; otherwise exact-match replacement | large-file test |
| Instructions planted in a file | The model has no action that sends data or applies anything; content is passed as tool results, never as system text. Residual risk: it can mislead you in its answer or propose a bad diff | injected-document tests |
| Workspace content leaves the machine | Endpoint must be a loopback address; no proxy, no redirects; cloud-backed Ollama models refused | endpoint and model tests |
| Runaway loop | Caps on model turns, tool calls, bytes read and wall time | stub-model tests |
| Failure reported as success | States come from runtime results only; no model judge | fault injection |
| Crash mid-apply | Intent recorded before writing; on restart each file is compared with before and after hashes and marked applied, not applied or unknown | kill tests |
| Audit cannot be written | No effect happens: the intent record must commit first | disk-full, read-only tests |

## Stated limits

- The log detects accidental damage (hash chain). Anyone with your account can rewrite it.
- A multi-file apply is not atomic. It can end `partially_applied`, and says which files changed.
- jarvS does not judge whether an approved change is safe or correct.
