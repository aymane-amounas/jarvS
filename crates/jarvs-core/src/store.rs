//! Runs and their events. Every state change and the event describing it commit
//! together, so nothing happens that cannot be recorded. Each run's events form
//! a hash chain that detects damage (not a rewrite by the same user).

use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::proposal::{FileState, Proposal};
use crate::workspace::Workspace;
use crate::{Error, Result, err, sha256_hex};

const SCHEMA_VERSION: i64 = 1;
/// An undecided proposal expires after this long.
pub const PENDING_TTL: u64 = 7 * 24 * 3600;

pub const RUNNING: &str = "running";
pub const ANSWERED: &str = "answered";
pub const PENDING: &str = "pending";
pub const APPLYING: &str = "applying";
pub const APPLIED: &str = "applied";
pub const PARTIAL: &str = "partially_applied";
pub const APPLY_FAILED: &str = "apply_failed";
pub const REJECTED: &str = "rejected";
pub const EXPIRED: &str = "expired";
pub const STALE: &str = "stale";
pub const FAILED: &str = "failed";
pub const CANCELLED: &str = "cancelled";
pub const TIMED_OUT: &str = "timed_out";
pub const INTERRUPTED: &str = "interrupted";
/// A crash mid-apply left files that match neither before nor after.
pub const UNKNOWN: &str = "outcome_unknown";

#[derive(Debug, Clone)]
pub struct Run {
    pub id: String,
    pub created: u64,
    pub state: String,
    pub task: String,
    pub model: String,
    pub workspace: String,
    pub answer: String,
    pub proposal: Option<Proposal>,
    pub digest: String,
}

#[derive(Debug)]
pub struct Event {
    pub ts: u64,
    pub kind: String,
    pub data: String,
}

pub struct Store {
    db: Connection,
    locks: PathBuf,
}

/// Held while a process works on a run. The OS releases it if the process dies.
pub struct RunLock {
    _file: File,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn new_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    sha256_hex(format!("{nanos}-{}", std::process::id()).as_bytes())[..12].to_string()
}

fn chain(previous: &str, run: &str, ts: u64, kind: &str, data: &str) -> String {
    sha256_hex(
        json!([previous, run, ts, kind, data])
            .to_string()
            .as_bytes(),
    )
}

fn append(tx: &Transaction, run: &str, kind: &str, data: &Value) -> Result<()> {
    let previous: String = tx
        .query_row(
            "SELECT hash FROM events WHERE run_id=?1 ORDER BY seq DESC LIMIT 1",
            [run],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default();
    let (ts, data) = (now(), data.to_string());
    let hash = chain(&previous, run, ts, kind, &data);
    tx.execute(
        "INSERT INTO events(run_id,ts,kind,data,hash) VALUES(?1,?2,?3,?4,?5)",
        params![run, ts, kind, data, hash],
    )?;
    Ok(())
}

impl Store {
    pub fn open(data_dir: &Path) -> Result<Self> {
        fs::create_dir_all(data_dir)?;
        restrict(data_dir, 0o700)?;
        let locks = data_dir.join("locks");
        fs::create_dir_all(&locks)?;
        let file = data_dir.join("jarvs.db");
        let db = Connection::open(&file)?;
        restrict(&file, 0o600)?;
        db.busy_timeout(Duration::from_secs(10))?;
        db.execute_batch("PRAGMA synchronous=FULL; PRAGMA secure_delete=ON;")?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return err("this state was written by a newer jarvs; upgrade before using it");
        }
        if version < SCHEMA_VERSION {
            db.execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE IF NOT EXISTS runs(
                   id TEXT PRIMARY KEY, created INTEGER, updated INTEGER, state TEXT,
                   task TEXT, model TEXT, workspace TEXT, answer TEXT,
                   proposal TEXT, digest TEXT);
                 CREATE TABLE IF NOT EXISTS events(
                   seq INTEGER PRIMARY KEY AUTOINCREMENT, run_id TEXT, ts INTEGER,
                   kind TEXT, data TEXT, hash TEXT);
                 CREATE INDEX IF NOT EXISTS events_run ON events(run_id);
                 PRAGMA user_version=1;
                 COMMIT;",
            )?;
        }
        Ok(Self { db, locks })
    }

    fn write<T>(&mut self, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = f(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    /// Exclusive hold on a run, or `None` if a live process has it.
    pub fn lock(&self, id: &str) -> Result<Option<RunLock>> {
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.locks.join(id))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(RunLock { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }

    pub fn start(&mut self, task: &str, model: &str, workspace: &str) -> Result<(String, RunLock)> {
        let id = new_id();
        let lock = self
            .lock(&id)?
            .ok_or_else(|| Error("run id in use".into()))?;
        self.write(|tx| {
            tx.execute(
                "INSERT INTO runs VALUES(?1,?2,?2,?3,?4,?5,?6,'',NULL,'')",
                params![id, now(), RUNNING, task, model, workspace],
            )?;
            append(tx, &id, "requested", &json!({"task": task, "model": model}))
        })?;
        Ok((id, lock))
    }

    pub fn event(&mut self, id: &str, kind: &str, data: Value) -> Result<()> {
        self.write(|tx| append(tx, id, kind, &data))
    }

    /// Move a run from `from` to `to`; fails if someone else moved it first.
    pub fn transition(&mut self, id: &str, from: &str, to: &str, detail: Value) -> Result<()> {
        self.write(|tx| {
            let changed = tx.execute(
                "UPDATE runs SET state=?1, updated=?2 WHERE id=?3 AND state=?4",
                params![to, now(), id, from],
            )?;
            if changed != 1 {
                return err(format!("run {id} is no longer {from}"));
            }
            append(tx, id, to, &detail)
        })
    }

    pub fn finish_answer(&mut self, id: &str, answer: &str) -> Result<()> {
        self.write(|tx| {
            let changed = tx.execute(
                "UPDATE runs SET state=?1, updated=?2, answer=?3 WHERE id=?4 AND state=?5",
                params![ANSWERED, now(), answer, id, RUNNING],
            )?;
            if changed != 1 {
                return err(format!("run {id} is no longer running"));
            }
            append(tx, id, ANSWERED, &json!({}))
        })
    }

    pub fn finish_proposal(&mut self, id: &str, proposal: &Proposal) -> Result<()> {
        let (body, digest) = (serde_json::to_string(proposal)?, proposal.digest());
        self.write(|tx| {
            let changed = tx.execute(
                "UPDATE runs SET state=?1, updated=?2, proposal=?3, digest=?4, answer=?5
                 WHERE id=?6 AND state=?7",
                params![PENDING, now(), body, digest, proposal.summary, id, RUNNING],
            )?;
            if changed != 1 {
                return err(format!("run {id} is no longer running"));
            }
            append(tx, id, PENDING, &json!({"digest": digest}))
        })
    }

    fn row(row: &rusqlite::Row) -> rusqlite::Result<(Run, Option<String>)> {
        Ok((
            Run {
                id: row.get(0)?,
                created: row.get(1)?,
                state: row.get(3)?,
                task: row.get(4)?,
                model: row.get(5)?,
                workspace: row.get(6)?,
                answer: row.get(7)?,
                proposal: None,
                digest: row.get(9)?,
            },
            row.get(8)?,
        ))
    }

    /// A damaged proposal reads as absent: it can never be applied, and it must
    /// not stop the run being listed or deleted.
    fn parsed((mut run, body): (Run, Option<String>)) -> Run {
        run.proposal = body.and_then(|body| serde_json::from_str(&body).ok());
        run
    }

    /// Find a run by its id or a unique prefix of it.
    pub fn run(&self, prefix: &str) -> Result<Run> {
        if prefix.len() < 4 || !prefix.chars().all(|c| c.is_ascii_hexdigit()) {
            return err("a run id is at least 4 hex characters");
        }
        let mut statement = self
            .db
            .prepare("SELECT * FROM runs WHERE id LIKE ?1 || '%' LIMIT 2")?;
        let mut rows = statement
            .query_map([prefix], Self::row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        match rows.len() {
            0 => err(format!("no run {prefix}")),
            1 => Ok(Self::parsed(rows.remove(0))),
            _ => err(format!("{prefix} matches more than one run")),
        }
    }

    pub fn runs(&self) -> Result<Vec<Run>> {
        let mut statement = self
            .db
            .prepare("SELECT * FROM runs ORDER BY created, rowid")?;
        let rows = statement
            .query_map([], Self::row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().map(Self::parsed).collect())
    }

    pub fn events(&self, id: &str) -> Result<Vec<Event>> {
        let mut statement = self
            .db
            .prepare("SELECT ts,kind,data FROM events WHERE run_id=?1 ORDER BY seq")?;
        let events = statement
            .query_map([id], |r| {
                Ok(Event {
                    ts: r.get(0)?,
                    kind: r.get(1)?,
                    data: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(events)
    }

    /// Ids of runs whose event chain no longer matches.
    pub fn verify(&self) -> Result<Vec<String>> {
        let mut statement = self
            .db
            .prepare("SELECT run_id,ts,kind,data,hash FROM events ORDER BY run_id, seq")?;
        let mut rows = statement.query([])?;
        let (mut run, mut previous, mut bad) = (String::new(), String::new(), Vec::new());
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            if id != run {
                run.clone_from(&id);
                previous.clear();
            }
            let expected = chain(
                &previous,
                &id,
                row.get(1)?,
                &row.get::<_, String>(2)?,
                &row.get::<_, String>(3)?,
            );
            previous = row.get(4)?;
            if previous != expected && !bad.contains(&id) {
                bad.push(id);
            }
        }
        Ok(bad)
    }

    /// Delete one finished run and its events.
    pub fn forget(&mut self, id: &str) -> Result<()> {
        let Some(lock) = self.lock(id)? else {
            return err(format!("run {id} is in use"));
        };
        self.write(|tx| {
            tx.execute("DELETE FROM events WHERE run_id=?1", [id])?;
            tx.execute("DELETE FROM runs WHERE id=?1", [id])?;
            Ok(())
        })?;
        drop(lock);
        let _ = fs::remove_file(self.locks.join(id));
        Ok(())
    }

    /// Settle what dead processes left behind, expire old proposals and apply
    /// retention. Runs that a live process holds are left alone.
    pub fn recover(&mut self, retention_days: u64) -> Result<()> {
        for run in self.runs()? {
            let age = now().saturating_sub(run.created);
            match run.state.as_str() {
                RUNNING | APPLYING => {
                    let Some(_lock) = self.lock(&run.id)? else {
                        continue;
                    };
                    // It may have finished between the listing and the lock.
                    let Ok(run) = self.run(&run.id) else {
                        continue;
                    };
                    if run.state == RUNNING {
                        self.transition(&run.id, RUNNING, INTERRUPTED, json!({}))?;
                    } else if run.state == APPLYING {
                        self.settle_interrupted_apply(&run)?;
                    }
                }
                PENDING if age > PENDING_TTL => {
                    // Losing this race to another process is fine.
                    let _ = self.transition(&run.id, PENDING, EXPIRED, json!({}));
                }
                PENDING => {}
                _ if retention_days > 0 && age > retention_days.saturating_mul(86_400) => {
                    // Another command may be deleting it right now.
                    let _ = self.forget(&run.id);
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// A process died while writing: compare every file with what was approved.
    fn settle_interrupted_apply(&mut self, run: &Run) -> Result<()> {
        let Some(proposal) = &run.proposal else {
            return self.transition(&run.id, APPLYING, UNKNOWN, json!({}));
        };
        // A missing drive is not evidence: try again the next time.
        let Ok(workspace) = Workspace::open(Path::new(&run.workspace)) else {
            return Ok(());
        };
        let states: Vec<(&str, FileState)> = proposal
            .changes
            .iter()
            .map(|c| (c.path.as_str(), c.state(&workspace)))
            .collect();
        let all = |wanted| states.iter().all(|(_, s)| *s == wanted);
        let to = if all(FileState::Applied) {
            APPLIED
        } else if all(FileState::NotApplied) {
            APPLY_FAILED
        } else if states.iter().any(|(_, s)| *s == FileState::Unknown) {
            UNKNOWN
        } else {
            PARTIAL
        };
        let detail: Vec<Value> = states
            .iter()
            .map(|(p, s)| json!({"path": p, "found": format!("{s:?}")}))
            .collect();
        self.transition(
            &run.id,
            APPLYING,
            to,
            json!({"recovered_after_crash": detail}),
        )
    }

    /// Apply a pending proposal whose digest is `digest`. Returns the final
    /// state and one line per file.
    pub fn approve(&mut self, id: &str, digest: &str) -> Result<(&'static str, Vec<String>)> {
        let Some(_lock) = self.lock(id)? else {
            return err(format!("run {id} is in use"));
        };
        let run = self.run(id)?;
        if run.state != PENDING {
            return err(format!("run {id} is {}, not pending", run.state));
        }
        let proposal = run
            .proposal
            .clone()
            .ok_or_else(|| Error("no proposal stored".into()))?;
        if digest != run.digest || proposal.digest() != run.digest {
            return err(
                "the proposal does not match the digest being approved; nothing was changed",
            );
        }
        if now().saturating_sub(run.created) > PENDING_TTL {
            self.transition(id, PENDING, EXPIRED, json!({}))?;
            return err("this proposal has expired");
        }
        // One writer per folder, or two approvals could both report success.
        let key = format!("ws-{}", sha256_hex(run.workspace.as_bytes()));
        let Some(_workspace_lock) = self.lock(&key)? else {
            return err("another proposal is being applied to this folder; try again");
        };
        let workspace = Workspace::open(Path::new(&run.workspace))?;
        if let Err(e) = proposal.check_fresh(&workspace) {
            self.transition(id, PENDING, STALE, json!({"reason": e.0}))?;
            return err(format!("nothing was changed: {e}"));
        }
        // Committed before the first write: no record, no effect.
        self.transition(id, PENDING, APPLYING, json!({"digest": digest}))?;
        let (mut done, mut lines) = (0, Vec::new());
        for change in &proposal.changes {
            match change.apply(&workspace) {
                Ok(()) => {
                    done += 1;
                    lines.push(format!("written: {}", change.path));
                    self.event(id, "file_written", json!({"path": change.path}))?;
                }
                Err(e) => {
                    lines.push(format!("NOT written: {e}"));
                    self.event(
                        id,
                        "file_failed",
                        json!({"path": change.path, "error": e.0}),
                    )?;
                    break;
                }
            }
        }
        let state = if done == proposal.changes.len() {
            APPLIED
        } else if done == 0 {
            APPLY_FAILED
        } else {
            PARTIAL
        };
        self.transition(id, APPLYING, state, json!({"written": done}))?;
        Ok((state, lines))
    }

    #[cfg(test)]
    fn age(&self, id: &str, seconds: u64) {
        self.db
            .execute(
                "UPDATE runs SET created=created-?1 WHERE id=?2",
                params![seconds, id],
            )
            .unwrap();
    }
}

#[cfg(unix)]
fn restrict(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict(_path: &Path, _mode: u32) -> Result<()> {
    // Windows: the per-user data folder's inherited permissions apply.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Edit;
    use crate::workspace::tests::temp_dir;

    struct Fixture {
        store: Store,
        workspace: PathBuf,
        data: PathBuf,
    }

    fn fixture() -> Fixture {
        let base = temp_dir("store");
        let workspace = base.join("ws");
        fs::create_dir_all(&workspace).unwrap();
        fs::write(workspace.join("a"), "one").unwrap();
        fs::write(workspace.join("b"), "two").unwrap();
        Fixture {
            store: Store::open(&base.join("data")).unwrap(),
            data: base.join("data"),
            workspace,
        }
    }

    fn propose(f: &mut Fixture) -> Run {
        let ws = Workspace::open(&f.workspace).unwrap();
        let edits = ["a", "b"]
            .into_iter()
            .zip(["one", "two"])
            .map(|(path, old)| Edit::Replace {
                path: path.into(),
                old: old.into(),
                new: "new".into(),
            })
            .collect();
        let proposal = Proposal::build(&ws, "s".into(), edits).unwrap();
        let (id, _lock) = f
            .store
            .start("t", "m", f.workspace.to_str().unwrap())
            .unwrap();
        f.store.finish_proposal(&id, &proposal).unwrap();
        f.store.run(&id).unwrap()
    }

    fn read(f: &Fixture, name: &str) -> String {
        fs::read_to_string(f.workspace.join(name)).unwrap()
    }

    #[test]
    fn approval_applies_once_and_only_the_exact_digest() {
        let mut f = fixture();
        let run = propose(&mut f);
        assert!(f.store.approve(&run.id, "0000").is_err());
        assert_eq!(read(&f, "a"), "one");
        let (state, lines) = f.store.approve(&run.id, &run.digest).unwrap();
        assert_eq!((state, lines.len()), (APPLIED, 2));
        assert_eq!((read(&f, "a"), read(&f, "b")), ("new".into(), "new".into()));
        fs::write(f.workspace.join("a"), "one").unwrap();
        assert!(f.store.approve(&run.id, &run.digest).is_err(), "reuse");
        assert_eq!(read(&f, "a"), "one");
        assert!(f.store.verify().unwrap().is_empty());
    }

    #[test]
    fn a_tampered_proposal_is_refused() {
        let mut f = fixture();
        let run = propose(&mut f);
        f.store
            .db
            .execute(
                "UPDATE runs SET proposal=replace(proposal,'\"new\"','\"evil\"')",
                [],
            )
            .unwrap();
        assert!(f.store.approve(&run.id, &run.digest).is_err());
        assert_eq!(read(&f, "a"), "one");
    }

    #[test]
    fn a_changed_file_makes_the_proposal_stale() {
        let mut f = fixture();
        let run = propose(&mut f);
        fs::write(f.workspace.join("b"), "edited by me").unwrap();
        assert!(f.store.approve(&run.id, &run.digest).is_err());
        assert_eq!(f.store.run(&run.id).unwrap().state, STALE);
        assert_eq!(read(&f, "a"), "one", "no partial write");
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_write_is_never_reported_as_applied() {
        use std::os::unix::fs::PermissionsExt;
        let mut f = fixture();
        let run = propose(&mut f);
        fs::set_permissions(f.workspace.join("b"), fs::Permissions::from_mode(0o444)).unwrap();
        let (state, lines) = f.store.approve(&run.id, &run.digest).unwrap();
        assert_eq!(state, PARTIAL);
        assert!(lines[1].starts_with("NOT written"), "{lines:?}");
        assert_eq!(f.store.run(&run.id).unwrap().state, PARTIAL);
    }

    #[test]
    fn nothing_is_written_when_the_record_cannot_be() {
        let mut f = fixture();
        let run = propose(&mut f);
        f.store.db.execute_batch("PRAGMA query_only=ON;").unwrap();
        assert!(f.store.approve(&run.id, &run.digest).is_err());
        assert_eq!(read(&f, "a"), "one");
    }

    #[test]
    fn crashes_are_settled_from_the_files_on_disk() {
        for (a, b, expected) in [
            ("new", "new", APPLIED),
            ("one", "two", APPLY_FAILED),
            ("new", "two", PARTIAL),
            ("other", "two", UNKNOWN),
        ] {
            let mut f = fixture();
            let run = propose(&mut f);
            f.store
                .transition(&run.id, PENDING, APPLYING, json!({}))
                .unwrap();
            fs::write(f.workspace.join("a"), a).unwrap();
            fs::write(f.workspace.join("b"), b).unwrap();
            f.store.recover(30).unwrap();
            assert_eq!(f.store.run(&run.id).unwrap().state, expected, "{a} {b}");
        }
    }

    #[test]
    fn concurrent_approvals_never_both_report_applied() {
        for _ in 0..40 {
            let mut f = fixture();
            let (first, second) = (propose(&mut f), propose(&mut f));
            let handles: Vec<_> = [first, second]
                .into_iter()
                .map(|run| {
                    let data = f.data.clone();
                    std::thread::spawn(move || {
                        let mut store = Store::open(&data).unwrap();
                        store.approve(&run.id, &run.digest).map(|(state, _)| state)
                    })
                })
                .collect();
            let applied = handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .filter(|r| matches!(r, Ok(APPLIED)))
                .count();
            assert_eq!(applied, 1);
        }
    }

    #[test]
    fn damaged_or_unreachable_records_do_not_block_or_guess() {
        let mut f = fixture();
        let run = propose(&mut f);
        f.store
            .transition(&run.id, PENDING, APPLYING, json!({}))
            .unwrap();
        let parked = f.workspace.with_extension("away");
        fs::rename(&f.workspace, &parked).unwrap();
        f.store.recover(30).unwrap();
        assert_eq!(f.store.run(&run.id).unwrap().state, APPLYING);
        fs::rename(&parked, &f.workspace).unwrap();

        f.store
            .db
            .execute("UPDATE runs SET proposal='{'", [])
            .unwrap();
        f.store.recover(30).unwrap();
        assert_eq!(f.store.run(&run.id).unwrap().state, UNKNOWN);
        f.store.forget(&run.id).unwrap();
        assert!(f.store.runs().unwrap().is_empty());
    }

    #[test]
    fn recovery_leaves_live_runs_and_marks_dead_ones() {
        let mut f = fixture();
        let (id, lock) = f.store.start("t", "m", "/x").unwrap();
        let mut other = Store::open(&f.data).unwrap();
        other.recover(30).unwrap();
        assert_eq!(other.run(&id).unwrap().state, RUNNING);
        drop(lock);
        other.recover(30).unwrap();
        assert_eq!(other.run(&id).unwrap().state, INTERRUPTED);
    }

    #[test]
    fn expiry_retention_and_forget() {
        let mut f = fixture();
        let run = propose(&mut f);
        f.store.age(&run.id, PENDING_TTL + 1);
        assert!(f.store.approve(&run.id, &run.digest).is_err());
        assert_eq!(f.store.run(&run.id).unwrap().state, EXPIRED);
        f.store.age(&run.id, 40 * 86_400);
        f.store.recover(30).unwrap();
        assert!(f.store.run(&run.id).is_err());
        assert!(f.store.events(&run.id).unwrap().is_empty());
    }

    #[test]
    fn damaged_events_are_detected() {
        let mut f = fixture();
        let run = propose(&mut f);
        f.store
            .db
            .execute("UPDATE events SET data='{}' WHERE kind='requested'", [])
            .unwrap();
        assert_eq!(f.store.verify().unwrap(), [run.id]);
    }
}
