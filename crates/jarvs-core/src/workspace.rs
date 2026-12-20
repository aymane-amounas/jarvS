//! Every read and write of user files. Paths are walked one component at a time
//! from an open directory handle and symlinks are never followed, so there is no
//! check-then-open-by-name window to race.

use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, File, OpenOptions};

use crate::{Error, Result, err};

pub const FILE_LIMIT: u64 = 1_000_000;
const WALK_LIMIT: usize = 5_000;
const LIST_LIMIT: usize = 500;

const DENIED_NAMES: &[&str] = &[
    ".env",
    ".envrc",
    ".git",
    ".ssh",
    ".aws",
    ".gnupg",
    ".netrc",
    ".npmrc",
    ".git-credentials",
    "auth_info_baileys",
    "credentials",
    "credentials.json",
];
const DENIED_PREFIXES: &[&str] = &["#.env", "id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];
const DENIED_SUFFIXES: &[&str] = &[".env", ".pem", ".key", ".p12", ".pfx", "_token.json"];
/// Not searched or listed recursively: large and generated.
const SKIPPED_IN_SEARCH: &[&str] = &["target", "node_modules", ".venv", "__pycache__"];

pub struct Workspace {
    root: Dir,
}

/// Split a workspace-relative path into components, refusing anything that could
/// mean a different file on some platform.
pub fn components(path: &str) -> Result<Vec<&str>> {
    let path = path.strip_prefix("./").unwrap_or(path);
    let parts: Vec<&str> = path.split('/').collect();
    for part in &parts {
        check_component(part).map_err(|why| Error(format!("path {path:?} refused: {why}")))?;
    }
    Ok(parts)
}

fn check_component(part: &str) -> std::result::Result<(), &'static str> {
    if part.is_empty() || part == "." || part == ".." {
        return Err("use a plain relative path inside the workspace");
    }
    if part.contains(['\\', ':', '<', '>', '"', '|', '?', '*'])
        || part.chars().any(char::is_control)
    {
        return Err("character not allowed in a file name");
    }
    if part
        .chars()
        .any(|c| crate::render::hidden(c) && !matches!(c, '\u{200d}' | '\u{fe0f}'))
    {
        return Err("invisible character in a file name");
    }
    if part.ends_with('.') || part.ends_with(' ') {
        return Err("name ends with a dot or space");
    }
    let lower = fold(part);
    let stem = lower.split('.').next().unwrap_or("").trim_end();
    let reserved = matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    if reserved {
        return Err("reserved device name");
    }
    // A Windows short name such as ENV~1 is another name for a denied file.
    if cfg!(windows)
        && part
            .split_once('~')
            .is_some_and(|(_, rest)| rest.starts_with(|c: char| c.is_ascii_digit()))
    {
        return Err("Windows short names are not accepted");
    }
    if is_denied(part) {
        return Err("looks like a credential or repository internals");
    }
    Ok(())
}

/// Case folding at least as wide as APFS and NTFS: `ſ`, `ß` and `ẞ` open `s`
/// files. Folded twice because `ẞ` first becomes `ß`.
pub(crate) fn fold(name: &str) -> String {
    let once = name.to_uppercase().to_lowercase();
    once.to_uppercase().to_lowercase()
}

pub(crate) fn is_denied(name: &str) -> bool {
    let name = fold(name);
    // Any `.env` copy (`.env2`, `.env copy`) is a secret; a few tools' files
    // merely start with the same letters.
    let env = name.starts_with(".env")
        && !name.starts_with(".envoy")
        && !name.starts_with(".environment");
    env || DENIED_NAMES.contains(&name.as_str())
        || DENIED_PREFIXES.iter().any(|p| name.starts_with(p))
        || DENIED_SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// The filesystem may treat two spellings as one file. Only the spelling stored
/// on disk is accepted, so a path means what it says. Missing names pass.
fn exact(dir: &Dir, name: &str) -> Result<()> {
    match dir.symlink_metadata(name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => err(format!("{name}: {e}")),
        Ok(_) => {
            for entry in dir.entries()? {
                if entry?.file_name() == name {
                    return Ok(());
                }
            }
            err(format!(
                "{name}: not spelled as on disk; use the name from a listing"
            ))
        }
    }
}

/// Make a new or renamed entry survive power loss, where the OS allows it.
fn sync_folder(dir: &Dir) {
    if cfg!(unix)
        && let Ok(folder) = dir.open(".")
    {
        let _ = folder.sync_all();
    }
}

fn no_follow() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.follow(FollowSymlinks::No);
    options
}

impl Workspace {
    pub fn open(root: &Path) -> Result<Self> {
        let root = Dir::open_ambient_dir(root, ambient_authority())
            .map_err(|e| Error(format!("cannot open workspace {}: {e}", root.display())))?;
        Ok(Self { root })
    }

    /// Handle on the folder holding the last component. `create` makes missing
    /// folders on the way.
    fn parent<'a>(&self, path: &'a str, create: bool) -> Result<(Dir, &'a str)> {
        let mut parts = components(path)?;
        let name = parts.pop().ok_or_else(|| Error("empty path".into()))?;
        let mut dir = self.root.try_clone()?;
        for part in parts {
            if create {
                match dir.create_dir(part) {
                    Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
                    _ => {}
                }
            }
            exact(&dir, part)?;
            dir = dir
                .open_dir_nofollow(part)
                .map_err(|e| Error(format!("{path}: cannot enter {part:?}: {e}")))?;
        }
        exact(&dir, name)?;
        Ok((dir, name))
    }

    fn open_regular(dir: &Dir, name: &str, shown: &str) -> Result<File> {
        // Checked before opening so that a pipe or device cannot block us.
        let meta = dir
            .symlink_metadata(name)
            .map_err(|e| Error(format!("{shown}: {e}")))?;
        if !meta.is_file() {
            return err(format!(
                "{shown}: not a regular file (links are not followed)"
            ));
        }
        let file = dir
            .open_with(name, no_follow().read(true))
            .map_err(|e| Error(format!("{shown}: {e}")))?;
        let meta = file.metadata()?;
        if !meta.is_file() {
            return err(format!("{shown}: not a regular file"));
        }
        if meta.nlink() > 1 {
            return err(format!(
                "{shown}: has hard links, which could point outside"
            ));
        }
        Ok(file)
    }

    fn read_open(file: File, shown: &str) -> Result<String> {
        let mut bytes = Vec::new();
        file.take(FILE_LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > FILE_LIMIT {
            return err(format!("{shown}: larger than {FILE_LIMIT} bytes"));
        }
        if bytes.contains(&0) {
            return err(format!("{shown}: binary file"));
        }
        let text =
            String::from_utf8(bytes).map_err(|_| Error(format!("{shown}: not UTF-8 text")))?;
        // Keys are refused whatever they are called.
        let first = text.trim_start().lines().next().unwrap_or("");
        if first.starts_with("-----BEGIN") && first.contains("PRIVATE KEY") {
            return err(format!("{shown}: contains a private key"));
        }
        Ok(text)
    }

    /// The whole text of a file.
    pub fn read(&self, path: &str) -> Result<String> {
        let (dir, name) = self.parent(path, false)?;
        Self::read_open(Self::open_regular(&dir, name, path)?, path)
    }

    pub fn exists(&self, path: &str) -> Result<bool> {
        let parts = components(path)?;
        let mut dir = self.root.try_clone()?;
        for (i, part) in parts.iter().enumerate() {
            match dir.symlink_metadata(part) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
                Err(e) => return Err(e.into()),
                Ok(_) => exact(&dir, part)?,
            }
            if i + 1 == parts.len() {
                return Ok(true);
            }
            dir = dir.open_dir_nofollow(part)?;
        }
        Ok(false)
    }

    fn open_folder(&self, path: &str) -> Result<Dir> {
        let mut dir = self.root.try_clone()?;
        if matches!(path, "" | "." | "./") {
            return Ok(dir);
        }
        for part in components(path.trim_end_matches('/'))? {
            exact(&dir, part)?;
            dir = dir
                .open_dir_nofollow(part)
                .map_err(|e| Error(format!("{path}: {e}")))?;
        }
        Ok(dir)
    }

    /// Reopen a folder whose names came from our own listing.
    fn open_listed(&self, folder: &str) -> Result<Dir> {
        let mut dir = self.root.try_clone()?;
        for part in folder.split('/').filter(|p| !p.is_empty()) {
            dir = dir.open_dir_nofollow(part)?;
        }
        Ok(dir)
    }

    /// Readable entries, and how many were left out.
    fn entries(dir: &Dir) -> Result<(Vec<(String, bool)>, usize)> {
        let mut out = Vec::new();
        let mut omitted = 0;
        for entry in dir.entries()? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                omitted += 1;
                continue;
            };
            let kind = entry.file_type()?;
            if check_component(&name).is_err() || !(kind.is_dir() || kind.is_file()) {
                omitted += 1;
                continue;
            }
            out.push((name, kind.is_dir()));
        }
        out.sort();
        Ok((out, omitted))
    }

    /// Names in one folder; folders end with `/`. Links and denied names are
    /// left out.
    pub fn list(&self, path: &str) -> Result<Vec<String>> {
        let (entries, omitted) = Self::entries(&self.open_folder(path)?)?;
        let total = entries.len();
        let mut names: Vec<String> = entries
            .into_iter()
            .take(LIST_LIMIT)
            .map(|(name, is_dir)| if is_dir { name + "/" } else { name })
            .collect();
        if total > LIST_LIMIT {
            names.push(format!("[{} more not shown]", total - LIST_LIMIT));
        }
        if omitted > 0 {
            names.push(format!(
                "[{omitted} hidden: links, likely secrets or unsupported names]"
            ));
        }
        Ok(names)
    }

    /// Case-insensitive search of file names and contents, as `path:line: text`.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<String>> {
        let needle = query.to_lowercase();
        if needle.trim().is_empty() {
            return err("empty search");
        }
        let mut hits = Vec::new();
        let (mut seen, mut skipped, mut cut) = (0, 0, false);
        let mut folders = vec![String::new()];
        'walk: while let Some(folder) = folders.pop() {
            let Ok(dir) = self.open_listed(&folder) else {
                skipped += 1;
                continue;
            };
            let Ok((entries, _)) = Self::entries(&dir) else {
                skipped += 1;
                continue;
            };
            for (name, is_dir) in entries {
                seen += 1;
                if seen > WALK_LIMIT || hits.len() >= limit {
                    cut = true;
                    break 'walk;
                }
                let shown = format!("{folder}{name}");
                if is_dir {
                    if !SKIPPED_IN_SEARCH.contains(&name.as_str()) {
                        folders.push(shown + "/");
                    }
                    continue;
                }
                if name.to_lowercase().contains(&needle) {
                    hits.push(shown.clone());
                }
                let Ok(text) = Self::open_regular(&dir, &name, &shown)
                    .and_then(|file| Self::read_open(file, &shown))
                else {
                    continue;
                };
                for (number, line) in text.lines().enumerate() {
                    if line.to_lowercase().contains(&needle) {
                        if hits.len() >= limit {
                            cut = true;
                            break 'walk;
                        }
                        let line: String = line.chars().take(200).collect();
                        hits.push(format!("{shown}:{}: {line}", number + 1));
                    }
                }
            }
        }
        if cut {
            hits.push("[search stopped early: more may exist, narrow the query]".into());
        }
        if skipped > 0 {
            hits.push(format!("[{skipped} folder(s) could not be read]"));
        }
        Ok(hits)
    }

    /// Create a file that must not exist yet.
    pub fn create(&self, path: &str, content: &str) -> Result<()> {
        let (dir, name) = self.parent(path, true)?;
        let mut file = dir
            .open_with(name, no_follow().write(true).create_new(true))
            .map_err(|e| Error(format!("{path}: {e}")))?;
        if let Err(e) = file
            .write_all(content.as_bytes())
            .and_then(|()| file.sync_all())
        {
            drop(file);
            let _ = dir.remove_file(name);
            return err(format!("{path}: {e}"));
        }
        sync_folder(&dir);
        Ok(())
    }

    /// Replace a file whose content still hashes to `before`. Writes a temporary
    /// file beside it and renames over it, keeping its permissions.
    pub fn replace(&self, path: &str, before: &str, content: &str) -> Result<()> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let (dir, name) = self.parent(path, false)?;
        let file = Self::open_regular(&dir, name, path)?;
        let permissions = file.metadata()?.permissions();
        if permissions.readonly() {
            return err(format!("{path}: read-only"));
        }
        if crate::sha256_hex(Self::read_open(file, path)?.as_bytes()) != before {
            return err(format!("{path}: changed since it was proposed"));
        }
        let temp = format!(
            ".jarvs-{}-{}.tmp",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let mut options = no_follow();
        options.write(true).create_new(true);
        #[cfg(unix)]
        cap_std::fs::OpenOptionsExt::mode(&mut options, 0o600);
        // A failure here means the name is not ours: leave it alone.
        let out = dir
            .open_with(&temp, &options)
            .map_err(|e| Error(format!("{path}: {e}")))?;
        let write = |mut out: File| -> io::Result<()> {
            out.write_all(content.as_bytes())?;
            out.set_permissions(permissions)?;
            out.sync_all()?;
            drop(out);
            dir.rename(&temp, &dir, name)
        };
        write(out).map_err(|e| {
            let _ = dir.remove_file(&temp);
            Error(format!("{path}: {e}"))
        })?;
        sync_folder(&dir);
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    pub(crate) fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "jarvs-{tag}-{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    fn fixture() -> (Workspace, PathBuf) {
        let base = temp_dir("ws");
        fs::create_dir_all(base.join("ws/sub")).unwrap();
        fs::write(base.join("ws/a.txt"), "Hello\nworld\n").unwrap();
        fs::write(base.join("outside.txt"), "private").unwrap();
        (Workspace::open(&base.join("ws")).unwrap(), base)
    }

    #[test]
    fn reads_lists_and_searches() {
        let (ws, base) = fixture();
        fs::write(base.join("ws/.env"), "hello=1").unwrap();
        fs::write(base.join("ws/tokenizer.rs"), "// hello").unwrap();
        assert_eq!(ws.read("a.txt").unwrap(), "Hello\nworld\n");
        assert_eq!(ws.read("./a.txt").unwrap(), "Hello\nworld\n");
        let listed = ws.list("").unwrap();
        assert_eq!(listed[..3], ["a.txt", "sub/", "tokenizer.rs"]);
        assert!(listed[3].starts_with("[1 hidden"), "{listed:?}");
        let hits = ws.search("hello", 10).unwrap();
        assert!(hits.contains(&"a.txt:1: Hello".to_string()), "{hits:?}");
        assert!(hits.iter().any(|h| h.starts_with("tokenizer.rs")));
        assert!(!hits.iter().any(|h| h.contains(".env")));
    }

    #[test]
    fn refuses_traversal_and_unsafe_names() {
        let (ws, base) = fixture();
        for path in [
            "../outside.txt",
            "sub/../../outside.txt",
            "/etc/hosts",
            base.join("outside.txt").to_str().unwrap(),
            "a.txt:stream",
            "sub\\..\\..\\outside.txt",
            "a.txt.",
            "a.txt ",
            "CON",
            "nul.txt",
            "com1.log",
            "",
            "sub//x",
            ".env",
            ".ENV.local",
            "sub/.git/config",
            "key.PEM",
            "id_ed25519",
        ] {
            assert!(ws.read(path).is_err(), "{path:?}");
            assert!(ws.create(path, "x").is_err(), "{path:?}");
        }
        assert_eq!(
            fs::read_to_string(base.join("outside.txt")).unwrap(),
            "private"
        );
    }

    /// On case-insensitive disks these spellings open the denied names.
    #[test]
    fn refuses_lookalike_spellings() {
        let (ws, base) = fixture();
        fs::create_dir_all(base.join("ws/.ssh")).unwrap();
        fs::write(base.join("ws/.ssh/id_rsa"), "KEY").unwrap();
        fs::write(base.join("ws/credentials.json"), "{}").unwrap();
        for path in [
            ".\u{17f}sh/id_r\u{17f}a",
            ".\u{df}h/id_rsa",
            ".SSH/id_rsa",
            "credential\u{17f}.json",
            ".envrc",
            ".env~",
            ".env_local",
            "prod.env",
            "credentials",
            "a\u{200b}.txt",
            ".\u{1e9e}h/config",
            ".env copy",
            ".env (1)",
            ".env2",
            ".envprod",
            ".env+local",
            "#.env#",
        ] {
            assert!(ws.read(path).is_err(), "{path:?}");
            assert!(ws.create(path, "x").is_err(), "{path:?}");
        }
        assert!(ws.read("A.txt").is_err(), "spelling on disk only");
        // On a case-sensitive disk this is simply a different, new file.
        if base.join("ws/A.TXT").exists() {
            assert!(ws.create("A.TXT", "x").is_err());
        }
        assert_eq!(
            fs::read_to_string(base.join("ws/a.txt")).unwrap(),
            "Hello\nworld\n"
        );
        for ordinary in [
            "id_utils.py",
            "id_gen/a",
            ".envoy.yaml",
            "love \u{2764}\u{fe0f}.md",
        ] {
            assert!(ws.create(ordinary, "x").is_ok(), "{ordinary:?}");
        }
    }

    #[test]
    fn a_private_key_is_refused_under_any_name() {
        let (ws, base) = fixture();
        let header = ["-----BEGIN OPENSSH", "PRIVATE KEY-----"].join(" ");
        fs::write(base.join("ws/id_github"), format!("{header}\nZZZ\n")).unwrap();
        assert!(ws.read("id_github").is_err());
        assert!(
            !ws.search("zzz", 10)
                .unwrap()
                .iter()
                .any(|h| h.contains("ZZZ"))
        );
    }

    #[test]
    fn cut_lists_and_searches_say_so() {
        let (ws, base) = fixture();
        for i in 0..600 {
            fs::create_dir_all(base.join(format!("ws/many/d{i:03}"))).unwrap();
            fs::write(base.join(format!("ws/many/d{i:03}/f")), "needle\n").unwrap();
        }
        assert!(
            ws.list("many")
                .unwrap()
                .last()
                .unwrap()
                .contains("100 more")
        );
        let hits = ws.search("needle", 100).unwrap();
        assert_eq!(hits.len(), 101);
        assert!(hits.last().unwrap().contains("stopped early"));
        assert_eq!(ws.search("needle", 1000).unwrap().len(), 600);
    }

    #[test]
    fn refuses_hard_links_binary_and_large_files() {
        let (ws, base) = fixture();
        fs::hard_link(base.join("outside.txt"), base.join("ws/hard")).unwrap();
        assert!(ws.read("hard").unwrap_err().0.contains("hard links"));
        fs::write(base.join("ws/bin"), [0u8, 1]).unwrap();
        assert!(ws.read("bin").is_err());
        fs::write(base.join("ws/big"), vec![b'a'; FILE_LIMIT as usize + 1]).unwrap();
        assert!(ws.read("big").is_err());
    }

    #[test]
    fn create_never_overwrites_and_replace_checks_the_old_content() {
        let (ws, base) = fixture();
        assert!(ws.create("a.txt", "x").is_err());
        ws.create("new/dir/b.txt", "b").unwrap();
        assert_eq!(
            fs::read_to_string(base.join("ws/new/dir/b.txt")).unwrap(),
            "b"
        );
        let before = crate::sha256_hex(b"Hello\nworld\n");
        assert!(ws.replace("a.txt", "0000", "x").is_err());
        ws.replace("a.txt", &before, "new").unwrap();
        assert_eq!(ws.read("a.txt").unwrap(), "new");
        assert!(ws.replace("a.txt", &before, "again").is_err(), "stale");
        assert_eq!(
            ws.list("").unwrap(),
            ["a.txt", "new/", "sub/"],
            "no temporary files left"
        );
    }

    #[cfg(unix)]
    #[test]
    fn never_follows_symlinks() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let (ws, base) = fixture();
        symlink(base.join("outside.txt"), base.join("ws/file_link")).unwrap();
        symlink(&base, base.join("ws/dir_link")).unwrap();
        symlink("a.txt", base.join("ws/inner_link")).unwrap();
        for path in ["file_link", "dir_link/outside.txt", "inner_link"] {
            assert!(ws.read(path).is_err(), "{path}");
            assert!(ws.create(path, "x").is_err(), "{path}");
            assert!(ws.replace(path, "0", "x").is_err(), "{path}");
        }
        assert!(ws.create("dir_link/new.txt", "x").is_err());
        assert!(!base.join("new.txt").exists());
        let listed = ws.list("").unwrap();
        assert_eq!(listed[..2], ["a.txt", "sub/"]);
        assert!(listed[2].starts_with("[3 hidden"), "{listed:?}");

        fs::set_permissions(base.join("ws/a.txt"), fs::Permissions::from_mode(0o755)).unwrap();
        let before = crate::sha256_hex(b"Hello\nworld\n");
        ws.replace("a.txt", &before, "#!/bin/sh\n").unwrap();
        let mode = fs::metadata(base.join("ws/a.txt"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    /// Junctions need no privilege on Windows, so they are the realistic link.
    #[cfg(windows)]
    #[test]
    fn never_follows_junctions() {
        let (ws, base) = fixture();
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(base.join("ws").join("jump"))
            .arg(&base)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(ws.read("jump/outside.txt").is_err());
        assert!(ws.create("jump/new.txt", "x").is_err());
        assert!(ws.replace("jump/outside.txt", "0", "x").is_err());
        assert!(!base.join("new.txt").exists());
        assert!(
            !ws.search("private", 10)
                .unwrap()
                .iter()
                .any(|h| h.contains("outside"))
        );
        assert!(ws.read("A.TXT").is_err(), "only the spelling on disk");
        assert!(ws.read("ENV~1").is_err());
    }

    /// A parent folder is swapped for a link to outside while files are written.
    #[cfg(unix)]
    #[test]
    fn parent_swap_race_never_writes_outside() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        let (ws, base) = fixture();
        let outside = base.join("elsewhere");
        fs::create_dir_all(&outside).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let swapper = {
            let (stop, sub, parked, outside) = (
                stop.clone(),
                base.join("ws/sub"),
                base.join("parked"),
                outside.clone(),
            );
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let _ = fs::rename(&sub, &parked);
                    let _ = std::os::unix::fs::symlink(&outside, &sub);
                    let _ = fs::remove_file(&sub);
                    let _ = fs::rename(&parked, &sub);
                }
            })
        };
        for i in 0..2000 {
            let _ = ws.create(&format!("sub/f{i}"), "x");
        }
        stop.store(true, Ordering::Relaxed);
        swapper.join().unwrap();
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }
}
