# Security boundaries

The full table of threats, controls and tests is in the [threat model](THREAT_MODEL.md).

## Guaranteed by the code and covered by tests

- The model's reply can only become `list`, `read`, `search`, `answer` or `propose`.
- File access walks from an open handle on the workspace and never follows a link.
- A proposal is applied only for its exact digest, once, and only if the files are unchanged.
- No write happens unless its record was committed first.
- The model endpoint is a loopback address. Proxies and redirects are ignored. Cloud models are refused.

## Not protected

- **Another process running as you** can edit jarvS's config and database, run `jarvs approve`, or write your files itself.
- **Secrets inside ordinary files** are readable by the model. Only common secret file names are refused.
- **Instructions planted in files** can steer what the model says or proposes. Read the diff.
- **Edits made during the apply itself**, in the instant between the check and the rename, can be overwritten.
- **Several files are not atomic.** A run can end `partially_applied`.
- **The event log** detects damage, not a deliberate rewrite.
- **On Windows**, stored state relies on the folder permissions of your user profile.
- No independent security audit has been performed.
