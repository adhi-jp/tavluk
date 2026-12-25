# --init-file replaces the normal interactive startup files.
[[ -r /etc/profile ]] && . /etc/profile
for __tavluk_file in ~/.bash_profile ~/.bash_login ~/.profile; do
    if [[ -r $__tavluk_file ]]; then
        . "$__tavluk_file"
        break
    fi
done
unset __tavluk_file

if [[ -n ${TAVLUK_BIN-} && :${PATH-}: != *":$TAVLUK_BIN:"* ]]; then
    export PATH=${PATH:+$PATH:}$TAVLUK_BIN
fi

if [[ -n ${TAVLUK_AGENT_TEXT-}${TAVLUK_MESSAGES-} ]] && ! alias codex &>/dev/null && ! declare -F codex >/dev/null; then
    function codex {
        local options=() arg messages=${TAVLUK_MESSAGES-}
        if [[ -n ${TAVLUK_AGENT_TEXT-} ]]; then
            options+=(-c tui.notification_method=osc9)
        fi
        for arg do
            case $arg in exec|e|review) messages=; break ;; esac
        done
        if [[ -n $messages ]]; then
            options+=(-c "mcp_servers.tavluk={command='bash',args=[\"$TAVLUK_BIN/resources/shell/codex-mcp.bash\"],env_vars=['TAVLUK_MESSAGES','CODEX_HOME','CODEX_SQLITE_HOME','TAVLUK_BIN','WSLENV','WSL_INTEROP'],tool_timeout_sec=120}")
        fi
        # An empty list counts as unset before bash 4.4.
        command codex ${options[@]+"${options[@]}"} "$@"
    }
fi

__tavluk_prompt() {
    local status=$? LC_ALL=C path= byte hex i jobs_mark=0
    # Inspect a copy of the job table so bash still announces completed jobs.
    if [[ -n $(builtin jobs -pr; builtin jobs -ps) ]]; then
        jobs_mark=1
    fi
    for ((i=0; i<${#PWD}; i++)); do
        byte=${PWD:i:1}
        case "$byte" in
            [a-zA-Z0-9._~/-]) path+=$byte ;;
            *) printf -v hex '%%%02X' "'$byte"; path+=$hex ;;
        esac
    done
    printf '\e]133;D;%d\e\\\e]133;A;jobs=%s\e\\\e]7;file://%s%s\e\\' "$status" "$jobs_mark" "$HOSTNAME" "$path"
    # Array hooks each get the original status. Returning it there runs ERR twice.
    if [[ ${1-} == legacy ]]; then
        return "$status"
    fi
}

if (( BASH_VERSINFO[0] > 5 || BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1 )); then
    PROMPT_COMMAND=(__tavluk_prompt "${PROMPT_COMMAND[@]}")
else
    # The AND list preserves a failure for the next hook without triggering ERR again.
    PROMPT_COMMAND=$'__tavluk_prompt legacy && :\n'${PROMPT_COMMAND-}
fi
PS0=$'\e]133;C\a'${PS0-}
