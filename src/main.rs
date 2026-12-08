mod app;
mod clip;
mod editor;
mod list;
mod store;
mod text;
mod update;

use std::io::{self, IsTerminal, Read, Write};
use std::sync::mpsc;
use std::time::Duration;

use store::Store;

const STDIN_WAIT: Duration = Duration::from_secs(3);

const HELP: &str = "\
tote: terminal notepad

Usage
  tote                 Choose a note from the searchable list
  tote new             Write a new note
  tote pick [query]    Choose a note, optionally starting with a search
  tote l [query]       List / search notes (supports Korean initials)
  tote today           Open today's note
  tote buy milk        Append a timestamped line to inbox.md
  tote cat [query]     Print a matching note (latest if no query)
  tote path            Print the storage directory
  tote update          Update to the latest release (--force reinstalls)
  pbpaste | tote       Save standard input as a new note
  tote -- ls           Add text that matches a command name to the inbox

Editing
  Esc          Save and return to list (clear selection first)
  Ctrl+Q       Save and quit       Ctrl+O       Open in $EDITOR
  Ctrl+A       Select all + copy   Shift+Arrows Select a range
  Ctrl+C       Copy selection      Ctrl+X       Cut selection / current line
  Ctrl+Y       Copy selection/all  Ctrl+L       Copy current paragraph
  Ctrl+F       Find (Enter: next, Up: previous)
  Option+Up/Down Scroll the view
  Ctrl+T       Toggle checkbox     Ctrl+Z/R     Undo/redo
  Ctrl+K       Delete to line end  Ctrl+W       Delete word
  Tab          Indent (whole line in lists); Shift+Tab: unindent
  Notes autosave when you pause typing. Conflicts are saved as copies.

List
  Type         Search immediately
  Enter        Open note (create one from the query if no results)
  Up/Down      Choose a note       Tab          Toggle note preview
  Ctrl+N       New note            Ctrl+P       Pin/unpin
  Space        Mark/unmark (when search is empty)
  Ctrl+Space   Mark/unmark in search (Insert also works)
  Ctrl+A       Mark all results    Esc          Clear search, then marks
  Ctrl+C       Copy marked notes   Ctrl+D       Delete marked notes (confirm)
  Ctrl+R       Refresh from disk
  With no marked notes, copy/delete applies to the highlighted note.
  Marked notes remain selected across searches. Trash is kept for 30 days.

To select only the note with Cmd+A, map it to Ctrl+A (0x01):
  Ghostty: keybind = super+a=text:\\x01
  iTerm2:  Settings > Keys > Key Bindings: Cmd+A -> Send Hex Code 0x01

Storage: ~/Documents/tote (override with TOTE_DIR)
Updates: checked once a day (TOTE_NO_UPDATE_CHECK=1 turns this off)
";

fn main() {
    if let Err(e) = run() {
        eprintln!("tote: {e}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = Store::open()?;
    match args.first().map(String::as_str) {
        None if !io::stdin().is_terminal() => from_stdin(&store),
        None => interactive(&store, app::Start::List(String::new())),
        Some("-h" | "--help" | "help") => {
            print!("{HELP}");
            show_update_notice();
            Ok(())
        }
        Some("new") => interactive(&store, app::Start::New),
        Some("l" | "ls" | "list" | "pick" | "open") => {
            interactive(&store, app::Start::List(args[1..].join(" ")))
        }
        Some("today") => interactive(&store, app::Start::Today),
        Some("cat") => cat(&store, &args[1..].join(" ")),
        Some("update") => match args.get(1).map(String::as_str) {
            None => update::run(false),
            Some("--force") => update::run(true),
            Some(_) => Err(io::Error::other("Usage: tote update [--force]")),
        },
        Some("path") => {
            println!("{}", store.dir().display());
            Ok(())
        }
        Some("--") => add(&store, &args[1..].join(" ")),
        Some(_) => add(&store, &args.join(" ")),
    }
}

/// Runs the full-screen app, checking for a newer release meanwhile and mentioning it on exit.
fn interactive(store: &Store, start: app::Start) -> io::Result<()> {
    update::check_in_background();
    app::run(store, start)?;
    show_update_notice();
    Ok(())
}

fn show_update_notice() {
    if io::stderr().is_terminal() {
        if let Some(notice) = update::notice() {
            eprint!("\n{notice}");
        }
    }
}

fn add(store: &Store, text: &str) -> io::Result<()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(());
    }
    store.append_inbox(text)?;
    println!("Added to inbox: {text}");
    Ok(())
}

fn from_stdin(store: &Store) -> io::Result<()> {
    let (tx, rx) = mpsc::channel::<Option<io::Result<String>>>();
    std::thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut started = false;
        let result = loop {
            match stdin.read(&mut chunk) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if !started {
                        started = true;
                        let _ = tx.send(None);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => break Err(e),
            }
        };
        let _ =
            tx.send(Some(result.and_then(|()| {
                String::from_utf8(buf).map_err(io::Error::other)
            })));
    });
    let first = rx.recv_timeout(STDIN_WAIT).map_err(|_| {
        io::Error::other("No input received. Run `tote` in a terminal or see `tote -h`")
    })?;
    let mut s = match first {
        Some(r) => r?,
        None => rx
            .recv()
            .map_err(io::Error::other)?
            .unwrap_or_else(|| Ok(String::new()))?,
    };
    if s.trim().is_empty() {
        return Ok(());
    }
    if !s.ends_with('\n') {
        s.push('\n');
    }
    let _guard = store::lock(&store.inbox_path())?;
    let path = store.new_note_path();
    store::write_atomic(&path, &s)?;
    println!("{}", path.display());
    Ok(())
}

fn cat(store: &Store, query: &str) -> io::Result<()> {
    let terms: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(String::from)
        .collect();
    let note = store
        .notes()?
        .into_iter()
        .filter(|n| n.matches(&terms))
        .max_by_key(|n| n.modified)
        .ok_or_else(|| io::Error::other("No matching notes"))?;
    io::stdout().write_all(store::read(&note.path)?.as_bytes())
}
