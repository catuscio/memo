use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Local;

use crate::text::{choseong, is_choseong_only};

const PINNED: &str = ".pinned";
const POSITIONS: &str = ".positions";
const TRASH: &str = ".trash";
const TRASH_KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const POSITIONS_KEEP: usize = 500;
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

pub struct Store {
    dir: PathBuf,
}

pub struct Note {
    pub path: PathBuf,
    pub title: String,
    pub preview: String,
    pub content: String,
    pub modified: SystemTime,
    pub pinned: bool,
    haystack: String,
    initials: String,
}

impl Note {
    pub fn matches(&self, terms: &[String]) -> bool {
        terms.iter().all(|t| {
            self.haystack.contains(t.as_str())
                || (is_choseong_only(t) && self.initials.contains(t.as_str()))
        })
    }
}

impl Store {
    pub fn open() -> io::Result<Self> {
        let dir = match std::env::var_os("TOTE_DIR") {
            Some(d) if !d.is_empty() => PathBuf::from(d),
            _ => {
                let home = std::env::var_os("HOME")
                    .ok_or_else(|| io::Error::other("HOME environment variable is not set"))?;
                let documents = PathBuf::from(home).join("Documents");
                let dir = documents.join("tote");
                // Notes from before the rename to tote live in ~/Documents/memo.
                let legacy = documents.join("memo");
                if !dir.exists() && legacy.is_dir() {
                    fs::rename(&legacy, &dir)?;
                }
                dir
            }
        };
        Self::open_at(dir)
    }

    pub fn open_at(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let store = Self { dir };
        store.purge_trash();
        Ok(store)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn notes(&self) -> io::Result<Vec<Note>> {
        let pinned = self.pinned()?;
        let mut notes = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = file_name(&path);
            if name.starts_with('.') || path.extension().and_then(|e| e.to_str()) != Some("md") {
                continue;
            }
            let meta = entry.metadata()?;
            if !meta.is_file() {
                continue;
            }
            let content = read(&path)?;
            let (title, preview) = title_and_preview(&content);
            notes.push(Note {
                title,
                preview,
                modified: meta.modified().unwrap_or(UNIX_EPOCH),
                pinned: pinned.contains(&name),
                haystack: content.to_lowercase(),
                initials: choseong(&content),
                content,
                path,
            });
        }
        notes.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.modified.cmp(&a.modified)));
        Ok(notes)
    }

    pub fn new_note_path(&self) -> PathBuf {
        unique(&self.dir, &Local::now().format("%Y%m%d-%H%M%S").to_string())
    }

    pub fn daily_path(&self) -> PathBuf {
        self.dir
            .join(format!("{}.md", Local::now().format("%Y-%m-%d")))
    }

    pub fn inbox_path(&self) -> PathBuf {
        self.dir.join("inbox.md")
    }

    pub fn append_inbox(&self, text: &str) -> io::Result<()> {
        let _guard = lock(&self.inbox_path())?;
        let path = self.inbox_path();
        let existing = read_optional(&path)?.unwrap_or_default();
        let now = Local::now();
        let heading = format!("## {}", now.format("%Y-%m-%d"));
        let mut add = String::new();
        if existing.is_empty() {
            add.push_str("# inbox\n");
        } else if !existing.ends_with('\n') {
            add.push('\n');
        }
        if existing.lines().rev().find(|l| l.starts_with("## ")) != Some(heading.as_str()) {
            add.push_str(&format!("\n{heading}\n"));
        }
        add.push_str(&format!("- {} {text}\n", now.format("%H:%M")));
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?
            .write_all(add.as_bytes())
    }

    fn pinned(&self) -> io::Result<BTreeSet<String>> {
        Ok(read_optional(&self.dir.join(PINNED))?
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect())
    }

    fn save_pinned(&self, set: &BTreeSet<String>) -> io::Result<()> {
        let body: String = set.iter().map(|n| format!("{n}\n")).collect();
        write_atomic(&self.dir.join(PINNED), &body)
    }

    pub fn toggle_pin(&self, path: &Path) -> io::Result<bool> {
        let _guard = lock(path)?;
        let mut set = self.pinned()?;
        let name = file_name(path);
        let pinned = if set.remove(&name) {
            false
        } else {
            set.insert(name);
            true
        };
        self.save_pinned(&set)?;
        Ok(pinned)
    }

    pub fn position(&self, path: &Path) -> Option<(usize, usize)> {
        let name = file_name(path);
        let body = fs::read_to_string(self.dir.join(POSITIONS)).ok()?;
        body.lines().rev().find_map(|l| {
            let mut it = l.split('\t');
            if it.next()? != name {
                return None;
            }
            Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
        })
    }

    pub fn save_position(&self, path: &Path, (cy, cx): (usize, usize)) -> io::Result<()> {
        let _guard = lock(path)?;
        let name = file_name(path);
        let body = read_optional(&self.dir.join(POSITIONS))?.unwrap_or_default();
        let mut lines: Vec<&str> = body
            .lines()
            .filter(|l| l.split('\t').next() != Some(name.as_str()))
            .collect();
        let entry = format!("{name}\t{cy}\t{cx}");
        lines.push(&entry);
        let start = lines.len().saturating_sub(POSITIONS_KEEP);
        let out: String = lines[start..].iter().map(|l| format!("{l}\n")).collect();
        write_atomic(&self.dir.join(POSITIONS), &out)
    }

    pub fn trash(&self, path: &Path) -> io::Result<()> {
        let _guard = lock(path)?;
        self.trash_locked(path)
    }

    pub fn trash_if_unchanged(&self, path: &Path, expected: Option<&str>) -> io::Result<()> {
        let _guard = lock(path)?;
        if read_optional(path)?.as_deref() == expected && path.exists() {
            self.trash_locked(path)?;
        }
        Ok(())
    }

    fn trash_locked(&self, path: &Path) -> io::Result<()> {
        let trash = self.dir.join(TRASH);
        fs::create_dir_all(&trash)?;
        let name = file_name(path);
        let mut target = trash.join(&name);
        if target.exists() {
            target = unique(
                &trash,
                &format!(
                    "{}-{}",
                    Local::now().format("%Y%m%d-%H%M%S"),
                    path.file_stem().unwrap_or_default().to_string_lossy()
                ),
            );
        }
        fs::rename(path, &target)?;
        if let Ok(f) = OpenOptions::new().write(true).open(&target) {
            let _ = f.set_modified(SystemTime::now());
        }
        let mut set = self.pinned()?;
        if set.remove(&name) {
            self.save_pinned(&set)?;
        }
        Ok(())
    }

    fn purge_trash(&self) {
        let Ok(entries) = fs::read_dir(self.dir.join(TRASH)) else {
            return;
        };
        for entry in entries.flatten() {
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > TRASH_KEEP);
            if old {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

fn unique(dir: &Path, stem: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}.md"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem}-{n}.md"));
        n += 1;
    }
    path
}

pub fn conflict_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = path.parent().unwrap_or(Path::new("."));
    unique(
        dir,
        &format!("{stem}-conflict-{}", Local::now().format("%Y%m%d-%H%M%S")),
    )
}

pub fn today() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn read(path: &Path) -> io::Result<String> {
    fs::read_to_string(path)
        .map_err(|err| io::Error::new(err.kind(), format!("Cannot read {}: {err}", path.display())))
}

pub fn read_optional(path: &Path) -> io::Result<Option<String>> {
    match read(path) {
        Ok(content) => Ok(Some(content)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

pub fn lock(path: &Path) -> io::Result<File> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(".lock"))?;
    file.lock()?;
    Ok(file)
}

pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

pub fn write_atomic(path: &Path, content: &str) -> io::Result<()> {
    let (tmp, mut file) = loop {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_file_name(format!(
            ".{}.{}.{id}.tmp",
            file_name(path),
            std::process::id()
        ));
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    };
    let result = (|| {
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn clean(line: &str) -> &str {
    line.trim().trim_start_matches('#').trim()
}

pub fn title_and_preview(content: &str) -> (String, String) {
    let mut it = content.lines().map(clean).filter(|l| !l.is_empty());
    let title = it.next().unwrap_or("(Empty note)").to_string();
    let preview = it.next().unwrap_or("").to_string();
    (title, preview)
}

pub fn title_of(content: &str) -> String {
    title_and_preview(content).0
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("tote-store-{}-{id}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn store(&self) -> Store {
            Store {
                dir: self.0.clone(),
            }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn concurrent_atomic_writes_never_mix_content_or_leave_temp_files() {
        let dir = TestDir::new();
        let path = Arc::new(dir.0.join("note.md"));
        let bodies: Vec<String> = (0..8).map(|n| format!("{n}").repeat(8192)).collect();
        let threads: Vec<_> = bodies
            .iter()
            .cloned()
            .map(|body| {
                let path = Arc::clone(&path);
                std::thread::spawn(move || write_atomic(&path, &body).unwrap())
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert!(bodies.contains(&read(&path).unwrap()));
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn failed_atomic_write_cleans_up_its_temp_file() {
        let dir = TestDir::new();
        let target = dir.0.join("directory.md");
        fs::create_dir(&target).unwrap();
        assert!(write_atomic(&target, "content").is_err());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn concurrent_inbox_writes_keep_every_entry_and_one_heading() {
        let dir = TestDir::new();
        let threads: Vec<_> = (0..12)
            .map(|n| {
                let store = dir.store();
                std::thread::spawn(move || store.append_inbox(&format!("entry-{n}")).unwrap())
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let body = read(&dir.store().inbox_path()).unwrap();
        assert_eq!(body.lines().filter(|l| l.starts_with("## ")).count(), 1);
        assert_eq!(body.lines().filter(|l| l.starts_with("- ")).count(), 12);
        for n in 0..12 {
            assert!(body.lines().any(|l| l.ends_with(&format!(" entry-{n}"))));
        }
    }

    #[test]
    fn concurrent_metadata_updates_do_not_drop_other_notes() {
        let dir = TestDir::new();
        let threads: Vec<_> = (0..8)
            .map(|n| {
                let store = dir.store();
                std::thread::spawn(move || {
                    let path = store.dir.join(format!("note-{n}.md"));
                    assert!(store.toggle_pin(&path).unwrap());
                    store.save_position(&path, (n, n + 1)).unwrap();
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let store = dir.store();
        assert_eq!(store.pinned().unwrap().len(), 8);
        for n in 0..8 {
            assert_eq!(
                store.position(&store.dir.join(format!("note-{n}.md"))),
                Some((n, n + 1))
            );
        }
    }

    #[test]
    fn invalid_note_encoding_reports_the_path() {
        let dir = TestDir::new();
        let path = dir.0.join("invalid.md");
        fs::write(&path, [0xff]).unwrap();
        let err = match dir.store().notes() {
            Ok(_) => panic!("invalid UTF-8 must be reported"),
            Err(err) => err,
        };
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("invalid.md"));
    }

    #[test]
    fn blank_editor_does_not_delete_a_note_changed_elsewhere() {
        let dir = TestDir::new();
        let path = dir.0.join("note.md");
        fs::write(&path, "Updated elsewhere\n").unwrap();
        dir.store()
            .trash_if_unchanged(&path, Some("Original\n"))
            .unwrap();
        assert_eq!(read(&path).unwrap(), "Updated elsewhere\n");
        dir.store()
            .trash_if_unchanged(&path, Some("Updated elsewhere\n"))
            .unwrap();
        assert!(!path.exists());
    }
}
