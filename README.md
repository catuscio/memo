# memo

A notepad for your terminal. A single binary that saves notes as plain Markdown files.

## Installation

### 1. Install Rust and build tools

You need Rust 1.89 or newer, Cargo, Git, and a C/C++ linker. Cargo is included with Rust.

On macOS, install Apple's command line developer tools if they are not already available:

```sh
xcode-select --install
```

On Debian or Ubuntu, install the build tools and Git if needed:

```sh
sudo apt update
sudo apt install build-essential git curl
```

On macOS or Linux, install Rust using the [official rustup installer](https://rustup.rs/):

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"
```

If you already installed Rust with rustup, update it instead:

```sh
rustup update stable
```

On Windows, install Git and follow the [Rust installation instructions](https://rustup.rs/), including the Visual Studio C++ build tools when prompted. Reopen your terminal after installation. The Cargo and Git commands below also work in PowerShell.

Check that the tools are available:

```sh
rustc --version
cargo --version
git --version
```

### 2. Install memo

Install directly from this repository:

```sh
cargo install --git https://github.com/catuscio/memo.git --branch main --locked
```

Or clone the repository and install from the checkout:

```sh
git clone https://github.com/catuscio/memo.git
cd memo
cargo install --path . --locked
```

Cargo builds an optimized binary and normally installs it in `~/.cargo/bin` (`%USERPROFILE%\.cargo\bin` on Windows). The installation directory can differ if you customized Cargo's settings. See the [Cargo installation reference](https://doc.rust-lang.org/cargo/commands/cargo-install.html).

### 3. Check the installation

On macOS or Linux:

```sh
memo -h
memo
```

In PowerShell, set the notes directory for the current session before launching memo:

```powershell
$env:MEMO_DIR = Join-Path $env:USERPROFILE 'Documents\memo'
memo -h
memo
```

Add the `MEMO_DIR` assignment to your PowerShell profile if you want to reuse it in new sessions.

`memo -h` prints the command and keyboard reference. `memo` opens the note picker in an interactive terminal. If there are no notes yet, press Ctrl+N to create one, or run `memo new`.

If you see `memo: command not found`, reopen your terminal or add Cargo's binary directory to your `PATH`. In a default macOS or Linux installation, you can load it for the current shell with:

```sh
. "$HOME/.cargo/env"
```

In PowerShell, a default installation can also be launched directly with:

```powershell
$env:MEMO_DIR = Join-Path $env:USERPROFILE 'Documents\memo'
& "$env:USERPROFILE\.cargo\bin\memo.exe" -h
```

### Update or uninstall

To install the latest code from `main`, including changes that keep the same package version:

```sh
cargo install --git https://github.com/catuscio/memo.git --branch main --locked --force
```

If you installed from a local checkout, update and reinstall there:

```sh
git pull --ff-only
cargo install --path . --locked --force
```

To remove the executable:

```sh
cargo uninstall memo
```

Your saved notes remain in their storage directory.

## Usage

```sh
memo
memo new
memo pick shopping
memo l
memo buy milk
memo -h
```

Run `memo` to choose a note. Type to search, use Up/Down to highlight a note, and press Enter to open it. The highlighted note has a `>` marker and a preview; press Tab to hide or show the preview. Use `memo pick shopping` to start with a search, `memo new` to write a new note, or `memo buy milk` to append a timestamped line to the inbox.

Use Space to mark notes when the search is empty, or Ctrl+Space / Insert while searching. Ctrl+A marks all current results. Marks remain across searches. Ctrl+C copies marked notes with Markdown separators; Ctrl+D asks before moving them to trash. With no marks, these actions apply to the highlighted note. Esc clears the search, then marks, then exits.

Press Ctrl+R in the list to refresh notes from disk. Use `memo -h` for the full command and keyboard reference.

### macOS keyboard shortcuts

Inside memo's interactive list and editor, Ctrl+C is handled as a copy shortcut. The application uses terminal raw mode, so Ctrl+C does not send the usual interrupt signal there. Ctrl+Q saves and quits the editor, or quits from the list. Ctrl+Y is an alternative copy shortcut in both views.

Cmd+C uses your terminal's own text selection. To copy text selected with memo's keyboard shortcuts, use Ctrl+C or Ctrl+Y. The note body starts at column zero without margins, borders, or line numbers. Long lines are wrapped by the terminal, and mouse capture stays disabled for drag-to-copy selection.

Outside the interactive interface, such as during an installation or a piped command, Ctrl+C keeps its normal interrupt behavior.

## Storage

Notes are stored in `~/Documents/memo`. Set `MEMO_DIR` to use a different directory. For example, on macOS or Linux:

```sh
MEMO_DIR="$HOME/notes" memo
```

Saves use unique temporary files and a folder lock to coordinate memo processes. If a note changes on disk while you edit it, your changes are saved to a conflict copy. External applications do not participate in the folder lock.
