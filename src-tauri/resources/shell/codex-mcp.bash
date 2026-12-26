agent=$TAVLUK_BIN/tavluk-agent.exe
parent=$PPID
codex=/proc/$parent/exe
notice='【Tavluk からの自動の知らせ。ユーザーの発言ではありません】別のタブのエージェントから伝言が届いています。tavluk の read_tab_messages を一度呼んで確認し、返事が要るものには send_tab_message で答えてください。'

parent_id() {
    local boot namespace stat
    local -a fields
    IFS= read -r boot </proc/sys/kernel/random/boot_id || return 1
    namespace=$(readlink "/proc/$parent/ns/pid") || return 1
    stat=$(<"/proc/$parent/stat") || return 1
    # The command name can contain spaces, newlines and closing parentheses.
    # After its last ')' the twentieth field is the start time.
    read -ra fields <<<"${stat##*) }" || return 1
    [[ ${fields[19]-} =~ ^[0-9]+$ && ${fields[0]} != [ZXx] ]] || return 1
    printf '%s:%s:%s:%s' "$boot" "$namespace" "$parent" "${fields[19]}"
}

parent_alive() {
    [[ ${origin[0]-} && -x $codex && $(parent_id) == "${origin[0]}" ]]
}

read_rollout_line() {
    local fd=$1 path=$2
    # Open the regular file by name in case Codex has reused the descriptor.
    [[ -f $path && $fd -ef $path ]] &&
        { [[ /dev/fd/0 -ef $fd ]] && IFS= read -r "$3"; } <"$path"
}

conversation() {
    local home=${CODEX_HOME:-${HOME:+$HOME/.codex}}
    local sessions fd path line lines=
    local -A seen=()
    [[ $home ]] || return 1
    sessions=$(readlink -e -- "$home/sessions") || return 1
    [[ -d $sessions ]] || return 1
    for fd in "/proc/$parent/fd/"*; do
        IFS= read -r -d '' path < <(readlink -z -- "$fd") || return 1
        if [[ ${path##*/} != rollout-*.jsonl* ]]; then
            # A rollout may have been renamed completely while still open.
            if [[ $path == "$sessions/"* ]]; then
                [[ -d $fd && $fd -ef $path ]] || return 1
            fi
            continue
        fi
        # A moved or deleted rollout can still belong to the active conversation.
        [[ $path == "$sessions/"*.jsonl ]] || return 1
        [[ ! ${seen[$path]-} ]] || continue
        seen[$path]=1
        # Without its line break the first line is not complete yet.
        read_rollout_line "$fd" "$path" line || return 1
        lines+=$line$'\n'
    done
    printf %s "$lines" | timeout --foreground -s KILL 10 "$agent" main
}

# At startup even one subagent makes the helper's identity uncertain.
initial_clear() {
    local deadline=$1 home=${CODEX_HOME:-${HOME:+$HOME/.codex}}
    local exe sessions= fd_dir=/proc/$parent/fd attempt complete i fd path seen= match line main
    local -a fds paths current
    IFS= read -r -d '' exe < <(readlink -z -- "$codex") || return 1
    [[ ${exe##*/} == codex && $home == /* ]] || return 1
    IFS= read -r -d '' home < <(readlink -ez -- "$home") || return 1
    [[ -d $home && -r $home && -x $home ]] || return 1
    if [[ -e $home/sessions || -L $home/sessions ]]; then
        IFS= read -r -d '' sessions < <(readlink -ez -- "$home/sessions") || return 1
        [[ -d $sessions ]] || return 1
    fi
    for attempt in 1 2 3 4 5; do
        (( SECONDS < deadline )) || return 1
        fds=("$fd_dir/"*)
        [[ ${fds[0]-} && ${fds[0]} != "$fd_dir/*" ]] || return 1
        # Only a complete readlink writes the extra empty entry. Keep any rollout
        # seen in a partial result when checking subsequent scans.
        mapfile -d '' -t paths < <(readlink -z -- "${fds[@]}" && printf '\0') || return 1
        complete=
        if (( ${#paths[@]} == ${#fds[@]} + 1 )) && [[ -z ${paths[-1]} ]]; then
            complete=1
        fi
        match=
        for i in "${!paths[@]}"; do
            path=${paths[i]}
            if [[ ${path##*/} != rollout-*.jsonl* ]]; then
                if [[ $sessions && $path == "$sessions/"* ]]; then
                    [[ $complete ]] || return 1
                    fd=${fds[i]}
                    [[ -d $fd && $fd -ef $path ]] || return 1
                fi
                continue
            fi
            [[ $sessions && $path == "$sessions/"*.jsonl ]] || return 1
            [[ ! $seen || $path == "$seen" ]] || return 1
            seen=$path
            match=$i
        done
        if [[ $complete ]]; then
            [[ ! $seen || $match ]] || return 1
            if [[ ! $match ]] || read_rollout_line "${fds[match]}" "$seen" line; then
                current=("$fd_dir/"*)
                if [[ ${current[*]} == "${fds[*]}" ]]; then break; fi
            fi
        fi
        (( attempt < 5 && SECONDS < deadline )) || return 1
        sleep 0.02 || return 1
    done
    (( SECONDS < deadline )) || return 1
    [[ $seen ]] || return 0
    main=$(printf '%s\n' "$line" | timeout --foreground -s KILL 0.7 "$agent" main) || return 1
    [[ $main ]] && (( SECONDS < deadline ))
}

deliver() {
    local id=$1 thread ok=0 remaining until=$((SECONDS + 60))
    set +m
    trap 'exit' USR1
    while parent_alive; do
        if thread=$(conversation); then break; fi
        thread=
        remaining=$((until - SECONDS))
        (( remaining > 0 )) || break
        sleep "$((remaining < 5 ? remaining : 5))"
        remaining=$((until - SECONDS))
        (( remaining > 0 )) && parent_alive || break
        timeout --foreground -s KILL "$((remaining < 10 ? remaining : 10))" "$agent" looking "$id" || break
        (( SECONDS < until )) || break
    done
    # A newer wake supersedes a search, but a queue command still owes a result.
    trap '' USR1
    if [[ -n $thread ]] && parent_alive &&
        timeout --foreground -s KILL 10 "$agent" go "$id" "$thread" && parent_alive; then
        # Once attempted, queue may have handed over the turn even if it fails.
        ok=1
        timeout --foreground -s KILL 10 "$codex" queue --thread "$thread" --message "$notice" || :
    fi
    timeout --foreground -s KILL 10 "$agent" woken "$id" "$ok"
}

origin=()
deadline=$((SECONDS + 2))
if before=$(parent_id); then
    clear=0
    if initial_clear "$deadline"; then clear=1; fi
    if after=$(parent_id) && [[ $after == "$before" ]]; then
        if (( SECONDS >= deadline )); then clear=0; fi
        origin=("$before" "$clear")
    fi
fi </dev/null >/dev/null 2>&1

# Only the MCP process keeps the original stdin and stdout.
exec 3>&1
exec 4< <(exec "$agent" mcp codex-wsl "${origin[@]}" 2>&1 >&3 3>&-)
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
