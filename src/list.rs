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
const HELP: &str = "Enter Open  ^N New  ^P Pin  ^C Copy  ^D Delete  Esc Quit";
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
    confirm_delete: bool,
    message: Option<(String, Instant)>,
    prev: Option<(u16, u16, Vec<String>)>,
}

impl ListView {
    pub fn load(store: &Store) -> io::Result<Self> {
        let mut v = Self {
            notes: Vec::new(),
            query: String::new(),
            shown: Vec::new(),
            sel: 0,
            top: 0,
            confirm_delete: false,
            message: None,
            prev: None,
        };
        v.reload(store, None)?;
        Ok(v)
    }

    pub fn reload(&mut self, store: &Store, select: Option<&Path>) -> io::Result<()> {
        let keep = select.map(Path::to_path_buf).or_else(|| self.selected().map(|n| n.path.clone()));
        self.notes = store.notes()?;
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
        let terms: Vec<String> = self.query.to_lowercase().split_whitespace().map(String::from).collect();
        self.shown = (0..self.notes.len()).filter(|&i| self.notes[i].matches(&terms)).collect();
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

    fn flash(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), Instant::now()));
    }

    pub fn tick(&mut self) -> Redraw {
        if self.message.as_ref().is_some_and(|(_, t)| t.elapsed() >= MESSAGE_TTL) {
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

        if self.confirm_delete {
            self.confirm_delete = false;
            self.message = None;
            if matches!(k.code, KeyCode::Char('y' | 'Y')) {
                if let Some(path) = self.selected().map(|n| n.path.clone()) {
                    store.trash(&path)?;
                    self.reload(store, None)?;
                    self.flash("Moved to .trash; removed after 30 days");
                }
            }
            return Ok(Action::Stay);
        }

        match k.code {
            KeyCode::Char('q') if ctrl => return Ok(Action::Quit),
            KeyCode::Esc if self.query.is_empty() => return Ok(Action::Quit),
            KeyCode::Esc => self.set_query(String::new()),
            KeyCode::Enter => {
                return Ok(match self.selected() {
                    Some(n) => Action::Open(n.path.clone()),
                    None => Action::New(self.query.clone()),
                })
            }
            KeyCode::Char('n') if ctrl => return Ok(Action::New(String::new())),
            KeyCode::Char('p') if ctrl => {
                if let Some(path) = self.selected().map(|n| n.path.clone()) {
                    let pinned = store.toggle_pin(&path)?;
                    self.reload(store, Some(&path))?;
                    self.flash(if pinned { "Pinned" } else { "Unpinned" });
                }
            }
            KeyCode::Char('c' | 'y') if ctrl => {
                if let Some(path) = self.selected().map(|n| n.path.clone()) {
                    let text = store::read(&path)?;
                    clip::copy(out, text.trim_end_matches('\n'))?;
                    self.flash("Entire note copied");
                }
            }
            KeyCode::Char('d') if ctrl => {
                if let Some(n) = self.selected() {
                    let msg = format!("Delete \"{}\"? (y/n)", truncate(&n.title, 30));
                    self.confirm_delete = true;
                    self.flash(msg);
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

    fn delete_query_word(&mut self) {
        let trimmed = self.query.trim_end();
        let cut = trimmed.rfind(char::is_whitespace).map(|i| i + 1).unwrap_or(0);
        self.set_query(trimmed[..cut].to_string());
    }

    fn row_text(&self, note: &Note, selected: bool, w: usize) -> String {
        let pin = if note.pinned { "📌 " } else { "" };
        let time = ago(note.modified);
        let avail = w.saturating_sub(str_width(pin) + str_width(&time) + 3);
        let title = truncate(&note.title, avail);
        let rest = avail.saturating_sub(str_width(&title));
        let preview = if rest > 6 && !note.preview.is_empty() {
            format!("  {}", truncate(&note.preview, rest - 2))
        } else {
            String::new()
        };
        let used = str_width(pin) + str_width(&title) + str_width(&preview) + str_width(&time);
        let pad = " ".repeat(w.saturating_sub(used + 1));
        let rev = if selected { REVERSE } else { "" };
        format!("{rev}{pin}{title}{DIM}{preview}{NORMAL}{pad}{DIM}{time}{RESET}")
    }

    pub fn draw(&mut self, out: &mut impl Write, cols: u16, rows: u16) -> io::Result<()> {
        let w = cols as usize;
        let list_rows = (rows as usize).saturating_sub(2).max(1);
        if self.sel < self.top {
            self.top = self.sel;
        }
        if self.sel >= self.top + list_rows {
            self.top = self.sel + 1 - list_rows;
        }

        let mut lines = Vec::with_capacity(list_rows + 1);
        lines.push(if self.query.is_empty() {
            format!("{DIM}{}{RESET}", truncate("Type to search (Korean initials supported)", w.saturating_sub(1)))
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

        match self.prev.take().filter(|(c, r, _)| *c == cols && *r == rows) {
            Some((_, _, old)) => {
                for (y, (a, b)) in old.iter().zip(&lines).enumerate() {
                    if a != b {
                        queue!(out, cursor::MoveTo(0, y as u16), Clear(ClearType::CurrentLine), Print(b))?;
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
            None => (format!("Notes: {}  {HELP}", self.shown.len()), false),
        };
        queue!(
            out,
            cursor::MoveTo(0, rows.saturating_sub(1)),
            Clear(ClearType::CurrentLine),
            SetAttribute(if highlight { Attribute::Bold } else { Attribute::Dim }),
            Print(truncate(&text, w)),
            SetAttribute(Attribute::Reset),
            cursor::MoveTo(str_width(&self.query).min(w) as u16, 0),
            cursor::Show
        )
    }
}

fn ago(t: SystemTime) -> String {
    let secs = SystemTime::now().duration_since(t).map(|d| d.as_secs()).unwrap_or(0);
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
