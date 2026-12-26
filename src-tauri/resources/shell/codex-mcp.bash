agent=$TAVLUK_BIN/tavluk-agent.exe
codex=/proc/$PPID/exe
notice='【Tavluk からの自動の知らせ。ユーザーの発言ではありません】別のタブのエージェントから伝言が届いています。tavluk の read_tab_messages を一度呼んで確認し、返事が要るものには send_tab_message で答えてください。'

# Prints the main conversation that Codex holds open. Fails while that is not certain.
conversation() {
    local sessions fd path line lines= seen=:
    sessions=$(readlink -e "${CODEX_HOME:-$HOME/.codex}/sessions") || return
    for fd in "/proc/$PPID/fd/"*; do
        path=$(readlink "$fd") || return
        [[ $path == "$sessions"/*/rollout-*.jsonl && $seen != *":$path:"* ]] || continue
        seen+=$path:
        # Without its line break the first line is not complete yet.
        IFS= read -r line <"$fd" || return
        lines+=$line$'\n'
    done
    printf %s "$lines" | timeout --foreground -s KILL 10 "$agent" main
}

deliver() {
    local id=$1 thread ok=0 remaining until=$((SECONDS + 60))
    set +m
    trap 'exit' USR1
    until thread=$(conversation); do
        thread=
        remaining=$((until - SECONDS))
        (( remaining > 0 )) || break
        sleep "$((remaining < 5 ? remaining : 5))"
        remaining=$((until - SECONDS))
        (( remaining > 0 )) || break
        timeout --foreground -s KILL "$((remaining < 10 ? remaining : 10))" "$agent" looking "$id" || break
        (( SECONDS < until )) || break
    done
    # A newer wake supersedes a search, but a queue command still owes a result.
    trap '' USR1
    if [[ -n $thread ]] && timeout --foreground -s KILL 10 "$agent" go "$id" "$thread"; then
        # Once attempted, queue may have handed over the turn even if it fails.
        timeout --foreground -s KILL 10 "$codex" queue --thread "$thread" --message "$notice" || :
        ok=1
    fi
    timeout --foreground -s KILL 10 "$agent" woken "$id" "$ok"
}

# Only the MCP process keeps the original stdin and stdout.
exec 3>&1
exec 4< <(exec "$agent" mcp codex-wsl 2>&1 >&3 3>&-)
server=$!
# Codex ends the whole group. Our own end then follows the server's, with the clean-up below.
trap '' TERM
exec 3>&- >/dev/null 2>&1
set -m
while IFS= read -r event; do
    [[ $event =~ ^wake\ ([0-9]+)$ ]] || continue
    for job in $(jobs -pr); do
        kill -USR1 "$job"
    done
    deliver "${BASH_REMATCH[1]}" </dev/null 4<&- &
done <&4
# Each delivery and its foreground timeouts share one process group.
for job in $(jobs -pr); do
    kill -KILL -- "-$job"
done
wait "$server"
status=$?
wait
exit "$status"
