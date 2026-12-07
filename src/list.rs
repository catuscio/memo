use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Datelike, Local};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use crossterm::style::{Attribute, Print, SetAttribute};
use crossterm::terminal::{Clear, ClearType};
use crossterm::{cursor, queue};

use crate::app::Redraw;
use crate::clip;
use crate::store::{self, Note, Store};
use crate::text::{str_width, truncate};

const MESSAGE_TTL: Duration = Duration::from_millis(2500);
const DIM: &str = "\x1b[2m";
const NORMAL: &str = "\x1b[22m";
const REVERSE: &str = "\x1b[7m";
const RESET: &str = "\x1b[0m";

pub enum Action {
    Stay,
    Open(PathBuf),
    New(String),
    Quit,
}

pub struct ListView {
    notes: Vec<Note>,
    query: String,
    shown: Vec<usize>,
    sel: usize,
    top: usize,
    pending_delete: Vec<PathBuf>,
    marked: BTreeSet<PathBuf>,
    preview: bool,
    message: Option<(String, Instant)>,
    prev: Option<(u16, u16, Vec<String>)>,
}

impl ListView {
    pub fn load(store: &Store, query: &str) -> io::Result<Self> {
        let mut v = Self {
            notes: Vec::new(),
            query: query.to_string(),
            shown: Vec::new(),
            sel: 0,
            top: 0,
            pending_delete: Vec::new(),
            marked: BTreeSet::new(),
            preview: true,
            message: None,
            prev: None,
        };
        v.reload(store, None)?;
        Ok(v)
    }

    pub fn reload(&mut self, store: &Store, select: Option<&Path>) -> io::Result<()> {
        let keep = select
            .map(Path::to_path_buf)
            .or_else(|| self.selected().map(|n| n.path.clone()));
        self.notes = store.notes()?;
        self.marked
            .retain(|path| self.notes.iter().any(|note| &note.path == path));
        self.refilter();
        if let Some(p) = keep {
            if let Some(pos) = self.shown.iter().position(|&i| self.notes[i].path == p) {
                self.sel = pos;
            }
        }
        self.prev = None;
        Ok(())
    }

    fn refilter(&mut self) {
        let terms: Vec<String> = self
            .query
            .to_lowercase()
            .split_whitespace()
            .map(String::from)
            .collect();
        self.shown = (0..self.notes.len())
            .filter(|&i| self.notes[i].matches(&terms))
            .collect();
        self.sel = self.sel.min(self.shown.len().saturating_sub(1));
    }

    fn selected(&self) -> Option<&Note> {
        self.shown.get(self.sel).map(|&i| &self.notes[i])
    }

    fn set_query(&mut self, q: String) {
        self.query = q;
        self.sel = 0;
        self.top = 0;
        self.refilter();
    }

    pub fn flash(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), Instant::now()));
    }

    pub fn tick(&mut self) -> Redraw {
        if !self.pending_delete.is_empty() {
            return Redraw::None;
        }
        if self
            .message
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() >= MESSAGE_TTL)
        {
            self.message = None;
            return Redraw::Status;
        }
        Redraw::None
    }

    pub fn paste(&mut self, s: &str) {
        let first = s.lines().next().unwrap_or("");
        self.set_query(format!("{}{first}", self.query));
    }

    pub fn key(&mut self, k: KeyEvent, store: &Store, out: &mut impl Write) -> io::Result<Action> {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);

        if !self.pending_delete.is_empty() {
            let paths = std::mem::take(&mut self.pending_delete);
            self.message = None;
            if matches!(k.code, KeyCode::Char('y' | 'Y')) {
                let mut moved = 0;
                let mut errors = Vec::new();
                for path in paths {
                    match store.trash(&path) {
                        Ok(()) => {
                            moved += 1;
                            self.marked.remove(&path);
                        }
                        Err(err) => errors.push(err.to_string()),
                    }
                }
                self.reload(store, None)?;
                if let Some(err) = errors.first() {
                    self.flash(format!("Moved {moved}; {} failed: {err}", errors.len()));
                } else {
                    self.flash(format!("Moved {moved} to .trash; removed after 30 days"));
                }
            }
            return Ok(Action::Stay);
        }

        match k.code {
            KeyCode::Char('q') if ctrl => return Ok(Action::Quit),
            KeyCode::Esc if !self.query.is_empty() => self.set_query(String::new()),
            KeyCode::Esc if !self.marked.is_empty() => self.marked.clear(),
            KeyCode::Esc => return Ok(Action::Quit),
            KeyCode::Enter => {
                return Ok(match self.selected() {
                    Some(n) => Action::Open(n.path.clone()),
                    None => Action::New(self.query.clone()),
                })
            }
            KeyCode::Tab => self.preview = !self.preview,
            KeyCode::Char('r') if ctrl => {
                self.reload(store, None)?;
                self.flash("Refreshed");
            }
            KeyCode::Char('a') if ctrl => {
                for &index in &self.shown {
                    self.marked.insert(self.notes[index].path.clone());
                }
            }
            KeyCode::Char(' ') if ctrl || (!alt && self.query.is_empty()) => self.toggle_mark(),
            KeyCode::Insert | KeyCode::Null => self.toggle_mark(),
            KeyCode::Char('n') if ctrl => return Ok(Action::New(String::new())),
            KeyCode::Char('p') if ctrl => {
                if let Some(path) = self.selected().map(|n| n.path.clone()) {
                    let pinned = store.toggle_pin(&path)?;
                    self.reload(store, Some(&path))?;
                    self.flash(if pinned { "Pinned" } else { "Unpinned" });
                }
            }
            KeyCode::Char('c' | 'y') if ctrl => {
                let paths = self.targets();
                if !paths.is_empty() {
                    let bodies: io::Result<Vec<String>> =
                        paths.iter().map(|path| store::read(path)).collect();
                    let text = bodies?
                        .into_iter()
                        .map(|body| body.trim_end_matches('\n').to_string())
                        .collect::<Vec<_>>()
                        .join("\n\n---\n\n");
                    clip::copy(out, &text)?;
                    self.flash(format!("Copied {} note(s)", paths.len()));
                }
            }
            KeyCode::Char('d') if ctrl => {
                let paths = self.targets();
                if !paths.is_empty() {
                    let message = if self.marked.is_empty() {
                        format!(
                            "Delete \"{}\"? (y/n)",
                            truncate(&self.selected().unwrap().title, 30)
                        )
                    } else {
                        format!("Delete {} selected notes? (y/n)", paths.len())
                    };
                    self.pending_delete = paths;
                    self.flash(message);
                }
            }
            KeyCode::Char('u') if ctrl => self.set_query(String::new()),
            KeyCode::Char('w') if ctrl => self.delete_query_word(),
            KeyCode::Backspace if ctrl || alt => self.delete_query_word(),
            KeyCode::Backspace => {
                let mut q = self.query.clone();
                q.pop();
                self.set_query(q);
            }
            KeyCode::Char(c) if !ctrl && !alt => self.set_query(format!("{}{c}", self.query)),
            KeyCode::Up => self.sel = self.sel.saturating_sub(1),
            KeyCode::Down => self.sel = (self.sel + 1).min(self.shown.len().saturating_sub(1)),
            KeyCode::PageUp => self.sel = self.sel.saturating_sub(10),
            KeyCode::PageDown => self.sel = (self.sel + 10).min(self.shown.len().saturating_sub(1)),
            KeyCode::Home => self.sel = 0,
            KeyCode::End => self.sel = self.shown.len().saturating_sub(1),
            _ => {}
        }
        Ok(Action::Stay)
    }

    fn toggle_mark(&mut self) {
        if let Some(path) = self.selected().map(|note| note.path.clone()) {
            if !self.marked.remove(&path) {
                self.marked.insert(path);
            }
        }
    }

    fn targets(&self) -> Vec<PathBuf> {
        if self.marked.is_empty() {
            self.selected()
                .map(|note| vec![note.path.clone()])
                .unwrap_or_default()
        } else {
            self.notes
                .iter()
                .filter(|note| self.marked.contains(&note.path))
                .map(|note| note.path.clone())
                .collect()
        }
    }

    fn delete_query_word(&mut self) {
        let trimmed = self.query.trim_end();
        let cut = trimmed
            .rfind(char::is_whitespace)
            .map(|i| i + 1)
            .unwrap_or(0);
        self.set_query(trimmed[..cut].to_string());
    }

    fn row_text(&self, note: &Note, selected: bool, w: usize) -> String {
        let width = w.saturating_sub(1);
        let pin = if note.pinned && width >= 8 {
            "📌 "
        } else {
            ""
        };
        let time = if width > 16 {
            ago(note.modified)
        } else {
            String::new()
        };
        let focus = if selected { ">" } else { " " };
        let check = if self.marked.contains(&note.path) {
            "[x]"
        } else {
            "[ ]"
        };
        let marker = truncate(&format!("{focus} {check} "), width);
        let avail =
            width.saturating_sub(str_width(&marker) + str_width(pin) + str_width(&time) + 2);
        let title = truncate(&note.title, avail);
        let rest = avail.saturating_sub(str_width(&title));
        let preview = if rest > 6 && !note.preview.is_empty() {
            format!("  {}", truncate(&note.preview, rest - 2))
        } else {
            String::new()
        };
        let used = str_width(&marker)
            + str_width(pin)
            + str_width(&title)
            + str_width(&preview)
            + str_width(&time);
        let pad = " ".repeat(width.saturating_sub(used));
        let rev = if selected { REVERSE } else { "" };
        format!("{rev}{marker}{pin}{title}{DIM}{preview}{NORMAL}{pad}{DIM}{time}{RESET}")
    }

    pub fn draw(&mut self, out: &mut impl Write, cols: u16, rows: u16) -> io::Result<()> {
        let w = cols as usize;
        let content_rows = (rows as usize).saturating_sub(2);
        let preview_rows = if self.preview && rows >= 10 && cols >= 30 && self.selected().is_some()
        {
            (content_rows / 2).min(10)
        } else {
            0
        };
        let list_rows = content_rows.saturating_sub(preview_rows);
        if self.sel < self.top {
            self.top = self.sel;
        }
        if self.sel >= self.top + list_rows {
            self.top = self.sel + 1 - list_rows;
        }

        let mut lines = Vec::with_capacity(content_rows + 1);
        lines.push(if self.query.is_empty() {
            format!(
                "{DIM}{}{RESET}",
                truncate("Choose a note: type to search", w.saturating_sub(1))
            )
        } else {
            truncate(&self.query, w.saturating_sub(1))
        });
        for i in 0..list_rows {
            let idx = self.top + i;
            lines.push(match self.shown.get(idx) {
                Some(&ni) => self.row_text(&self.notes[ni], idx == self.sel, w),
                None if i == 0 => {
                    let hint = if self.query.is_empty() {
                        "No notes. Press Ctrl+N to create one".to_string()
                    } else {
                        format!("No results. Press Enter to create \"{}\"", self.query)
                    };
                    format!("{DIM}{}{RESET}", truncate(&hint, w.saturating_sub(1)))
                }
                None => String::new(),
            });
        }

        if preview_rows > 0 {
            if let Some(note) = self.selected() {
                let name = note.path.file_name().unwrap_or_default().to_string_lossy();
                lines.push(format!(
                    "{DIM}{}{RESET}",
                    truncate(
                        &format!("Preview: {name} (Tab to hide)"),
                        w.saturating_sub(1)
                    )
                ));
                let mut body = note.content.lines();
                for _ in 1..preview_rows {
                    let line = body.next().unwrap_or("");
                    lines.push(truncate(line, w.saturating_sub(1)));
                }
            }
        }

        match self
            .prev
            .take()
            .filter(|(c, r, _)| *c == cols && *r == rows)
        {
            Some((_, _, old)) => {
                for y in 0..old.len().max(lines.len()) {
                    let before = old.get(y).map(String::as_str).unwrap_or("");
                    let after = lines.get(y).map(String::as_str).unwrap_or("");
                    if before != after {
                        queue!(
                            out,
                            cursor::MoveTo(0, y as u16),
                            Clear(ClearType::CurrentLine),
                            Print(after)
                        )?;
                    }
                }
            }
            None => {
                queue!(out, Clear(ClearType::All))?;
                for (y, l) in lines.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
                    queue!(out, cursor::MoveTo(0, y as u16), Print(l))?;
                }
            }
        }
        self.prev = Some((cols, rows, lines));
        self.draw_status(out, cols, rows)
    }

    pub fn draw_status(&self, out: &mut impl Write, cols: u16, rows: u16) -> io::Result<()> {
        let w = (cols as usize).saturating_sub(1);
        let (text, highlight) = match &self.message {
            Some((m, _)) => (m.clone(), true),
            None => {
                let position = if self.shown.is_empty() {
                    0
                } else {
                    self.sel + 1
                };
                if self.marked.is_empty() {
                    let mark = if self.query.is_empty() {
                        "Space Mark"
                    } else {
                        "^Space Mark"
                    };
                    let help = if w < 75 {
                        format!("^Q Quit  Enter Open  {mark}")
                    } else {
                        format!("^Q Quit  Enter Open  {mark}  Tab Preview  ^N New  ^A All  ^P Pin  ^R Refresh")
                    };
                    (format!("{position}/{}  {help}", self.shown.len()), false)
                } else {
                    let help = if w < 75 {
                        "^C Copy  ^D Delete  Esc Clear"
                    } else {
                        "^C Copy  ^D Delete  Esc Clear  ^A All  Tab Preview  ^Q Quit"
                    };
                    (format!("{} marked  {help}", self.marked.len()), false)
                }
            }
        };
        queue!(
            out,
            cursor::MoveTo(0, rows.saturating_sub(1)),
            Clear(ClearType::CurrentLine),
            SetAttribute(if highlight {
                Attribute::Bold
            } else {
                Attribute::Dim
            }),
            Print(truncate(&text, w)),
            SetAttribute(Attribute::Reset),
            cursor::MoveTo(str_width(&self.query).min(w) as u16, 0),
            cursor::Show
        )
    }
}

fn ago(t: SystemTime) -> String {
    let secs = SystemTime::now()
        .duration_since(t)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86400 => format!("{}h ago", secs / 3600),
        86400..604800 => format!("{}d ago", secs / 86400),
        _ => {
            let dt: DateTime<Local> = t.into();
            if dt.year() == Local::now().year() {
                dt.format("%m/%d").to_string()
            } else {
                dt.format("%Y/%m/%d").to_string()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static ID: AtomicU64 = AtomicU64::new(0);

    struct Fixture {
        store: Store,
    }

    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "memo-picker-{}-{}",
                std::process::id(),
                ID.fetch_add(1, Ordering::Relaxed)
            ));
            let store = Store::open_at(path).unwrap();
            std::fs::write(store.dir().join("first.md"), "# First\nFirst body\n").unwrap();
            std::fs::write(store.dir().join("second.md"), "# Second\nSecond body\n").unwrap();
            Self { store }
        }

        fn key(&self, list: &mut ListView, code: KeyCode, mods: KeyModifiers) -> Action {
            list.key(KeyEvent::new(code, mods), &self.store, &mut Vec::new())
                .unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.store.dir());
        }
    }

    #[test]
    fn filtered_picker_opens_the_highlighted_note() {
        let fixture = Fixture::new();
        let mut list = ListView::load(&fixture.store, "Second").unwrap();
        assert_eq!(list.shown.len(), 1);
        let action = fixture.key(&mut list, KeyCode::Enter, KeyModifiers::NONE);
        match action {
            Action::Open(path) => assert_eq!(path, fixture.store.dir().join("second.md")),
            _ => panic!("Enter must open the matching note"),
        }
    }

    #[test]
    fn marks_survive_search_and_bulk_delete_requires_confirmation() {
        let fixture = Fixture::new();
        let mut list = ListView::load(&fixture.store, "").unwrap();
        fixture.key(&mut list, KeyCode::Char('a'), KeyModifiers::CONTROL);
        assert_eq!(list.marked.len(), 2);
        list.paste("First");
        assert_eq!(list.shown.len(), 1);
        assert_eq!(list.targets().len(), 2);
        fixture.key(&mut list, KeyCode::Char('d'), KeyModifiers::CONTROL);
        assert_eq!(fixture.store.notes().unwrap().len(), 2);
        list.message.as_mut().unwrap().1 = Instant::now() - Duration::from_secs(10);
        assert!(matches!(list.tick(), Redraw::None));
        assert!(list.message.is_some());
        fixture.key(&mut list, KeyCode::Char('n'), KeyModifiers::NONE);
        assert_eq!(fixture.store.notes().unwrap().len(), 2);
        fixture.key(&mut list, KeyCode::Char('d'), KeyModifiers::CONTROL);
        fixture.key(&mut list, KeyCode::Char('y'), KeyModifiers::NONE);
        assert!(fixture.store.notes().unwrap().is_empty());
        assert!(list.marked.is_empty());
        assert_eq!(
            std::fs::read_dir(fixture.store.dir().join(".trash"))
                .unwrap()
                .count(),
            2
        );
    }

    #[test]
    fn searching_with_spaces_and_clearing_marks_are_distinct() {
        let fixture = Fixture::new();
        let mut list = ListView::load(&fixture.store, "First").unwrap();
        fixture.key(&mut list, KeyCode::Char(' '), KeyModifiers::NONE);
        assert_eq!(list.query, "First ");
        assert!(list.marked.is_empty());
        fixture.key(&mut list, KeyCode::Insert, KeyModifiers::NONE);
        assert_eq!(list.marked.len(), 1);
        fixture.key(&mut list, KeyCode::Esc, KeyModifiers::NONE);
        assert!(list.query.is_empty());
        assert_eq!(list.marked.len(), 1);
        fixture.key(&mut list, KeyCode::Esc, KeyModifiers::NONE);
        assert!(list.marked.is_empty());
        assert!(matches!(
            fixture.key(&mut list, KeyCode::Esc, KeyModifiers::NONE),
            Action::Quit
        ));
    }

    #[test]
    fn bulk_delete_reports_partial_failures() {
        let fixture = Fixture::new();
        let mut list = ListView::load(&fixture.store, "").unwrap();
        fixture.key(&mut list, KeyCode::Char('a'), KeyModifiers::CONTROL);
        std::fs::remove_file(fixture.store.dir().join("first.md")).unwrap();
        fixture.key(&mut list, KeyCode::Char('d'), KeyModifiers::CONTROL);
        fixture.key(&mut list, KeyCode::Char('y'), KeyModifiers::NONE);
        assert!(fixture.store.notes().unwrap().is_empty());
        assert!(list.message.as_ref().unwrap().0.contains("1 failed"));
        assert_eq!(
            std::fs::read_dir(fixture.store.dir().join(".trash"))
                .unwrap()
                .count(),
            1
        );
    }
}
