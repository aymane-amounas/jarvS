# jarvS v1: threat model

Describes what 0.2 enforces.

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
| Path traversal, symlink or parent swap | All access relative to an open directory handle (`cap-std`), no link followed, each name must match the spelling on disk | traversal and link tests on every OS; a parent-swap race test for file creation on Linux and macOS |
| Windows path tricks: reparse points, `:` streams, reserved names, trailing dot or space | Reject by component before opening | Windows CI |
| Hard link to a file outside | Refuse files with more than one link (Unix and Windows) | link tests |
| Secrets sent to the model | Refuse `.git`, `.ssh`, `.aws`, `.gnupg`, `.netrc`, `.npmrc`, `.git-credentials`, `credentials`, any name starting `.env` or `#.env` (except `.envoy*` and `.environment*`), `*.env`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*_token.json`, `.envrc` and files named like `id_rsa*`, `id_ed25519*`, `id_ecdsa*` or `id_dsa*`, under any case folding; and any file that begins with a private key header. Listings say how many entries they hide. A name list cannot catch a secret inside an ordinary file | list and look-alike tests |
| Approval of something other than what is shown | Proposal stored once; digest covers paths, before-hashes and new bytes; apply reads only the stored bytes | tamper and stale-file tests |
| Diff that lies on screen: terminal escapes, bidirectional and invisible characters, lone carriage returns, a model note posing as output | Escape them; quote model text line by line; never shorten a diff | hostile-content tests |
| File changed between proposal and approval | Compare before-hash at apply; refuse if different | concurrent-edit test |
| Approval reused, typed ahead, or given without seeing the diff | One `pending → applying` transition; at a terminal you type the start of the digest, and only when the diff itself is on screen | double-approve test |
| Two approvals on one folder at once | A per-workspace lock across the check and the writes | concurrent-approval test |
| Model overwrites a file it only partly read | There is no full rewrite: a change is an exact replacement or a new file. Cut reads say so | ambiguity and excerpt tests |
| Instructions planted in a file | The model has no action that sends data or applies anything; content arrives as tool results, never as system text. **Residual risk: small models do follow planted instructions and will propose what they say. Read the diff** | injected-document test |
| Workspace content leaves the machine | Endpoint must be a loopback address; no proxy, no redirects; cloud-backed Ollama models refused | endpoint and model tests |
| Runaway loop | Caps on model turns and wall time; repeated actions refused | stub-model tests |
| Failure reported as success | States come from runtime results only; no model judge | fault injection |
| Crash mid-apply | Intent recorded before writing; on restart each file is compared with before and after, giving applied, not applied, partial or unknown | simulated by setting the state and the files; no process is killed mid-write |
| Audit cannot be written | No effect happens: the intent record must commit first | read-only database test (disk-full not simulated) |

## Stated limits

- The log detects accidental damage (hash chain). Anyone with your account can rewrite it.
- A multi-file apply is not atomic. It can end `partially_applied`, and says which files changed.
- jarvS does not judge whether an approved change is safe or correct.
