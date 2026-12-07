# memo

A notepad you can use directly in your terminal. A single binary that saves notes as plain Markdown files.

```sh
cargo install --path .
memo
memo new
memo pick shopping
memo l
memo buy milk
memo -h
```

Run `memo` to choose a note. Type to search, use Up/Down to select, and press Enter to open it. The highlighted note has a `>` marker and a preview; press Tab to hide or show the preview. Use `memo pick shopping` to start with a search, `memo new` to write a new note, or `memo buy milk` to append a timestamped line to the inbox.

Use Space to mark notes when the search is empty, or Ctrl+Space / Insert while searching. Ctrl+A marks all current results. Marks remain across searches. Ctrl+C copies marked notes with Markdown separators; Ctrl+D asks before moving them to trash. With no marks, these actions apply to the highlighted note. Esc clears the search, then marks, then exits.

Press Ctrl+R in the list to refresh notes from disk. Use `memo -h` for the full command and keyboard reference.

The note body starts at column zero, without margins, borders, or line numbers, for clean drag-to-copy selection. Long lines are printed in full and wrapped by the terminal. Mouse capture stays disabled.

Notes are stored in `~/Documents/memo`. Set `MEMO_DIR` to use a different directory.

Requires Rust 1.89 or newer. Saves use unique temporary files and a folder lock to coordinate memo processes. If a note changes on disk while you edit it, your changes are saved to a conflict copy. External applications do not participate in the folder lock.
