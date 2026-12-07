use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Local;

use crate::text::{choseong, is_choseong_only};

const PINNED: &str = ".pinned";
const POSITIONS: &str = ".positions";
const TRASH: &str = ".trash";
const TRASH_KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const POSITIONS_KEEP: usize = 500;

pub struct Store {
    dir: PathBuf,
}

pub struct Note {
    pub path: PathBuf,
    pub title: String,
    pub preview: String,
    pub modified: SystemTime,
    pub pinned: bool,
    haystack: String,
    initials: String,
}

impl Note {
    pub fn matches(&self, terms: &[String]) -> bool {
        terms.iter().all(|t| {
            self.haystack.contains(t.as_str()) || (is_choseong_only(t) && self.initials.contains(t.as_str()))
        })
    }
}

impl Store {
    pub fn open() -> io::Result<Self> {
        let dir = match std::env::var_os("MEMO_DIR") {
            Some(d) if !d.is_empty() => PathBuf::from(d),
            _ => {
                let home = std::env::var_os("HOME")
                    .ok_or_else(|| io::Error::other("HOME environment variable is not set"))?;
                PathBuf::from(home).join("Documents").join("memo")
            }
        };
        fs::create_dir_all(&dir)?;
        let store = Self { dir };
        store.purge_trash();
        Ok(store)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn notes(&self) -> io::Result<Vec<Note>> {
        let pinned = self.pinned();
        let mut notes = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = file_name(&path);
            if name.starts_with('.') || path.extension().and_then(|e| e.to_str()) != Some("md") {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let content = fs::read_to_string(&path).unwrap_or_default();
            let (title, preview) = title_and_preview(&content);
            notes.push(Note {
                title,
                preview,
                modified: meta.modified().unwrap_or(UNIX_EPOCH),
                pinned: pinned.contains(&name),
                haystack: content.to_lowercase(),
                initials: choseong(&content),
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
        self.dir.join(format!("{}.md", Local::now().format("%Y-%m-%d")))
    }

    pub fn inbox_path(&self) -> PathBuf {
        self.dir.join("inbox.md")
    }

    pub fn append_inbox(&self, text: &str) -> io::Result<()> {
        let path = self.inbox_path();
        let existing = fs::read_to_string(&path).unwrap_or_default();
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
        OpenOptions::new().create(true).append(true).open(&path)?.write_all(add.as_bytes())
    }

    fn pinned(&self) -> BTreeSet<String> {
        fs::read_to_string(self.dir.join(PINNED))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect()
    }

    fn save_pinned(&self, set: &BTreeSet<String>) -> io::Result<()> {
        let body: String = set.iter().map(|n| format!("{n}\n")).collect();
        write_atomic(&self.dir.join(PINNED), &body)
    }

    pub fn toggle_pin(&self, path: &Path) -> io::Result<bool> {
        let mut set = self.pinned();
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
        let name = file_name(path);
        let body = fs::read_to_string(self.dir.join(POSITIONS)).unwrap_or_default();
        let mut lines: Vec<&str> =
            body.lines().filter(|l| l.split('\t').next() != Some(name.as_str())).collect();
        let entry = format!("{name}\t{cy}\t{cx}");
        lines.push(&entry);
        let start = lines.len().saturating_sub(POSITIONS_KEEP);
        let out: String = lines[start..].iter().map(|l| format!("{l}\n")).collect();
        write_atomic(&self.dir.join(POSITIONS), &out)
    }

    pub fn trash(&self, path: &Path) -> io::Result<()> {
        let trash = self.dir.join(TRASH);
        fs::create_dir_all(&trash)?;
        let name = file_name(path);
        let mut target = trash.join(&name);
        if target.exists() {
            target = trash.join(format!("{}-{name}", Local::now().format("%Y%m%d-%H%M%S")));
        }
        fs::rename(path, &target)?;
        if let Ok(f) = OpenOptions::new().write(true).open(&target) {
            let _ = f.set_modified(SystemTime::now());
        }
        let mut set = self.pinned();
        if set.remove(&name) {
            self.save_pinned(&set)?;
        }
        Ok(())
    }

    fn purge_trash(&self) {
        let Ok(entries) = fs::read_dir(self.dir.join(TRASH)) else { return };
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
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = path.parent().unwrap_or(Path::new("."));
    unique(dir, &format!("{stem}-conflict-{}", Local::now().format("%Y%m%d-%H%M%S")))
}

pub fn today() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn read(path: &Path) -> io::Result<String> {
    fs::read_to_string(path)
}

pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

pub fn write_atomic(path: &Path, content: &str) -> io::Result<()> {
    let tmp = path.with_file_name(format!(".{}.tmp", file_name(path)));
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path)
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
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
