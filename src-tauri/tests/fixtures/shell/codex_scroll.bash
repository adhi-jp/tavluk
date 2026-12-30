set -eu
export PATH=/usr/bin:/bin
dir=$(mktemp -d)
trap 'rm -rf -- "$dir"' EXIT
export HOME=$dir PATH=$dir:$PATH HISTFILE=/dev/null TERM=dumb
export TAVLUK_TEST_LOG=$dir/calls TAVLUK_TEST_INIT=$dir/integration TAVLUK_BIN=$dir
export TAVLUK_TEST_CODEX_ALIAS=$2
printf '%s' "$1" > "$TAVLUK_TEST_INIT"
cat > "$dir/codex" <<'CODEX'
#!/bin/bash
if [[ $# == 1 && $1 == --version ]]; then
    printf 'probe\n' >> "$TAVLUK_TEST_LOG"
    printf 'codex-cli %s\n' "${TAVLUK_TEST_VERSION:-0.180.0}"
    exit
fi
printf '<%s>' start "$@" >> "$TAVLUK_TEST_LOG"
printf '\n' >> "$TAVLUK_TEST_LOG"
CODEX
chmod +x "$dir/codex"
run() {
    if ! /usr/bin/script -qefc '/bin/bash --noprofile --norc -i' /dev/null > "$dir/terminal" 2>&1; then
        cat "$dir/terminal" >&2
        exit 1
    fi
}
export TAVLUK_CLAUDE_SCROLL=5 TAVLUK_CODEX_SCROLL=3
run <<'INPUT'
set -eu
. "$TAVLUK_TEST_INIT"
[[ $CLAUDE_CODE_SCROLL_SPEED == 5 && ! ${TAVLUK_CLAUDE_SCROLL+x} ]]
codex resume --last -s read-only
codex -c tui.mouse_scroll_speed=2.0
codex --config tui.mouse_scroll_speed=2.0
codex "prompt"
codex -m model
codex -s workspace-write
codex exec
codex e
codex review
codex queue
codex --remote=host
codex | cat
codex > /dev/null
export TAVLUK_TEST_VERSION=0.180.1
codex
unset TAVLUK_TEST_VERSION
export TAVLUK_MESSAGES=1 TAVLUK_EARLY_MESSAGES=1
codex
exit
INPUT
printf "export CLAUDE_CODE_SCROLL_SPEED=''\nexport TAVLUK_CODEX_SCROLL='3; invalid'\n" > "$dir/.bash_profile"
run <<'INPUT'
set -eu
. "$TAVLUK_TEST_INIT"
[[ ${CLAUDE_CODE_SCROLL_SPEED+x} && ! $CLAUDE_CODE_SCROLL_SPEED ]]
! declare -F codex >/dev/null
codex
exit 0
INPUT
rm "$dir/.bash_profile"
export TAVLUK_CODEX_SCROLL=0 TAVLUK_CLAUDE_SCROLL=0
run <<'INPUT'
set -eu
. "$TAVLUK_TEST_INIT"
[[ ! ${CLAUDE_CODE_SCROLL_SPEED+x} ]]
! declare -F codex >/dev/null
codex
exit 0
INPUT
export TAVLUK_CODEX_PATHS=1
run <<'INPUT'
set -eu
. "$TAVLUK_TEST_INIT"
codex
codex exec
codex --enable tui_workspace
exit
INPUT
unset TAVLUK_CODEX_PATHS
export TAVLUK_CODEX_SCROLL=3
run <<'INPUT'
set -eu
alias "codex=$TAVLUK_TEST_CODEX_ALIAS"
. "$TAVLUK_TEST_INIT"
! declare -F codex >/dev/null
codex
exit 0
INPUT
cat "$TAVLUK_TEST_LOG"
