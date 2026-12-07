set -eu

fail() {
    printf 'memo: %s\n' "$*" >&2
    exit 1
}

for tool in curl tar uname mktemp; do
    command -v "$tool" >/dev/null 2>&1 || fail "Required command not found: $tool"
done

case "$(uname -s)" in
    Darwin) platform=apple-darwin ;;
    Linux) platform=unknown-linux-musl ;;
    *) fail 'This installer supports macOS and Linux. See the README for source installation.' ;;
esac
case "$(uname -m)" in
    arm64|aarch64) arch=aarch64 ;;
    x86_64|amd64) arch=x86_64 ;;
    *) fail "Unsupported CPU architecture: $(uname -m)" ;;
esac

repo=https://github.com/catuscio/memo
version=${MEMO_VERSION:-}
if [ -z "$version" ]; then
    release_url=$(curl --proto '=https' --tlsv1.2 -fsSL -o /dev/null -w '%{url_effective}' "$repo/releases/latest") || fail 'Could not find the latest release.'
    version=${release_url##*/}
fi
case "$version" in
    v[0-9]*) ;;
    *) fail 'Invalid release version. Expected a tag such as v0.1.0.' ;;
esac
case "$version" in
    *[!A-Za-z0-9._-]*) fail 'Invalid characters in release version.' ;;
esac

: "${HOME:?HOME must be set}"
install_dir=${MEMO_INSTALL_DIR:-"$HOME/.local/bin"}
asset="memo-$arch-$platform.tar.gz"
url="$repo/releases/download/$version/$asset"
work_dir=$(mktemp -d)
install_tmp=
trap 'rm -rf "$work_dir"; if [ -n "$install_tmp" ]; then rm -f "$install_tmp"; fi' EXIT
trap 'exit 1' HUP INT TERM

printf 'Downloading memo %s for %s...\n' "$version" "$arch-$platform"
curl --proto '=https' --tlsv1.2 -fsSL "$url" -o "$work_dir/$asset" || fail "Download failed: $url"
curl --proto '=https' --tlsv1.2 -fsSL "$url.sha256" -o "$work_dir/$asset.sha256" || fail 'Could not download the checksum.'
(
    cd "$work_dir"
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 -c "$asset.sha256"
    elif command -v sha256sum >/dev/null 2>&1; then
        sha256sum -c "$asset.sha256"
    else
        fail 'Install shasum or sha256sum to verify the download.'
    fi
) || fail 'Checksum verification failed; nothing was installed.'

tar -xzf "$work_dir/$asset" -C "$work_dir" memo
[ -f "$work_dir/memo" ] && [ ! -L "$work_dir/memo" ] || fail 'The archive does not contain a regular memo executable.'
mkdir -p "$install_dir"
[ ! -d "$install_dir/memo" ] || fail "$install_dir/memo is a directory."
install_tmp=$(mktemp "$install_dir/.memo.XXXXXX")
cp "$work_dir/memo" "$install_tmp"
chmod 755 "$install_tmp"
mv -f "$install_tmp" "$install_dir/memo"
install_tmp=
printf '\nInstalled memo %s to %s/memo\n' "$version" "$install_dir"

case ":${PATH:-}:" in
    *":$install_dir:"*) printf 'Run: memo\n' ;;
    *)
        if [ "$install_dir" = "$HOME/.local/bin" ]; then
            path_line='export PATH="$HOME/.local/bin:$PATH"'
            case "${SHELL:-}" in
                */zsh) profiles="${ZDOTDIR:-$HOME}/.zshrc" ;;
                */bash) profiles="$HOME/.bashrc
$HOME/.bash_profile" ;;
                */sh|*/dash|*/ksh) profiles="$HOME/.profile" ;;
                *) profiles= ;;
            esac
            printf '%s\n' "$profiles" | while IFS= read -r profile; do
                [ -n "$profile" ] || continue
                mkdir -p "$(dirname "$profile")"
                if ! [ -f "$profile" ] || ! grep -Fqx "$path_line" "$profile"; then
                    printf '\n%s\n' "$path_line" >> "$profile"
                    printf 'Added memo to PATH in %s\n' "$profile"
                fi
            done
        fi
        printf 'Open a new terminal to use memo, or run it now: %s/memo\n' "$install_dir"
        ;;
esac
existing=$(command -v memo || true)
if [ -n "$existing" ] && [ "$existing" != "$install_dir/memo" ]; then
    printf 'Another memo is currently on PATH: %s\n' "$existing"
    printf 'Use %s/memo to run this installation.\n' "$install_dir"
fi
