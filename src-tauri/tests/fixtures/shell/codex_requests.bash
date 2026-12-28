set -eu
export PATH=/usr/bin:/bin
dir=$(mktemp -d)
trap 'rm -rf -- "$dir"' EXIT
export HOME=$dir PATH=$dir:$PATH HISTFILE=/dev/null TERM=dumb
export TAVLUK_BIN=$2 TAVLUK_TEST_LOG=$dir/calls TAVLUK_TEST_INIT=$dir/integration
export TAVLUK_TEST_PROMPT=$3
export TAVLUK_TEST_ADDRESS=$4 TAVLUK_TEST_CODEX_ALIAS=$5
export TAVLUK_REQUESTS=$TAVLUK_TEST_ADDRESS,s
unset TAVLUK_AGENT_TEXT TAVLUK_MESSAGES TAVLUK_EARLY_MESSAGES TAVLUK_CODEX_SCROLL TAVLUK_TEST_VERSION
printf '%s' "$1" > "$TAVLUK_TEST_INIT"
cat > "$dir/codex" <<'CODEX'
#!/bin/bash
if [[ $# == 1 && $1 == --version ]]; then
    printf 'probe\n' >> "$TAVLUK_TEST_LOG"
    printf 'codex-cli %s\n' "${TAVLUK_TEST_VERSION:-0.180.0}"
    exit
fi
{
    printf 'start\0'
    if (($#)); then printf '%s\0' "$@"; fi
    printf '\n'
} >> "$TAVLUK_TEST_LOG"
CODEX
chmod +x "$dir/codex"
run() {
    if ! /usr/bin/script -qefc '/bin/bash --noprofile --norc -i' /dev/null > "$dir/terminal" 2>&1; then
        cat "$dir/terminal" >&2
        exit 1
    fi
}
run <<'INPUT'
set -eu
. "$TAVLUK_TEST_INIT"
shopt -s nocasematch
for flags in s r q sr sq rq srq Q; do
    export TAVLUK_REQUESTS=$TAVLUK_TEST_ADDRESS,$flags
    codex --profile test-profile-37
done
export TAVLUK_REQUESTS=$TAVLUK_TEST_ADDRESS,q
codex resume --last
codex resume 01234567-89ab-4def-8123-456789abcdef
codex -i a.png,b.png "$TAVLUK_TEST_PROMPT"
codex -c 'hooks.UserPromptSubmit=[]'
codex --config 'mcp_servers.tavluk_requests.command="other"'
codex -- --no-daemon
codex --no-daemon
codex --remote=host
codex queue
codex remote-control
codex exec
codex e
codex review
codex --unknown
codex | cat
codex >/dev/null
codex &
wait
run() { codex; }
run
export TAVLUK_TEST_VERSION=0.180.1
codex
unset TAVLUK_TEST_VERSION
export TAVLUK_BIN=$HOME TAVLUK_MESSAGES=1 TAVLUK_EARLY_MESSAGES=1 TAVLUK_CODEX_SCROLL=3
codex
codex -c 'mcp_servers.tavluk_requests.command="other"'
exit 0
INPUT
/bin/bash --noprofile --norc -c '. "$TAVLUK_TEST_INIT"; codex'
run <<'INPUT'
set -eu
alias "codex=$TAVLUK_TEST_CODEX_ALIAS"
. "$TAVLUK_TEST_INIT"
! declare -F codex >/dev/null
codex
exit 0
INPUT
cat "$TAVLUK_TEST_LOG"
