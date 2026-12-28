set -eu
export PATH=/usr/bin:/bin
dir=$(mktemp -d)
trap 'rm -rf -- "$dir"' EXIT
export HOME=$dir PATH=$dir:$PATH HISTFILE=/dev/null TERM=dumb
export TAVLUK_BIN=$dir TAVLUK_TEST_LOG=$dir/calls TAVLUK_TEST_INIT=$dir/integration
export TAVLUK_MESSAGES=1 TAVLUK_EARLY_MESSAGES=1
printf '%s' "$1" > "$TAVLUK_TEST_INIT"
cat > "$dir/codex" <<'CODEX'
#!/bin/bash
if [[ $# == 1 && $1 == --version ]]; then
    printf 'probe\n' >> "$TAVLUK_TEST_LOG"
    ! IFS= read -r -t .1 input || exit 1
    case ${TAVLUK_TEST_VERSION-} in
        old) printf 'codex-cli 0.180.1\n' ;;
        extra) printf 'codex-cli 0.180.0\n\n' ;;
        fail) printf 'codex-cli 0.180.0\n'; exit 1 ;;
        hang) exec /usr/bin/sleep 10 ;;
        *) printf 'codex-cli 0.180.0\n' ;;
    esac
    exit
fi
{
    printf 'start\0'
    if (($#)); then printf '%s\0' "$@"; fi
    printf '\n'
} >> "$TAVLUK_TEST_LOG"
exit "${TAVLUK_TEST_STATUS:-0}"
CODEX
chmod +x "$dir/codex"
if ! /usr/bin/script -qefc '/bin/bash --noprofile --norc -i' /dev/null > "$dir/terminal" 2>&1 <<'INPUT'
. "$TAVLUK_TEST_INIT"
set -eu
shopt -s nocasematch
codex
codex resume --last -s read-only -c history.persistence=none -c "mcp_servers.other={command='probe'}" --profile probe
codex -c 'hooks.PostToolUse=[]'
codex --config 'hooks.PostToolUse=[]'
codex -c 'mcp_servers.tavluk.command="other"'
codex --unknown
codex Queue
codex exec
codex e
codex review
codex queue
codex remote-control
codex --remote=host
codex --no-daemon
codex | cat
codex >/dev/null
codex &
wait
run() { codex; }
run
printf 'codex\n' > "$HOME/call"
. "$HOME/call"
export TAVLUK_EARLY_MESSAGES=true
codex
export TAVLUK_EARLY_MESSAGES=1
unset TAVLUK_MESSAGES
codex
export TAVLUK_MESSAGES=1
export TAVLUK_TEST_VERSION=old
codex
export TAVLUK_TEST_VERSION=extra
codex
export TAVLUK_TEST_VERSION=fail
codex
export TAVLUK_TEST_VERSION=hang
codex
unset TAVLUK_TEST_VERSION
set +e
export TAVLUK_TEST_STATUS=37
codex
printf 'status=%s\n' "$?" >> "$TAVLUK_TEST_LOG"
exit 0
INPUT
then
    cat "$dir/terminal" >&2
    exit 1
fi
/bin/bash --noprofile --norc -c '. "$TAVLUK_TEST_INIT"; codex'
cat "$TAVLUK_TEST_LOG"
