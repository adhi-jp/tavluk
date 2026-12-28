agent=$TAVLUK_BIN/tavluk-agent.exe
parent=$PPID
codex=/proc/$parent/exe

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

# Read both fields from the same fdinfo entry. flags is octal.
rollout_fd() {
    local key value
    flags= inode=
    while read -r key value; do
        case $key in
            flags:) flags=$value ;;
            ino:) inode=$value; break ;;
        esac
    done <"/proc/$parent/fdinfo/${1##*/}" || return 1
    [[ $flags =~ ^[0-7]+$ && $inode =~ ^[0-9]+$ ]] || return 1
    access=$((8#$flags & 3))
}

rollout_writer() {
    rollout_fd "$1" && [[ $access == [12] && $flags:$inode == "$3" && $1 -ef $2 ]]
}

read_rollout_line() {
    local fd=$1 path=$2 stamp=$3 result=0
    # Open the regular file by name in case Codex has reused the descriptor.
    [[ -f $path && $fd -ef $path ]] || return 2
    {
        rollout_writer "$fd" "$path" "$stamp" && [[ /dev/fd/0 -ef $fd ]] || return 2
        # Without its line break the first line is not complete yet.
        IFS= read -r "$4" || result=1
        rollout_writer "$fd" "$path" "$stamp" && [[ /dev/fd/0 -ef $fd ]] || return 2
        return "$result"
    } <"$path"
}

rollout_dir() {
    local dir=$1
    [[ -e $home/$dir || -L $home/$dir ]] || return 0
    IFS= read -r -d '' "$dir" < <(readlink -ez -- "$home/$dir") && [[ -d ${!dir} ]]
}

conversation() {
    local home=${CODEX_HOME:-${HOME:+$HOME/.codex}}
    local sessions= archived_sessions= fd path line lines= flags inode access writer
    local -A rollouts=()
    [[ $home ]] && rollout_dir sessions && [[ $sessions ]] && rollout_dir archived_sessions || return 1
    for fd in "/proc/$parent/fd/"*; do
        IFS= read -r -d '' path < <(readlink -z -- "$fd") || return 1
        if [[ ${path##*/} != rollout-*.jsonl* ]]; then
            # A rollout may have been renamed completely while still open.
            if [[ $path == "$sessions/"* || $archived_sessions && $path == "$archived_sessions/"* ]]; then
                [[ -d $fd && $fd -ef $path ]] || return 1
            fi
            continue
        fi
        # A moved or deleted rollout can still belong to the active conversation.
        [[ $path == "$sessions/"*.jsonl && ( ! $archived_sessions || $path != "$archived_sessions/"* ) ]] || return 1
        rollout_fd "$fd" && [[ $fd -ef $path ]] || return 1
        case $access in
            0) rollouts[$path]=${rollouts[$path]-} ;;
            1|2) rollouts[$path]=$fd:$flags:$inode ;;
            *) return 1 ;;
        esac
    done
    for path in "${!rollouts[@]}"; do
        writer=${rollouts[$path]}
        [[ $writer ]] || return 1
        read_rollout_line "${writer%%:*}" "$path" "${writer#*:}" line || return 1
        lines+=$line$'\n'
    done
    printf %s "$lines" | timeout --foreground -s KILL 10 "$agent" main
}

startup_clock() {
    local uptime idle
    IFS=' ' read -r uptime idle </proc/uptime && [[ $uptime =~ ^[0-9]+\.[0-9]{2}$ ]] || return 1
    now=$((10#${uptime/./}))
}

# Codex reads old sessions while starting. Require two complete scans with
# no readers and either no rollout or the very same writable main.
initial_clear() {
    local deadline=$1 home=${CODEX_HOME:-${HOME:+$HOME/.codex}}
    local exe sessions= archived_sessions= fd_dir=/proc/$parent/fd stable marker i fd path flags inode access now
    local unknown= writer= match file stamp archived previous= line first main
    local -a fds links paths current
    IFS= read -r -d '' exe < <(readlink -z -- "$codex") || return 1
    [[ ${exe##*/} == codex && $home == /* ]] || return 1
    IFS= read -r -d '' home < <(readlink -ez -- "$home") || return 1
    [[ -d $home && -r $home && -x $home ]] || return 1
    rollout_dir sessions && rollout_dir archived_sessions || return 1
    while startup_clock && (( now < deadline )); do
        fds=("$fd_dir/"*)
        [[ ${fds[0]-} && ${fds[0]} != "$fd_dir/*" ]] || return 1
        # readlink omits closed descriptors. Its own PID after each target
        # keeps even a partial batch aligned with the original fd numbers.
        links=()
        for fd in "${fds[@]}"; do links+=("$fd" /proc/self); done
        mapfile -d '' -t paths < <(exec readlink -z -- "${links[@]}") || return 1
        marker=$!
        stable=1
        wait "$marker" || stable=
        match=
        i=0
        for fd in "${fds[@]}"; do
            path=${paths[i++]}
            if [[ $path == "$marker" ]]; then stable=; continue; fi
            [[ $path && ${paths[i++]} == "$marker" ]] || return 1
            if [[ ${path##*/} != rollout-*.jsonl* ]]; then
                if [[ $sessions && $path == "$sessions/"* || $archived_sessions && $path == "$archived_sessions/"* ]]; then
                    [[ -d $path ]] || return 1
                    [[ $fd -ef $path ]] || stable=
                fi
                continue
            fi
            archived=
            if [[ $archived_sessions && $path == "$archived_sessions/"*.jsonl ]]; then
                archived=1
            else
                [[ $sessions && $path == "$sessions/"*.jsonl ]] || return 1
            fi
            # A vanished target could have hidden a second writer. Only the
            # empty case remains possible once its access mode is unknown.
            if ! rollout_fd "$fd" || ! [[ $fd -ef $path ]]; then
                unknown=1 stable=
            elif (( access == 0 )); then
                stable=
            else
                [[ ! $archived && $access == [12] && ! $match ]] || return 1
                stamp=$flags:$inode
                [[ ! $writer || $writer == "$fd:$stamp:$path" ]] || return 1
                writer=$fd:$stamp:$path
                match=$fd file=$path
            fi
        done
        (( i == ${#paths[@]} )) || return 1
        if [[ $writer ]]; then
            [[ $match && ! $unknown ]] || return 1
            if read_rollout_line "$match" "$file" "$stamp" line; then
                if [[ ! ${first+x} ]]; then
                    main=$(printf '%s\n' "$line" | timeout --foreground -s KILL 0.7 "$agent" main) || return 1
                    [[ $main ]] || return 1
                    first=$line
                fi
                [[ $first == "$line" ]] || return 1
            else
                (( $? == 1 )) || return 1
                stable=
            fi
            rollout_writer "$match" "$file" "$stamp" || return 1
        fi
        current=("$fd_dir/"*)
        [[ ${current[*]} == "${fds[*]}" ]] || stable=
        if [[ $stable && $previous == "${writer:-empty}" ]]; then
            startup_clock && (( now < deadline ))
            return
        fi
        previous=
        if [[ $stable ]]; then previous=${writer:-empty}; fi
        sleep 0.1 || return 1
    done
    return 1
}

deliver() {
    local id=$1 thread notice ok=0 remaining until=$((SECONDS + 60))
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
        notice=$(timeout --foreground -s KILL 10 "$agent" go "$id" "$thread") &&
        [[ -n $notice ]] && parent_alive; then
        # Once attempted, queue may have handed over the turn even if it fails.
        ok=1
        timeout --foreground -s KILL 10 "$codex" queue --thread "$thread" --message "$notice" || :
    fi
    timeout --foreground -s KILL 10 "$agent" woken "$id" "$ok"
}

origin=()
deadline=0
if startup_clock 2>/dev/null; then deadline=$((now + 200)); fi
if before=$(parent_id); then
    clear=0
    if (( deadline )) && initial_clear "$deadline"; then clear=1; fi
    if after=$(parent_id) && [[ $after == "$before" ]]; then
        if ! startup_clock || (( now >= deadline )); then clear=0; fi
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
