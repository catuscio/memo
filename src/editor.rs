use std::io::{self, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use crossterm::style::{Attribute, Print, SetAttribute};
use crossterm::terminal::{Clear, ClearType};
use crossterm::{cursor, queue};

use crate::app::Redraw;
use crate::clip;
use crate::store::{self, Store};
use crate::text::{
    cursor_in_line, index_at_col, is_space, line_str, push_shown, str_width, to_line, truncate,
    word_end, word_start, wrap_starts, Line,
};

const AUTOSAVE_DELAY: Duration = Duration::from_millis(700);
const GROUP_WINDOW: Duration = Duration::from_secs(2);
const UNDO_LIMIT: usize = 300;
const MESSAGE_TTL: Duration = Duration::from_millis(2500);
const HELP: &str = "^Q Quit  Esc List  ^F Find  ^A All  ^L Copy para  ^T Todo  ^O Edit";
const FIND_HELP: &str = "Enter Next  Up Previous  Esc Close";
const REVERSE_ON: &str = "\x1b[7m";
const REVERSE_OFF: &str = "\x1b[27m";

pub enum Action {
    Stay,
    Back,
    Quit,
    External,
}

type Pos = (usize, usize);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Insert,
    Delete,
    Other,
}

struct Snapshot {
    lines: Vec<Line>,
    cy: usize,
    cx: usize,
}

struct Find {
    query: String,
    origin: Pos,
    matches: Vec<Pos>,
    current: Option<usize>,
}

struct Block {
    row: usize,
    rows: usize,
    text: String,
}

struct Frame {
    cols: u16,
    rows: u16,
    blocks: Vec<Block>,
}

pub struct Editor {
    pub path: PathBuf,
    lines: Vec<Line>,
    cy: usize,
    cx: usize,
    anchor: Option<Pos>,
    want_col: Option<usize>,
    top: usize,
    width: usize,
    height: usize,
    cursor_at: (u16, u16),
    dirty: bool,
    last_edit: Instant,
    group: Option<Edit>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    message: Option<(String, Instant)>,
    find: Option<Find>,
    disk_mtime: Option<SystemTime>,
    disk_content: Option<String>,
    frame: Option<Frame>,
}

fn parse(content: &str) -> Vec<Line> {
    let body = content.strip_suffix('\n').unwrap_or(content);
    body.split('\n')
        .map(|l| to_line(l.strip_suffix('\r').unwrap_or(l)))
        .collect()
}

impl Editor {
    pub fn new(path: PathBuf, content: &str, dirty: bool, pos: Option<Pos>) -> Self {
        let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
        let mut e = Self {
            disk_mtime: store::modified(&path),
            disk_content: path.exists().then(|| content.to_string()),
            path,
            lines: parse(content),
            cy: 0,
            cx: 0,
            anchor: None,
            want_col: None,
            top: 0,
            width: (cols as usize).max(1),
            height: (rows as usize).saturating_sub(1).max(1),
            cursor_at: (0, 0),
            dirty,
            last_edit: Instant::now(),
            group: None,
            undo: Vec::new(),
            redo: Vec::new(),
            message: None,
            find: None,
            frame: None,
        };
        let (cy, cx) = pos.unwrap_or((usize::MAX, usize::MAX));
        e.cy = cy.min(e.lines.len() - 1);
        e.cx = cx.min(e.lines[e.cy].len());
        e
    }

    pub fn position(&self) -> Pos {
        (self.cy, self.cx)
    }

    fn reload(&mut self, content: &str) {
        self.lines = parse(content);
        self.cy = self.cy.min(self.lines.len() - 1);
        self.cx = self.cx.min(self.lines[self.cy].len());
        self.anchor = None;
        self.find = None;
        self.dirty = false;
        self.disk_mtime = store::modified(&self.path);
        self.disk_content = Some(content.to_string());
    }

    fn text(&self) -> String {
        let mut s = self.joined();
        s.push('\n');
        s
    }

    fn joined(&self) -> String {
        self.lines
            .iter()
            .map(|l| line_str(l))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn is_blank(&self) -> bool {
        self.lines.iter().all(|l| l.iter().all(|g| is_space(g)))
    }

    fn write(&mut self) -> io::Result<()> {
        let _guard = store::lock(&self.path)?;
        let on_disk = store::read_optional(&self.path)?;
        if on_disk != self.disk_content {
            let copy = store::conflict_path(&self.path);
            store::write_atomic(&copy, &self.text())?;
            self.path = copy;
            self.flash("Changed elsewhere; saved a conflict copy");
        } else {
            store::write_atomic(&self.path, &self.text())?;
        }
        self.disk_mtime = store::modified(&self.path);
        self.disk_content = Some(self.text());
        self.dirty = false;
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        if self.dirty && !self.is_blank() {
            self.write()?;
        }
        Ok(())
    }

    pub fn close(&mut self, store: &Store) -> io::Result<()> {
        if self.is_blank() {
            store.trash_if_unchanged(&self.path, self.disk_content.as_deref())?;
            self.dirty = false;
            return Ok(());
        }
        self.flush()?;
        let _ = store.save_position(&self.path, self.position());
        Ok(())
    }

    pub fn tick(&mut self) -> Redraw {
        let mut redraw = Redraw::None;
        if self.dirty && !self.is_blank() && self.last_edit.elapsed() >= AUTOSAVE_DELAY {
            if let Err(e) = self.write() {
                self.flash(format!("Save failed: {e}"));
                self.last_edit = Instant::now();
            }
            redraw = Redraw::Status;
        }
        if !self.dirty {
            let on_disk = store::modified(&self.path);
            if on_disk.is_some() && on_disk != self.disk_mtime {
                match store::read(&self.path) {
                    Ok(content) => {
                        self.reload(&content);
                        self.flash("Reloaded changes from disk");
                        redraw = Redraw::Full;
                    }
                    Err(err) => {
                        self.flash(format!("Reload failed: {err}"));
                        redraw = Redraw::Status;
                    }
                }
            }
        }
        if self
            .message
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() >= MESSAGE_TTL)
        {
            self.message = None;
            redraw = redraw.max(Redraw::Status);
        }
        redraw
    }

    pub fn flash(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), Instant::now()));
    }

    pub fn key(&mut self, k: KeyEvent, out: &mut impl Write) -> io::Result<Action> {
        if self.find.is_some() && self.find_key(k) {
            return Ok(Action::Stay);
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        match k.code {
            KeyCode::Esc if self.anchor.is_some() => self.anchor = None,
            KeyCode::Esc => return Ok(Action::Back),
            KeyCode::Char('q') if ctrl => return Ok(Action::Quit),
            KeyCode::Char('o') if ctrl => return Ok(Action::External),
            KeyCode::Char('s') if ctrl => self.save_now(),
            KeyCode::Char('a') if ctrl => self.select_all(out)?,
            KeyCode::Char('c') if ctrl => match self.selected_text() {
                Some(t) => self.copy(out, &t)?,
                None => self.flash("Select text to copy (Ctrl+Q to quit)"),
            },
            KeyCode::Char('x') if ctrl => self.cut(out)?,
            KeyCode::Char('y') if ctrl => {
                let t = self.selected_text().unwrap_or_else(|| self.joined());
                self.copy(out, t.trim_end_matches('\n'))?;
            }
            KeyCode::Char('l') if ctrl => self.copy_paragraph(out)?,
            KeyCode::Char('f') if ctrl => self.open_find(),
            KeyCode::Char('z') if ctrl => self.undo(),
            KeyCode::Char('r') if ctrl => self.redo(),
            KeyCode::Char('t') if ctrl => self.toggle_todo(),
            KeyCode::Char('k') if ctrl => self.kill_to_end(),
            KeyCode::Char('w') if ctrl => self.delete_word_back(),
            KeyCode::Char('e') if ctrl => {
                self.motion(false);
                self.cx = self.lines[self.cy].len();
            }
            KeyCode::Char('b') if alt => {
                self.motion(shift);
                self.word_left();
            }
            KeyCode::Char('f') if alt => {
                self.motion(shift);
                self.word_right();
            }
            KeyCode::Char(c) if !ctrl && !alt => self.insert_char(c),
            KeyCode::Enter => self.newline(),
            KeyCode::Tab => self.indent(),
            KeyCode::BackTab => self.outdent(),
            KeyCode::Backspace if ctrl || alt => self.delete_word_back(),
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => self.delete(),
            KeyCode::Up if ctrl || alt => self.scroll_view(false),
            KeyCode::Down if ctrl || alt => self.scroll_view(true),
            code => {
                self.motion(shift);
                match code {
                    KeyCode::Left if ctrl || alt => self.word_left(),
                    KeyCode::Right if ctrl || alt => self.word_right(),
                    KeyCode::Left => self.left(),
                    KeyCode::Right => self.right(),
                    KeyCode::Up => self.vertical(false),
                    KeyCode::Down => self.vertical(true),
                    KeyCode::Home => self.cx = 0,
                    KeyCode::End => self.cx = self.lines[self.cy].len(),
                    KeyCode::PageUp => (0..self.page()).for_each(|_| self.vertical(false)),
                    KeyCode::PageDown => (0..self.page()).for_each(|_| self.vertical(true)),
                    _ => {}
                }
            }
        }
        Ok(Action::Stay)
    }

    pub fn paste(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        if self.find.is_some() {
            let first = s.lines().next().unwrap_or("").to_string();
            if let Some(f) = self.find.as_mut() {
                f.query.push_str(&first);
            }
            self.find_update();
            return;
        }
        self.begin_edit(Edit::Other);
        for (i, part) in s.split('\n').enumerate() {
            if i > 0 {
                self.split_line(&[]);
            }
            self.raw_insert(part);
        }
    }

    fn save_now(&mut self) {
        if self.is_blank() {
            self.flash("Empty notes are not saved");
            return;
        }
        let res = if self.dirty { self.write() } else { Ok(()) };
        match res {
            Ok(()) => {
                if self.message.is_none() {
                    self.flash("Saved");
                }
            }
            Err(e) => self.flash(format!("Save failed: {e}")),
        }
    }

    fn page(&self) -> usize {
        self.height.saturating_sub(1).max(1)
    }

    fn motion(&mut self, extend: bool) {
        if extend {
            self.anchor.get_or_insert((self.cy, self.cx));
        } else {
            self.anchor = None;
        }
        self.group = None;
    }

    fn sel_range(&self) -> Option<(Pos, Pos)> {
        let a = self.anchor?;
        let c = (self.cy, self.cx);
        match a.cmp(&c) {
            std::cmp::Ordering::Less => Some((a, c)),
            std::cmp::Ordering::Greater => Some((c, a)),
            std::cmp::Ordering::Equal => None,
        }
    }

    fn text_in(&self, (s, e): (Pos, Pos)) -> String {
        if s.0 == e.0 {
            return line_str(&self.lines[s.0][s.1..e.1]);
        }
        let mut out = line_str(&self.lines[s.0][s.1..]);
        for l in &self.lines[s.0 + 1..e.0] {
            out.push('\n');
            out.push_str(&line_str(l));
        }
        out.push('\n');
        out.push_str(&line_str(&self.lines[e.0][..e.1]));
        out
    }

    fn selected_text(&self) -> Option<String> {
        self.sel_range().map(|r| self.text_in(r))
    }

    fn remove_range(&mut self, (s, e): (Pos, Pos)) {
        if s.0 == e.0 {
            self.lines[s.0].drain(s.1..e.1);
        } else {
            let tail = self.lines[e.0].split_off(e.1);
            self.lines[s.0].truncate(s.1);
            self.lines[s.0].extend(tail);
            self.lines.drain(s.0 + 1..=e.0);
        }
        self.cy = s.0;
        self.cx = s.1;
        self.anchor = None;
    }

    fn copy(&mut self, out: &mut impl Write, text: &str) -> io::Result<()> {
        clip::copy(out, text)?;
        let n = text.lines().count().max(1);
        self.flash(format!("Copied ({n} lines)"));
        Ok(())
    }

    fn select_all(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.group = None;
        self.anchor = Some((0, 0));
        self.cy = self.lines.len() - 1;
        self.cx = self.lines[self.cy].len();
        let text = self.joined();
        clip::copy(out, text.trim_end_matches('\n'))?;
        self.flash("Selected and copied the entire note");
        Ok(())
    }

    fn cut(&mut self, out: &mut impl Write) -> io::Result<()> {
        if let Some(t) = self.selected_text() {
            clip::copy(out, &t)?;
            self.begin_edit(Edit::Other);
            self.flash("Cut");
            return Ok(());
        }
        clip::copy(out, &format!("{}\n", line_str(&self.lines[self.cy])))?;
        self.checkpoint(Edit::Other);
        if self.lines.len() == 1 {
            self.lines[0].clear();
        } else {
            self.lines.remove(self.cy);
            self.cy = self.cy.min(self.lines.len() - 1);
        }
        self.cx = 0;
        self.flash("Line cut");
        Ok(())
    }

    fn copy_paragraph(&mut self, out: &mut impl Write) -> io::Result<()> {
        let blank = |l: &Line| l.iter().all(|g| is_space(g));
        if blank(&self.lines[self.cy]) {
            self.flash("Empty line; move into a paragraph first");
            return Ok(());
        }
        let mut a = self.cy;
        while a > 0 && !blank(&self.lines[a - 1]) {
            a -= 1;
        }
        let mut b = self.cy;
        while b + 1 < self.lines.len() && !blank(&self.lines[b + 1]) {
            b += 1;
        }
        let text = self.text_in(((a, 0), (b, self.lines[b].len())));
        clip::copy(out, &text)?;
        self.flash(format!("Paragraph copied ({} lines)", b - a + 1));
        Ok(())
    }

    fn open_find(&mut self) {
        self.find = Some(Find {
            query: String::new(),
            origin: (self.cy, self.cx),
            matches: Vec::new(),
            current: None,
        });
    }

    fn find_key(&mut self, k: KeyEvent) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let Some(f) = self.find.as_mut() else {
            return false;
        };
        match k.code {
            KeyCode::Esc => self.find = None,
            KeyCode::Enter | KeyCode::Down => self.find_step(true),
            KeyCode::Char('f' | 'g') if ctrl => self.find_step(true),
            KeyCode::Up => self.find_step(false),
            KeyCode::Backspace => {
                f.query.pop();
                self.find_update();
            }
            KeyCode::Char(c) if !ctrl && !alt => {
                f.query.push(c);
                self.find_update();
            }
            _ => {
                self.find = None;
                return false;
            }
        }
        true
    }

    fn find_update(&mut self) {
        let Some(f) = self.find.as_ref() else { return };
        let q = to_line(&f.query.to_lowercase());
        let origin = f.origin;
        let matches = search(&self.lines, &q);
        let current = matches
            .iter()
            .position(|&m| m >= origin)
            .or(if matches.is_empty() { None } else { Some(0) });
        if let Some(f) = self.find.as_mut() {
            f.matches = matches;
            f.current = current;
        }
        match current {
            Some(_) => self.select_current_match(),
            None => {
                self.anchor = None;
                (self.cy, self.cx) = origin;
            }
        }
    }

    fn find_step(&mut self, forward: bool) {
        let Some(f) = self.find.as_mut() else { return };
        let n = f.matches.len();
        if n == 0 {
            return;
        }
        let cur = f.current.unwrap_or(0);
        f.current = Some(if forward {
            (cur + 1) % n
        } else {
            (cur + n - 1) % n
        });
        self.select_current_match();
    }

    fn select_current_match(&mut self) {
        let Some(f) = self.find.as_ref() else { return };
        let Some(i) = f.current else { return };
        let (ly, lx) = f.matches[i];
        let len = to_line(&f.query).len();
        self.anchor = Some((ly, lx));
        self.cy = ly;
        self.cx = lx + len;
        self.want_col = None;
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            lines: self.lines.clone(),
            cy: self.cy,
            cx: self.cx,
        }
    }

    fn checkpoint(&mut self, kind: Edit) {
        let same_group = kind != Edit::Other
            && self.group == Some(kind)
            && self.last_edit.elapsed() < GROUP_WINDOW;
        if !same_group {
            let snap = self.snapshot();
            self.undo.push(snap);
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.group = Some(kind);
        self.want_col = None;
        self.dirty = true;
        self.last_edit = Instant::now();
    }

    fn begin_edit(&mut self, kind: Edit) -> bool {
        let sel = self.sel_range();
        self.checkpoint(if sel.is_some() { Edit::Other } else { kind });
        self.group = Some(kind);
        self.anchor = None;
        if let Some(r) = sel {
            self.remove_range(r);
            return true;
        }
        false
    }

    fn restore(&mut self, s: Snapshot) {
        self.lines = s.lines;
        self.cy = s.cy;
        self.cx = s.cx;
        self.anchor = None;
        self.group = None;
        self.want_col = None;
        self.dirty = true;
        self.last_edit = Instant::now();
    }

    fn undo(&mut self) {
        match self.undo.pop() {
            Some(s) => {
                let cur = self.snapshot();
                self.redo.push(cur);
                self.restore(s);
            }
            None => self.flash("Nothing to undo"),
        }
    }

    fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            let cur = self.snapshot();
            self.undo.push(cur);
            self.restore(s);
        }
    }

    fn raw_insert(&mut self, s: &str) {
        for g in to_line(s) {
            self.lines[self.cy].insert(self.cx, g);
            self.cx += 1;
        }
    }

    fn insert_char(&mut self, c: char) {
        self.begin_edit(if c == ' ' { Edit::Other } else { Edit::Insert });
        self.lines[self.cy].insert(self.cx, c.to_string());
        self.cx += 1;
    }

    fn split_line(&mut self, prefix: &[String]) {
        let rest = self.lines[self.cy].split_off(self.cx);
        let mut next = prefix.to_vec();
        next.extend(rest);
        self.cy += 1;
        self.lines.insert(self.cy, next);
        self.cx = prefix.len();
    }

    fn newline(&mut self) {
        self.begin_edit(Edit::Other);
        let line = &self.lines[self.cy];
        let indent = leading_spaces(line);
        if self.cx <= indent {
            self.split_line(&[]);
            return;
        }
        let (marker_len, next) = list_marker(&line[indent..]);
        if marker_len > 0 && line.len() == indent + marker_len && self.cx == line.len() {
            self.lines[self.cy].clear();
            self.cx = 0;
            return;
        }
        let mut prefix = vec![" ".to_string(); indent];
        if self.cx >= indent + marker_len {
            prefix.extend(next);
        }
        self.split_line(&prefix);
    }

    fn indent(&mut self) {
        if self.sel_range().is_some() {
            return;
        }
        self.begin_edit(Edit::Other);
        let line = &self.lines[self.cy];
        let indent = leading_spaces(line);
        if list_marker(&line[indent..]).0 > 0 {
            self.lines[self.cy].splice(0..0, [" ".to_string(), " ".to_string()]);
            self.cx += 2;
        } else {
            self.raw_insert("  ");
        }
    }

    fn outdent(&mut self) {
        let n = leading_spaces(&self.lines[self.cy]).min(2);
        if n == 0 {
            return;
        }
        self.begin_edit(Edit::Other);
        self.lines[self.cy].drain(0..n);
        self.cx = self.cx.saturating_sub(n);
    }

    fn backspace(&mut self) {
        if self.sel_range().is_some() {
            self.begin_edit(Edit::Other);
        } else if self.cx > 0 {
            self.begin_edit(Edit::Delete);
            self.cx -= 1;
            self.lines[self.cy].remove(self.cx);
        } else if self.cy > 0 {
            self.begin_edit(Edit::Delete);
            let cur = self.lines.remove(self.cy);
            self.cy -= 1;
            self.cx = self.lines[self.cy].len();
            self.lines[self.cy].extend(cur);
        }
    }

    fn delete(&mut self) {
        if self.sel_range().is_some() {
            self.begin_edit(Edit::Other);
        } else if self.cx < self.lines[self.cy].len() {
            self.begin_edit(Edit::Delete);
            self.lines[self.cy].remove(self.cx);
        } else if self.cy + 1 < self.lines.len() {
            self.begin_edit(Edit::Delete);
            let next = self.lines.remove(self.cy + 1);
            self.lines[self.cy].extend(next);
        }
    }

    fn delete_word_back(&mut self) {
        if self.sel_range().is_some() || self.cx == 0 {
            return self.backspace();
        }
        let start = word_start(&self.lines[self.cy], self.cx);
        self.begin_edit(Edit::Other);
        self.lines[self.cy].drain(start..self.cx);
        self.cx = start;
    }

    fn kill_to_end(&mut self) {
        if self.sel_range().is_some() {
            return self.delete();
        }
        if self.cx < self.lines[self.cy].len() {
            self.begin_edit(Edit::Other);
            self.lines[self.cy].truncate(self.cx);
        } else {
            self.delete();
        }
    }

    fn toggle_todo(&mut self) {
        self.begin_edit(Edit::Other);
        let line = &mut self.lines[self.cy];
        let indent = leading_spaces(line);
        let rest = line_str(&line[indent..]);
        let (remove, insert) = if rest.starts_with("- [ ] ") {
            (6, "- [x] ")
        } else if rest.starts_with("- [x] ") || rest.starts_with("- [X] ") {
            (6, "- [ ] ")
        } else if rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("+ ") {
            (2, "- [ ] ")
        } else {
            (0, "- [ ] ")
        };
        line.splice(indent..indent + remove, to_line(insert));
        if self.cx >= indent {
            let past = self.cx.saturating_sub(indent + remove);
            self.cx = indent + insert.len() + past;
        }
    }

    fn left(&mut self) {
        self.want_col = None;
        if self.cx > 0 {
            self.cx -= 1;
        } else if self.cy > 0 {
            self.cy -= 1;
            self.cx = self.lines[self.cy].len();
        }
    }

    fn right(&mut self) {
        self.want_col = None;
        if self.cx < self.lines[self.cy].len() {
            self.cx += 1;
        } else if self.cy + 1 < self.lines.len() {
            self.cy += 1;
            self.cx = 0;
        }
    }

    fn word_left(&mut self) {
        if self.cx == 0 {
            return self.left();
        }
        self.want_col = None;
        self.cx = word_start(&self.lines[self.cy], self.cx);
    }

    fn word_right(&mut self) {
        if self.cx == self.lines[self.cy].len() {
            return self.right();
        }
        self.want_col = None;
        self.cx = word_end(&self.lines[self.cy], self.cx);
    }

    fn vertical(&mut self, down: bool) {
        let w = self.width;
        let starts = wrap_starts(&self.lines[self.cy], w);
        let (r, col) = cursor_in_line(&self.lines[self.cy], &starts, self.cx);
        let want = *self.want_col.get_or_insert(col);
        let row = if down {
            if r + 1 < starts.len() {
                r + 1
            } else if self.cy + 1 < self.lines.len() {
                self.cy += 1;
                0
            } else {
                self.cx = self.lines[self.cy].len();
                return;
            }
        } else if r > 0 {
            r - 1
        } else if self.cy > 0 {
            self.cy -= 1;
            wrap_starts(&self.lines[self.cy], w).len() - 1
        } else {
            self.cx = 0;
            return;
        };
        let line = &self.lines[self.cy];
        self.cx = index_at_col(line, &wrap_starts(line, w), row, want);
    }

    fn scroll_view(&mut self, down: bool) {
        self.motion(false);
        let w = self.width;
        if down {
            if self.top + 1 >= self.lines.len() {
                return;
            }
            self.top += 1;
            if self.cy < self.top {
                self.cy = self.top;
                self.cx = self.cx.min(self.lines[self.cy].len());
            }
        } else {
            if self.top == 0 {
                return;
            }
            self.top -= 1;
            loop {
                let line = &self.lines[self.cy];
                let (r, _) = cursor_in_line(line, &wrap_starts(line, w), self.cx);
                let above: usize = self.lines[self.top..self.cy]
                    .iter()
                    .map(|l| wrap_starts(l, w).len())
                    .sum();
                if above + r < self.height || self.cy == self.top {
                    break;
                }
                self.cy -= 1;
                self.cx = self.cx.min(self.lines[self.cy].len());
            }
        }
    }

    fn scroll(&mut self) -> usize {
        let (w, h) = (self.width, self.height);
        if self.cy < self.top {
            self.top = self.cy;
        }
        let line = &self.lines[self.cy];
        let (r, _) = cursor_in_line(line, &wrap_starts(line, w), self.cx);
        let rows = |l: &Line| wrap_starts(l, w).len();
        let mut above: usize = self.lines[self.top..self.cy].iter().map(rows).sum();
        while self.top < self.cy && above + r >= h {
            above -= rows(&self.lines[self.top]);
            self.top += 1;
        }
        if self.top == self.cy && r >= h {
            r + 1 - h
        } else {
            0
        }
    }

    pub fn draw(&mut self, out: &mut impl Write, cols: u16, rows: u16) -> io::Result<()> {
        self.width = (cols as usize).max(1);
        self.height = (rows as usize).saturating_sub(1).max(1);
        let (w, h) = (self.width, self.height);
        let skip = self.scroll();
        let sel = self.sel_range();
        let mut blocks = Vec::new();
        let mut row = 0;
        let mut li = self.top;
        let mut cur = (0, 0);
        while row < h && li < self.lines.len() {
            let line = &self.lines[li];
            let starts = wrap_starts(line, w);
            let first = if li == self.top { skip } else { 0 };
            let visible = (starts.len() - first).min(h - row);
            let from = starts[first];
            let to = starts.get(first + visible).copied().unwrap_or(line.len());
            let mut text = String::new();
            let mut inside = false;
            for (gi, g) in line.iter().enumerate().take(to).skip(from) {
                let selected = sel.is_some_and(|(a, b)| (li, gi) >= a && (li, gi) < b);
                if selected != inside {
                    text.push_str(if selected { REVERSE_ON } else { REVERSE_OFF });
                    inside = selected;
                }
                push_shown(&mut text, g);
            }
            if inside {
                text.push_str(REVERSE_OFF);
            }
            if li == self.cy {
                let (r, c) = cursor_in_line(line, &starts, self.cx);
                cur = (c.min(w - 1), (row + r).saturating_sub(first).min(h - 1));
            }
            blocks.push(Block {
                row,
                rows: visible,
                text,
            });
            row += visible;
            li += 1;
        }

        let prev = self.frame.take().filter(|f| {
            f.cols == cols
                && f.rows == rows
                && f.blocks.len() == blocks.len()
                && f.blocks
                    .iter()
                    .zip(&blocks)
                    .all(|(a, b)| a.row == b.row && a.rows == b.rows)
        });
        match &prev {
            Some(p) => {
                for (old, new) in p.blocks.iter().zip(&blocks) {
                    if old.text != new.text {
                        for r in new.row..new.row + new.rows {
                            queue!(
                                out,
                                cursor::MoveTo(0, r as u16),
                                Clear(ClearType::CurrentLine)
                            )?;
                        }
                        queue!(out, cursor::MoveTo(0, new.row as u16), Print(&new.text))?;
                    }
                }
            }
            None => {
                queue!(out, Clear(ClearType::All))?;
                for b in blocks.iter().filter(|b| !b.text.is_empty()) {
                    queue!(out, cursor::MoveTo(0, b.row as u16), Print(&b.text))?;
                }
            }
        }
        self.frame = Some(Frame { cols, rows, blocks });
        self.cursor_at = (cur.0 as u16, cur.1 as u16);
        self.draw_status(out, cols, rows)
    }

    pub fn draw_status(&self, out: &mut impl Write, cols: u16, rows: u16) -> io::Result<()> {
        let w = (cols as usize).saturating_sub(1);
        let y = rows.saturating_sub(1);
        queue!(out, cursor::MoveTo(0, y), Clear(ClearType::CurrentLine))?;

        if let Some(f) = &self.find {
            let label = "Find: ";
            let count = match (f.current, f.matches.len()) {
                (_, 0) if f.query.is_empty() => String::new(),
                (_, 0) => "  No matches".to_string(),
                (Some(i), n) => format!("  {}/{n}", i + 1),
                (None, n) => format!("  {n} matches"),
            };
            let query = truncate(&f.query, w.saturating_sub(str_width(label) + 12));
            let room = w.saturating_sub(str_width(label) + str_width(&query) + str_width(&count));
            let help = if room > 3 {
                format!("   {}", truncate(FIND_HELP, room - 3))
            } else {
                String::new()
            };
            let cx = (str_width(label) + str_width(&query)).min(w) as u16;
            return queue!(
                out,
                SetAttribute(Attribute::Bold),
                Print(label),
                SetAttribute(Attribute::Reset),
                Print(&query),
                Print(count),
                SetAttribute(Attribute::Dim),
                Print(help),
                SetAttribute(Attribute::Reset),
                cursor::MoveTo(cx, y),
                cursor::Show,
            );
        }

        let title = if self.is_blank() {
            "New note".to_string()
        } else {
            store::title_of(&self.joined())
        };
        let state = if self.dirty { "Editing" } else { "Saved" };
        let essential = "^Q Quit  Esc List";
        let left_limit = if self.message.is_none() {
            w.saturating_sub(str_width(essential) + 4).min(40)
        } else {
            w.min(24)
        };
        let left = truncate(&format!("{title}  {state}"), left_limit);
        let (right, highlight) = match &self.message {
            Some((m, _)) => (m.as_str(), true),
            None => (HELP, false),
        };
        let room = w.saturating_sub(str_width(&left));
        let right = if room > 3 {
            format!("   {}", truncate(right, room - 3))
        } else {
            String::new()
        };
        queue!(out, SetAttribute(Attribute::Dim), Print(&left))?;
        if highlight {
            queue!(
                out,
                SetAttribute(Attribute::Reset),
                SetAttribute(Attribute::Bold)
            )?;
        }
        queue!(
            out,
            Print(right),
            SetAttribute(Attribute::Reset),
            cursor::MoveTo(self.cursor_at.0, self.cursor_at.1),
            cursor::Show,
        )
    }
}

fn search(lines: &[Line], q: &[String]) -> Vec<Pos> {
    let mut found = Vec::new();
    if q.is_empty() {
        return found;
    }
    for (li, line) in lines.iter().enumerate() {
        if line.len() < q.len() {
            continue;
        }
        let lower: Vec<String> = line.iter().map(|g| g.to_lowercase()).collect();
        for i in 0..=lower.len() - q.len() {
            if lower[i..i + q.len()] == *q {
                found.push((li, i));
            }
        }
    }
    found
}

fn leading_spaces(line: &[String]) -> usize {
    line.iter().take_while(|g| g.as_str() == " ").count()
}

fn list_marker(line: &[String]) -> (usize, Line) {
    let head = line_str(&line[..line.len().min(12)]);
    if ["- [ ] ", "- [x] ", "- [X] "]
        .iter()
        .any(|p| head.starts_with(p))
    {
        return (6, to_line("- [ ] "));
    }
    if let Some(p) = ["- ", "* ", "+ "].iter().find(|p| head.starts_with(*p)) {
        return (2, to_line(p));
    }
    let digits = head.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=9).contains(&digits) && head[digits..].starts_with(". ") {
        let n: u64 = head[..digits].parse().unwrap_or(0);
        return (digits + 2, to_line(&format!("{}. ", n + 1)));
    }
    (0, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(content: &str) -> Editor {
        Editor::new(PathBuf::from("/nonexistent/test.md"), content, false, None)
    }

    fn press(e: &mut Editor, code: KeyCode, mods: KeyModifiers) {
        let mut sink = Vec::new();
        e.key(KeyEvent::new(code, mods), &mut sink).unwrap();
    }

    fn typ(e: &mut Editor, s: &str) {
        for c in s.chars() {
            press(e, KeyCode::Char(c), KeyModifiers::NONE);
        }
    }

    const NONE: KeyModifiers = KeyModifiers::NONE;
    const CTRL: KeyModifiers = KeyModifiers::CONTROL;
    const SHIFT: KeyModifiers = KeyModifiers::SHIFT;

    #[test]
    fn list_continues_and_ends() {
        let mut e = ed("");
        typ(&mut e, "- Apple");
        press(&mut e, KeyCode::Enter, NONE);
        typ(&mut e, "Pear");
        press(&mut e, KeyCode::Enter, NONE);
        press(&mut e, KeyCode::Enter, NONE);
        assert_eq!(e.text(), "- Apple\n- Pear\n\n");
    }

    #[test]
    fn numbered_and_todo_lists() {
        let mut e = ed("  9. Nine");
        press(&mut e, KeyCode::Enter, NONE);
        assert_eq!(e.joined(), "  9. Nine\n  10. ");
        let mut e = ed("- [x] Done");
        press(&mut e, KeyCode::Enter, NONE);
        assert_eq!(e.joined(), "- [x] Done\n- [ ] ");
    }

    #[test]
    fn toggle_todo_cycles() {
        let mut e = ed("Buy milk");
        press(&mut e, KeyCode::Char('t'), CTRL);
        assert_eq!(e.joined(), "- [ ] Buy milk");
        assert_eq!(e.cx, e.lines[0].len());
        press(&mut e, KeyCode::Char('t'), CTRL);
        assert_eq!(e.joined(), "- [x] Buy milk");
        press(&mut e, KeyCode::Char('t'), CTRL);
        assert_eq!(e.joined(), "- [ ] Buy milk");
    }

    #[test]
    fn undo_groups_words() {
        let mut e = ed("");
        typ(&mut e, "hello world");
        press(&mut e, KeyCode::Char('z'), CTRL);
        assert_eq!(e.joined(), "hello ");
        press(&mut e, KeyCode::Char('z'), CTRL);
        assert_eq!(e.joined(), "hello");
        press(&mut e, KeyCode::Char('r'), CTRL);
        assert_eq!(e.joined(), "hello ");
    }

    #[test]
    fn paste_keeps_tabs_and_normalizes_newlines() {
        let mut e = ed("");
        e.paste("a\r\nb\rc\td");
        assert_eq!(e.joined(), "a\nb\nc\td");
    }

    #[test]
    fn vertical_moves_through_wrapped_rows() {
        let mut e = ed("abcdefghij\nxy");
        e.width = 4;
        (e.cy, e.cx) = (0, 1);
        e.vertical(true);
        assert_eq!((e.cy, e.cx), (0, 5));
        e.vertical(true);
        assert_eq!((e.cy, e.cx), (0, 9));
        e.vertical(true);
        assert_eq!((e.cy, e.cx), (1, 1));
        e.vertical(false);
        assert_eq!((e.cy, e.cx), (0, 9));
    }

    #[test]
    fn keeps_text_exact() {
        let e = ed("First line\n\n\tThird line\n");
        assert_eq!(e.text(), "First line\n\n\tThird line\n");
    }

    #[test]
    fn shift_selection_replaces_on_type() {
        let mut e = ed("Hi world");
        e.cx = 0;
        press(&mut e, KeyCode::Right, SHIFT);
        press(&mut e, KeyCode::Right, SHIFT);
        assert_eq!(e.selected_text().as_deref(), Some("Hi"));
        typ(&mut e, "By");
        assert_eq!(e.joined(), "By world");
        press(&mut e, KeyCode::Char('z'), CTRL);
        assert_eq!(e.joined(), "Hi world");
    }

    #[test]
    fn select_all_selects_only_body() {
        let mut e = ed("One\nTwo\n");
        press(&mut e, KeyCode::Char('a'), CTRL);
        assert_eq!(e.selected_text().as_deref(), Some("One\nTwo"));
        press(&mut e, KeyCode::Backspace, NONE);
        assert_eq!(e.joined(), "");
    }

    #[test]
    fn multi_line_selection_and_cut() {
        let mut e = ed("abc\ndef\nghi");
        (e.cy, e.cx) = (0, 1);
        press(&mut e, KeyCode::Down, SHIFT);
        assert_eq!(e.selected_text().as_deref(), Some("bc\nd"));
        press(&mut e, KeyCode::Char('x'), CTRL);
        assert_eq!(e.joined(), "aef\nghi");
        press(&mut e, KeyCode::Char('x'), CTRL);
        assert_eq!(e.joined(), "ghi");
    }

    #[test]
    fn find_selects_matches_and_wraps() {
        let mut e = ed("Apple pie\nbanana\napple");
        (e.cy, e.cx) = (1, 0);
        press(&mut e, KeyCode::Char('f'), CTRL);
        typ(&mut e, "apple");
        assert_eq!(e.position(), (2, 5));
        assert_eq!(e.selected_text().as_deref(), Some("apple"));
        press(&mut e, KeyCode::Enter, NONE);
        assert_eq!(e.position(), (0, 5));
        press(&mut e, KeyCode::Esc, NONE);
        assert!(e.find.is_none());
        assert!(e.anchor.is_some());
        press(&mut e, KeyCode::Esc, NONE);
        assert!(e.anchor.is_none());
    }

    #[test]
    fn scroll_view_drags_cursor_along() {
        let mut e = ed("1\n2\n3\n4\n5\n6");
        e.height = 3;
        (e.cy, e.cx) = (0, 0);
        e.scroll_view(true);
        assert_eq!((e.top, e.cy), (1, 1));
        e.cy = 3;
        e.scroll_view(false);
        assert_eq!((e.top, e.cy), (0, 2));
    }

    #[test]
    fn restores_cursor_position_clamped() {
        let e = Editor::new(PathBuf::from("/x.md"), "ab\ncd", false, Some((1, 99)));
        assert_eq!(e.position(), (1, 2));
        let e = Editor::new(PathBuf::from("/x.md"), "ab", false, Some((5, 1)));
        assert_eq!(e.position(), (0, 1));
    }

    #[test]
    fn writes_conflict_copy_when_changed_elsewhere() {
        let dir = std::env::temp_dir().join(format!("tote-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.md");
        std::fs::write(&path, "Original\n").unwrap();
        let mut e = Editor::new(path.clone(), "Original\n", false, None);
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, "Edited elsewhere\n").unwrap();
        typ(&mut e, " added");
        e.write().unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "Edited elsewhere\n"
        );
        assert_ne!(e.path, path);
        assert_eq!(
            std::fs::read_to_string(&e.path).unwrap(),
            "Original added\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn conflict_detection_compares_content_even_when_mtime_matches() {
        let dir = std::env::temp_dir().join(format!("tote-same-time-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.md");
        std::fs::write(&path, "Original\n").unwrap();
        let mut e = Editor::new(path.clone(), "Original\n", false, None);
        let modified = e.disk_mtime.unwrap();
        std::fs::write(&path, "Changed!\n").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        typ(&mut e, " local");
        e.write().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "Changed!\n");
        assert_ne!(e.path, path);
        assert_eq!(
            std::fs::read_to_string(&e.path).unwrap(),
            "Original local\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
