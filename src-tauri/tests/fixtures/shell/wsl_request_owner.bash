set -eu
export PATH=/usr/bin:/bin
dir=$(mktemp -d)
trap 'rm -rf -- "$dir"' EXIT
export TAVLUK_BIN=$dir TAVLUK_TEST_PTY=$dir/pty.bash
printf '%s' "$1" > "$dir/requests.bash"
mkdir -p "$dir/claude/versions"
cp /bin/bash "$dir/claude/versions/2.1.3"
cp /bin/bash "$dir/codex"
cp /bin/bash "$dir/node"

cat > "$dir/tavluk-agent.exe" <<'AGENT'
#!/bin/bash
printf '%s\n' "$@"
if [[ $1 == hook-wsl ]]; then
    IFS= read -r line
    printf '%s\n' "$line"
fi
AGENT
chmod +x "$dir/tavluk-agent.exe"
printf '%s\n' 'hook_input' > "$dir/input"

cat > "$TAVLUK_TEST_PTY" <<'PTY'
set -eu
set -m
export TAVLUK_WSL_SHELL=$BASHPID
dir=$TAVLUK_BIN
claude=$dir/claude/versions/2.1.3
bridge='/bin/bash "$TAVLUK_BIN/requests.bash" "$@"; exit $?'
launch_codex='"$TAVLUK_BIN/codex" -c "$@"; exit $?'

"$claude" -c '
    bash "$TAVLUK_BIN/requests.bash" requests claude
    bash "$TAVLUK_BIN/requests.bash" settings-session
    exit $?
' test < "$dir/input" > "$dir/output"
mapfile -t lines < "$dir/output"
[[ ${#lines[@]} == 7 && ${lines[0]} == requests-wsl && ${lines[1]} == claude ]]
owner=${lines[2]}
[[ $owner =~ ^[a-f0-9-]+:pid:\[[0-9]+\]:[0-9]+:[0-9]+$ ]]
[[ ${lines[3]} == hook-wsl && ${lines[4]} == settings-session &&
   ${lines[5]} == "$owner" && ${lines[6]} == hook_input ]]

"$dir/codex" -c "$bridge" test requests codex > "$dir/output"
mapfile -t lines < "$dir/output"
[[ ${#lines[@]} == 3 && ${lines[0]} == requests-wsl && ${lines[1]} == codex ]]
"$dir/node" -c "$launch_codex" test "$bridge" test requests codex > "$dir/output"
mapfile -t lines < "$dir/output"
[[ ${#lines[@]} == 3 && ${lines[0]} == requests-wsl && ${lines[1]} == codex ]]

if "$claude" -c "$launch_codex" test "$bridge" test requests codex > "$dir/output"; then
    exit 1
fi
[[ ! -s $dir/output ]]
if /bin/bash -c "$launch_codex" test "$bridge" test requests codex > "$dir/output"; then
    exit 1
fi
[[ ! -s $dir/output ]]
/bin/bash -c '"$TAVLUK_BIN/claude/versions/2.1.3" -c "$@"; exit $?' \
    test "$bridge" test settings-session < "$dir/input" > "$dir/output"
[[ ! -s $dir/output ]]

"$dir/codex" -c "$bridge" test requests codex > "$dir/output" &
if wait "$!"; then
    exit 1
fi
[[ ! -s $dir/output ]]
PTY

SHELL=/bin/bash script --quiet --return --command '/bin/bash "$TAVLUK_TEST_PTY"' /dev/null </dev/null
