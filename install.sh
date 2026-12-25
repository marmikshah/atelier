#!/bin/sh
# Install atelier from a GitHub Release and connect it to your coding agents.
#
#   curl -fsSL https://github.com/marmikshah/atelier/releases/latest/download/install.sh | sh
#
# On Ubuntu Desktop, which has wget but not curl:
#
#   wget -qO- https://github.com/marmikshah/atelier/releases/latest/download/install.sh | sh
#
# Downloads the binary for this machine, checks it against the release's
# SHA256SUMS, puts it in ~/.local/bin, adds that to PATH in your shell profile
# if it is missing, and runs `atelier connect --if-missing` to add missing
# registrations and refresh skills. Run it again to update.
# `atelier uninstall` removes everything it set up.
#
# Environment:
#   ATELIER_VERSION         release to install, such as v0.2.0 (default: latest)
#   ATELIER_INSTALL_DIR     directory for the binary (default: ~/.local/bin)
#   ATELIER_NO_MODIFY_PATH  set to 1 to leave shell profiles alone
#   ATELIER_NO_CONNECT      set to 1 to skip `atelier connect`
#   ATELIER_DOWNLOAD_URL    base URL that holds the release files, for mirrors
#                           and tests
set -eu

repo=marmikshah/atelier
# Ends the line added to a shell profile; `atelier uninstall` removes lines
# that end with it, and the fish snippet file named below.
marker='# added by the atelier installer'

say() {
  printf '%s\n' "$*"
}

fail() {
  printf 'atelier install: %s\n' "$*" >&2
  exit 1
}

download() {
  if [ -n "${ATELIER_DOWNLOAD_URL:-}" ]; then
    if command -v curl >/dev/null 2>&1; then
      curl --proto '=https,http,file' --tlsv1.2 -fsSL -o "$2" "$1" || fail "could not download $1"
    elif command -v wget >/dev/null 2>&1; then
      wget -q -O "$2" "$1" || fail "could not download $1"
    else
      fail "curl or wget is needed to download atelier"
    fi
  elif command -v curl >/dev/null 2>&1; then
    curl --proto '=https' --tlsv1.2 --retry 3 --connect-timeout 15 -fsSL -o "$2" "$1" ||
      fail "could not download $1"
  elif command -v wget >/dev/null 2>&1; then
    wget --https-only --timeout=15 --tries=3 -q -O "$2" "$1" || fail "could not download $1"
  else
    fail "curl or wget is needed to download atelier"
  fi
}

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{ print $1 }'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{ print $1 }'
  else
    fail "sha256sum or shasum is needed to check the download"
  fi
}

# Show a path under the home directory as ~/...
tilde() {
  case $1 in
    "$HOME"/*) printf '~%s\n' "${1#"$HOME"}" ;;
    *) printf '%s\n' "$1" ;;
  esac
}

# Add $1 to PATH for future shells, through the profile the user's shell
# reads. The line checks PATH first, so nested shells do not repeat it.
add_to_path() {
  dir=$1
  newline='
'
  case $dir in
    *\"* | *\`* | *\$* | *:* | *\\* | *"$newline"*)
      fail "ATELIER_INSTALL_DIR contains shell metacharacters; set ATELIER_NO_MODIFY_PATH=1 and add it to PATH yourself"
      ;;
  esac
  # $HOME stays literal, for the profile's shell to expand.
  case $dir in
    "$HOME"/*) entry="\$HOME${dir#"$HOME"}" ;;
    *) entry=$dir ;;
  esac
  case ${SHELL:-} in
    */fish)
      profile=$HOME/.config/fish/conf.d/atelier.fish
      line="fish_add_path --path \"$entry\" $marker"
      ;;
    */zsh)
      profile=${ZDOTDIR:-$HOME}/.zshrc
      ;;
    */bash)
      profile=$HOME/.bashrc
      # macOS terminals start login shells, which read the first of these that
      # exists; creating ~/.bash_profile would hide an existing ~/.profile.
      if [ "$(uname -s)" = Darwin ]; then
        profile=$HOME/.bash_profile
        for login in .bash_profile .bash_login .profile; do
          if [ -f "$HOME/$login" ]; then
            profile=$HOME/$login
            break
          fi
        done
      fi
      ;;
    *)
      profile=$HOME/.profile
      ;;
  esac
  case ${SHELL:-} in
    */fish) ;;
    *) line="case \":\$PATH:\" in *\":$entry:\"*) ;; *) export PATH=\"$entry:\$PATH\" ;; esac $marker" ;;
  esac
  if ! grep -qsF "$marker" "$profile"; then
    mkdir -p "$(dirname "$profile")"
    if [ -s "$profile" ]; then printf '\n' >> "$profile"; fi
    printf '%s\n' "$line" >> "$profile"
    say ""
    say "Added $(tilde "$dir") to PATH in $(tilde "$profile")."
    say "Open a new terminal to use the atelier command; your agents can use it already."
  else
    say ""
    say "Note: $(tilde "$profile") already has an atelier PATH entry; update it if you changed ATELIER_INSTALL_DIR."
  fi
}

target() {
  case $(uname -s) in
    Darwin) os=apple-darwin ;;
    Linux) os=unknown-linux-musl ;;
    MINGW* | MSYS* | CYGWIN* | Windows_NT)
      fail "native Windows is not supported yet; run this installer inside WSL2 (Ubuntu) or use the Docker image"
      ;;
    *) fail "there is no prebuilt atelier for $(uname -s); see https://github.com/$repo#build-from-source" ;;
  esac
  arch=$(uname -m)
  # A shell running under Rosetta reports x86_64 on Apple silicon.
  if [ "$os" = apple-darwin ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then
    arch=arm64
  fi
  case $arch in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) fail "there is no prebuilt atelier for $arch; see https://github.com/$repo#build-from-source" ;;
  esac
  printf '%s-%s\n' "$arch" "$os"
}

main() {
  [ -n "${HOME:-}" ] || fail "HOME is not set"
  asset="atelier-$(target).tar.gz"
  version=${ATELIER_VERSION:-latest}
  if [ "$version" != latest ]; then
    case $version in
      [0-9]*) version="v$version" ;;
    esac
    case $version in
      *[!v0-9A-Za-z._-]* | "") fail "invalid ATELIER_VERSION: $version" ;;
    esac
  fi
  if [ -n "${ATELIER_DOWNLOAD_URL:-}" ]; then
    base=${ATELIER_DOWNLOAD_URL%/}
  elif [ "$version" = latest ]; then
    base=https://github.com/$repo/releases/latest/download
  else
    base=https://github.com/$repo/releases/download/$version
  fi
  dir=${ATELIER_INSTALL_DIR:-$HOME/.local/bin}

  tmp=$(mktemp -d)
  staged=
  trap 'rm -rf "$tmp"; if [ -n "$staged" ]; then rm -f "$staged"; fi' EXIT
  trap 'exit 1' HUP INT TERM

  say "Downloading $asset ($version)"
  download "$base/$asset" "$tmp/$asset"
  download "$base/SHA256SUMS" "$tmp/SHA256SUMS"
  expected=$(awk -v file="$asset" '$2 == file || $2 == "*" file { print $1 }' "$tmp/SHA256SUMS")
  [ -n "$expected" ] || fail "SHA256SUMS does not list $asset"
  [ "$(sha256 "$tmp/$asset")" = "$expected" ] || fail "$asset does not match its checksum"
  tar -xzf "$tmp/$asset" -C "$tmp" atelier

  mkdir -p "$dir"
  [ ! -d "$dir/atelier" ] || fail "$dir/atelier is a directory"
  # Test the new binary on the destination filesystem before replacing a working installation.
  staged=$(mktemp "$dir/.atelier.XXXXXXXX")
  cp "$tmp/atelier" "$staged"
  chmod 755 "$staged"
  installed_version=$("$staged" --version) || fail "the downloaded atelier could not run on this machine"
  mv -f "$staged" "$dir/atelier"
  staged=
  shown=$(tilde "$dir")
  say "Installed $installed_version in $shown"

  if [ "${ATELIER_NO_CONNECT:-}" != 1 ]; then
    # Older releases only support replacing registrations. Never fall back to that.
    if "$dir/atelier" connect --help 2>/dev/null | grep -q -- '--if-missing'; then
      "$dir/atelier" connect --if-missing ||
        fail "atelier is installed, but connecting it failed; fix the error above and run: $dir/atelier connect --if-missing"
    else
      say "Skipped agent setup. This version's 'atelier connect' may replace existing registrations."
    fi
  fi

  case ":$PATH:" in
    *":$dir:"*)
      found=$(command -v atelier || true)
      if [ -n "$found" ] && [ "$found" != "$dir/atelier" ]; then
        say ""
        say "Note: another atelier at $found comes first on your PATH. Remove it"
        say "(for a cargo install: cargo uninstall atelier) so that $shown/atelier runs."
      fi
      ;;
    *)
      if [ "${ATELIER_NO_MODIFY_PATH:-}" = 1 ]; then
        say ""
        say "$shown is not on your PATH; your agents can start atelier without it."
        say "To run the atelier command yourself, add $shown to PATH."
      else
        add_to_path "$dir"
      fi
      ;;
  esac
}

# Everything runs from here, so a download cut short runs nothing.
main "$@"
