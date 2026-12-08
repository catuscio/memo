# tote

**Terminal + note. Your thoughts, to go.**

A tiny terminal notepad for passing thoughts worth keeping. One Rust binary. Notes in plain Markdown.

## Installation

### One-command install (macOS and Linux)

```sh
curl -fsSL https://raw.githubusercontent.com/catuscio/tote/main/install.sh | sh
```

No Rust, Cargo, Git, or compiler is required. The installer detects your OS and CPU, downloads the latest prebuilt executable, verifies its SHA-256 checksum, and installs it in `~/.local/bin`. Apple Silicon and Intel Macs, plus ARM64 and x86-64 Linux, are supported.

Run `tote` to choose a note or `tote new` to create one. If `~/.local/bin` was missing from `PATH`, the installer adds it to your zsh, bash, or POSIX shell startup file. Open a new terminal to pick up the change, or run `~/.local/bin/tote` immediately. Other shells may need a manual PATH change.

To update, run `tote update`, or run the same installation command again. tote also tells you when a new release is out (see [Updates](#updates)). To uninstall this installation:

```sh
rm "$HOME/.local/bin/tote"
```

Your saved notes remain in their storage directory. If you previously installed another `tote` executable, the installer reports its path so you can check which copy you are running. If you installed tote under its earlier name, `memo`, remove the old copy with `rm "$HOME/.local/bin/memo"`.

For a custom installation directory or a specific release, download the script and run it with optional settings:

```sh
curl -fsSL https://raw.githubusercontent.com/catuscio/tote/main/install.sh -o install-tote.sh
TOTE_INSTALL_DIR="$HOME/bin" TOTE_VERSION=v0.2.0 sh install-tote.sh
```

Add a custom installation directory to your `PATH` yourself.

### Build from source

#### 1. Install Rust and build tools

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

#### 2. Install tote

Install directly from this repository:

```sh
cargo install --git https://github.com/catuscio/tote.git --branch main --locked
```

Or clone the repository and install from the checkout:

```sh
git clone https://github.com/catuscio/tote.git
cd tote
cargo install --path . --locked
```

Cargo builds an optimized binary and normally installs it in `~/.cargo/bin` (`%USERPROFILE%\.cargo\bin` on Windows). The installation directory can differ if you customized Cargo's settings. See the [Cargo installation reference](https://doc.rust-lang.org/cargo/commands/cargo-install.html).

#### 3. Check the installation

On macOS or Linux:

```sh
tote -h
tote
```

In PowerShell, set the notes directory for the current session before launching tote:

```powershell
$env:TOTE_DIR = Join-Path $env:USERPROFILE 'Documents\tote'
tote -h
tote
```

Add the `TOTE_DIR` assignment to your PowerShell profile if you want to reuse it in new sessions.

`tote -h` prints the command and keyboard reference. `tote` opens the note picker in an interactive terminal. If there are no notes yet, press Ctrl+N to create one, or run `tote new`.

If you see `tote: command not found`, reopen your terminal or add Cargo's binary directory to your `PATH`. In a default macOS or Linux installation, you can load it for the current shell with:

```sh
. "$HOME/.cargo/env"
```

In PowerShell, a default installation can also be launched directly with:

```powershell
$env:TOTE_DIR = Join-Path $env:USERPROFILE 'Documents\tote'
& "$env:USERPROFILE\.cargo\bin\tote.exe" -h
```

#### Update or uninstall a Cargo installation

`tote update` updates a Cargo installation when a new release is out. To install the latest code from `main` yourself, including changes that keep the same package version:

```sh
cargo install --git https://github.com/catuscio/tote.git --branch main --locked --force
```

If you installed from a local checkout, update and reinstall there:

```sh
git pull --ff-only
cargo install --path . --locked --force
```

To remove the executable:

```sh
cargo uninstall tote
```

Your saved notes remain in their storage directory.

## Usage

```sh
tote
tote new
tote pick shopping
tote l
tote buy milk
tote -h
```

Run `tote` to choose a note. Type to search, use Up/Down to highlight a note, and press Enter to open it. The highlighted note has a `>` marker and a preview; press Tab to hide or show the preview. Use `tote pick shopping` to start with a search, `tote new` to write a new note, or `tote buy milk` to append a timestamped line to the inbox.

Use Space to mark notes when the search is empty, or Ctrl+Space / Insert while searching. Ctrl+A marks all current results. Marks remain across searches. Ctrl+C copies marked notes with Markdown separators; Ctrl+D asks before moving them to trash. With no marks, these actions apply to the highlighted note. Esc clears the search, then marks, then exits.

Press Ctrl+R in the list to refresh notes from disk. Use `tote -h` for the full command and keyboard reference.

### macOS keyboard shortcuts

Inside tote's interactive list and editor, Ctrl+C is handled as a copy shortcut. The application uses terminal raw mode, so Ctrl+C does not send the usual interrupt signal there. Ctrl+Q saves and quits the editor, or quits from the list. Ctrl+Y is an alternative copy shortcut in both views.

Cmd+C uses your terminal's own text selection. To copy text selected with tote's keyboard shortcuts, use Ctrl+C or Ctrl+Y. The note body starts at column zero without margins, borders, or line numbers. Long lines are wrapped by the terminal, and mouse capture stays disabled for drag-to-copy selection.

Outside the interactive interface, such as during an installation or a piped command, Ctrl+C keeps its normal interrupt behavior.

## Updates

Run `tote update` to install the latest release. It replaces the copy you are running the same way it was installed: with the installer for an installer copy, or with `cargo install` for a Cargo copy. It does nothing when you are already up to date; `tote update --force` reinstalls anyway. On Windows, it prints the update command instead, because a running executable cannot replace itself.

Once a day, tote checks GitHub in the background for a newer release while the list or editor is open. It never waits on the network. When a newer release exists, tote prints the new version and suggests `tote update` after you quit the list or editor, and at the end of `tote -h`. Commands meant for scripts, such as `tote cat`, `tote path`, piped input, and inbox appends, never print the notice.

The check uses `curl` and stores its result in `~/.cache/tote/latest-version` (`$XDG_CACHE_HOME/tote` when set). To turn it off, set `TOTE_NO_UPDATE_CHECK=1`.

## Storage

Notes are stored in `~/Documents/tote`. Notes saved by the earlier `memo` release in `~/Documents/memo` are moved there on first run. Set `TOTE_DIR` to use a different directory. For example, on macOS or Linux:

```sh
TOTE_DIR="$HOME/notes" tote
```

Saves use unique temporary files and a folder lock to coordinate tote processes. If a note changes on disk while you edit it, your changes are saved to a conflict copy. External applications do not participate in the folder lock.

## License

[MIT](LICENSE). Copyright (c) 2026 catuscio.
