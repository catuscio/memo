# memo

A notepad you can use directly in your terminal. A single binary that saves notes as plain Markdown files.

```sh
cargo install --path .
memo
memo l
memo buy milk
memo -h
```

Run `memo` to write a new note, `memo l` to list or search notes, or `memo buy milk` to append a timestamped line to the inbox. Use `memo -h` for the full command and keyboard reference.

The note body starts at column zero, without margins, borders, or line numbers, for clean drag-to-copy selection. Long lines are printed in full and wrapped by the terminal. Mouse capture stays disabled.

Notes are stored in `~/Documents/memo`. Set `MEMO_DIR` to use a different directory.
