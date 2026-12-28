# WSL interop gives the Windows helper a Windows parent. Read the Linux
# parent first and use its identity for both the MCP server and the hooks.
parent=$PPID

process_stat() {
    local line
    local -n fields=$2
    line=$(<"/proc/$1/stat") || return 1
    # The executable's task name may contain blanks and closing parentheses.
    IFS=' ' read -ra fields <<<"${line##*) }" || return 1
    [[ ${fields[19]-} =~ ^[0-9]+$ && ${fields[0]} != [ZXx] ]]
}

linux_owner() {
    local LC_ALL=C tab=${TAVLUK_WSL_SHELL-} exe launcher boot namespace identity
    local -a child shell wrapper current
    [[ $tab =~ ^[1-9][0-9]*$ && $parent != "$tab" ]] || return 1
    process_stat "$parent" child && process_stat "$tab" shell || return 1
    [[ ${child[4]} != 0 && ${child[4]} == "${shell[4]}" &&
       ${child[3]} == "${shell[3]}" && ${child[2]} == "${child[5]}" ]] || return 1
    IFS= read -r -d '' exe < <(command -p readlink -z -- "/proc/$parent/exe") || return 1

    case "$1" in
        claude)
            [[ ${exe##*/} == claude ||
               $exe == */claude/versions/* && ${exe##*/} =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
                return 1
            [[ ${child[1]} == "$tab" ]] || return 1
            ;;
        codex)
            [[ ${exe##*/} == codex || ${exe##*/} == codex-*-unknown-linux-* ]] || return 1
            if [[ ${child[1]} != "$tab" ]]; then
                # The npm launcher runs the native Codex as its child.
                process_stat "${child[1]}" wrapper || return 1
                [[ ${wrapper[1]} == "$tab" && ${wrapper[2]} == "${child[2]}" ]] || return 1
                IFS= read -r -d '' launcher < <(command -p readlink -z -- "/proc/${child[1]}/exe") ||
                    return 1
                [[ ${launcher##*/} == node || ${launcher##*/} == nodejs ]] || return 1
            fi
            ;;
        *) return 1 ;;
    esac

    IFS= read -r boot </proc/sys/kernel/random/boot_id || return 1
    namespace=$(command -p readlink -- "/proc/$parent/ns/pid") || return 1
    process_stat "$parent" current || return 1
    [[ ${current[19]} == "${child[19]}" && ${current[1]} == "${child[1]}" &&
       ${current[2]} == "${current[5]}" ]] || return 1
    identity="$boot:$namespace:$parent:${child[19]}"
    [[ $identity =~ ^[[:graph:]]{1,126}$ ]] || return 1
    printf %s "$identity"
}

case "${1-}" in
    requests)
        [[ $# == 2 ]] || exit 1
        owner=$(linux_owner "$2" 2>/dev/null) || exit 1
        exec "$TAVLUK_BIN/tavluk-agent.exe" requests-wsl "$2" "$owner"
        ;;
    replies-session|replies-end|settings-session|settings-end|settings-use|question-hold|question-done)
        [[ $# == 1 ]] || exit 0
        owner=$(linux_owner claude 2>/dev/null) || exit 0
        exec "$TAVLUK_BIN/tavluk-agent.exe" hook-wsl "$1" "$owner"
        ;;
    *) exit 1 ;;
esac
