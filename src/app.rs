use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind};
use crossterm::{cursor, execute, queue, terminal};

use crate::editor::{self, Editor};
use crate::list::{self, ListView};
use crate::store::{self, Store};

pub enum Start {
    New,
    List(String),
    Today,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Redraw {
    None,
    Status,
    Full,
}

struct Terminal;

impl Terminal {
    fn enter() -> io::Result<Self> {
        resume()?;
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            suspend();
            prev(info);
        }));
        Ok(Self)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        suspend();
    }
}

fn resume() -> io::Result<()> {
    terminal::enable_raw_mode()?;
    execute!(
        io::stdout(),
        terminal::EnterAlternateScreen,
        EnableBracketedPaste,
        cursor::SetCursorStyle::SteadyBar
    )
}

fn suspend() {
    let _ = execute!(
        io::stdout(),
        cursor::SetCursorStyle::DefaultUserShape,
        cursor::Show,
        DisableBracketedPaste,
        terminal::LeaveAlternateScreen
    );
    let _ = terminal::disable_raw_mode();
}

fn open_daily(store: &Store) -> io::Result<Editor> {
    let path = store.daily_path();
    if path.exists() {
        let pos = store.position(&path);
        return Ok(Editor::new(path.clone(), &store::read(&path)?, false, pos));
    }
    Ok(Editor::new(
        path,
        &format!("# {}\n\n", store::today()),
        false,
        None,
    ))
}

fn external_edit(path: &Path) -> io::Result<()> {
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .ok()
        .filter(|e| !e.trim().is_empty())
        .unwrap_or_else(|| "vi".into());
    let status = Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("sh")
        .arg(path)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{editor} exited with status {status}"
        )))
    }
}

pub fn run(store: &Store, start: Start) -> io::Result<()> {
    let query = match &start {
        Start::List(query) => query.as_str(),
        _ => "",
    };
    let mut list = ListView::load(store, query)?;
    let mut editor = match start {
        Start::New => Some(Editor::new(store.new_note_path(), "", false, None)),
        Start::Today => Some(open_daily(store)?),
        Start::List(_) => None,
    };
    let _term = Terminal::enter()?;
    let mut out = BufWriter::new(io::stdout());
    let mut redraw = Redraw::Full;

    loop {
        if redraw != Redraw::None {
            let (cols, rows) = terminal::size()?;
            queue!(out, terminal::BeginSynchronizedUpdate)?;
            match (&mut editor, redraw) {
                (Some(e), Redraw::Full) => e.draw(&mut out, cols, rows)?,
                (Some(e), _) => e.draw_status(&mut out, cols, rows)?,
                (None, Redraw::Full) => list.draw(&mut out, cols, rows)?,
                (None, _) => list.draw_status(&mut out, cols, rows)?,
            }
            queue!(out, terminal::EndSynchronizedUpdate)?;
            out.flush()?;
            redraw = Redraw::None;
        }

        if !event::poll(Duration::from_millis(200))? {
            redraw = match &mut editor {
                Some(e) => e.tick(),
                None => list.tick(),
            };
            continue;
        }

        let key = match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => k,
            Event::Paste(s) => {
                match &mut editor {
                    Some(e) => e.paste(&s),
                    None => list.paste(&s),
                }
                redraw = Redraw::Full;
                continue;
            }
            Event::Resize(..) => {
                redraw = Redraw::Full;
                continue;
            }
            _ => continue,
        };
        redraw = Redraw::Full;

        if let Some(e) = &mut editor {
            let quit = match e.key(key, &mut out)? {
                editor::Action::Stay => continue,
                editor::Action::Back => false,
                editor::Action::Quit => true,
                editor::Action::External => {
                    if let Err(err) = e.flush() {
                        e.flash(format!("Save failed: {err}"));
                        continue;
                    }
                    out.flush()?;
                    suspend();
                    let result = external_edit(&e.path);
                    resume()?;
                    match store::read(&e.path) {
                        Ok(content) => {
                            *e = Editor::new(e.path.clone(), &content, false, Some(e.position()))
                        }
                        Err(err) => e.flash(format!("Reload failed: {err}")),
                    }
                    if let Err(err) = result {
                        e.flash(format!("External editor: {err}"));
                    }
                    continue;
                }
            };
            if let Err(err) = e.close(store) {
                e.flash(format!("Save failed: {err}"));
                continue;
            }
            if quit {
                break;
            }
            let path = e.path.clone();
            editor = None;
            if let Err(err) = list.reload(store, Some(&path)) {
                list.flash(format!("Refresh failed: {err}"));
            }
            continue;
        }

        let action = match list.key(key, store, &mut out) {
            Ok(action) => action,
            Err(err) => {
                list.flash(format!("Action failed: {err}"));
                continue;
            }
        };
        match action {
            list::Action::Stay => {}
            list::Action::Quit => break,
            list::Action::Open(path) => match store::read(&path) {
                Ok(content) => {
                    let pos = store.position(&path);
                    editor = Some(Editor::new(path, &content, false, pos));
                }
                Err(err) => list.flash(format!("Open failed: {err}")),
            },
            list::Action::New(initial) => {
                let dirty = !initial.is_empty();
                editor = Some(Editor::new(store.new_note_path(), &initial, dirty, None));
            }
        }
    }
    Ok(())
}
