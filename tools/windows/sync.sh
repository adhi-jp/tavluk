#!/bin/sh
# Copy this checkout to the Windows build mirror, %LOCALAPPDATA%\tavluk-mirror.
#
# This checkout is the source of truth. The mirror is disposable: every sync overwrites it and
# deletes files that do not exist here, except dependencies and build outputs.
set -eu
src=$(CDPATH= cd -P -- "$(dirname -- "$0")/../.." && pwd -P)
marker=.tavluk-build-mirror
fail() { echo "$*" >&2; exit 1; }
{
  IFS= read -r missing_local_app_data
  IFS= read -r unmarked_mirror
} < "$src/tools/i18n/sync.en.txt"

# /u prints UTF-16, so a user name outside the console code page survives.
local_app_data=$(/mnt/c/Windows/System32/cmd.exe /u /d /c 'echo %LOCALAPPDATA%' 2>/dev/null | iconv -f UTF-16LE -t UTF-8 | tr -d '\r')
case $local_app_data in [A-Za-z]:\\*) ;; *) fail "$missing_local_app_data" ;; esac
mirror=$(wslpath -u "$local_app_data")/${TAVLUK_MIRROR:-tavluk-mirror}

mkdir -p "$mirror"
if [ ! -f "$mirror/$marker" ]; then
  [ -z "$(find "$mirror" -mindepth 1 -print -quit)" ] || fail "$(printf "$unmarked_mirror" "$mirror" "$marker")"
  : > "$mirror/$marker"
fi
rsync -a --delete --exclude "/$marker" --exclude /.git --exclude /node_modules --exclude /dist \
  --exclude /src-tauri/target --exclude /src-tauri/gen --exclude /docs \
  --exclude '/src-tauri/resources/conpty/*.dll' --exclude '/src-tauri/resources/conpty/*.exe' \
  --exclude '.env*' --exclude /.claude --exclude /.codex --exclude /.agents "$src/" "$mirror/"
echo "$mirror"
