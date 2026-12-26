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
        local options=() arg messages=${TAVLUK_MESSAGES-} no_daemon=1
        local after_options= ambiguous_daemon=
        # Codex argument names are case-sensitive even with Bash's nocasematch on.
        if [ "${1-}" = queue ] || [ "${1-}" = remote-control ]; then
            no_daemon=
        fi
        for arg do
            if [ "$arg" = exec ] || [ "$arg" = e ] || [ "$arg" = review ]; then
                messages=
            elif [ "$arg" = -- ]; then
                after_options=1
            elif [ "$arg" = queue ] || [ "$arg" = remote-control ]; then
                ambiguous_daemon=1
            elif [ "$arg" = --no-daemon ] || [ "${arg:0:8}" = --remote ]; then
                if [[ -n $after_options ]]; then
                    ambiguous_daemon=1
                else
                    no_daemon=
                fi
            fi
        done
        if [[ -n $no_daemon && -n $ambiguous_daemon ]]; then
            command codex "$@"
            return
        fi
        # On the shared server Codex would run with the environment of another tab.
        if [[ -n $no_daemon && -n ${TAVLUK_AGENT_TEXT-}$messages ]]; then
            options+=(--no-daemon)
        fi
        if [[ -n ${TAVLUK_AGENT_TEXT-} ]]; then
            options+=(-c tui.notification_method=osc9)
        fi
        if [[ -n $messages ]]; then
            options+=(-c "mcp_servers.tavluk={command='bash',args=[\"$TAVLUK_BIN/resources/shell/codex-mcp.bash\"],env_vars=['TAVLUK_MESSAGES','TAVLUK_LANGUAGE','CODEX_HOME','CODEX_SQLITE_HOME','TAVLUK_BIN','WSLENV','WSL_INTEROP'],tool_timeout_sec=120,tools={read_tab_messages={output_token_limit=10000}}}")
        fi
        # An empty list counts as unset before bash 4.4.
        command codex ${options[@]+"${options[@]}"} "$@"
    }
fi

__tavluk_directory() {
    local LC_ALL=C path= byte hex i
    for ((i=0; i<${#PWD}; i++)); do
        byte=${PWD:i:1}
        case "$byte" in
            [a-zA-Z0-9._~/-]) path+=$byte ;;
            *) printf -v hex '%%%02X' "'$byte"; path+=$hex ;;
        esac
    done
    printf '\e]7;file://%s%s\e\\' "$HOSTNAME" "$path"
}

__tavluk_before_prompt() {
    __tavluk_prompt_status=$?
    # Hooks can print relative paths before they change directories.
    __tavluk_directory
    if [[ ${1-} == legacy ]]; then
        return "$__tavluk_prompt_status"
    fi
}

__tavluk_prompt() {
    local status=${1-$?} jobs_mark=0
    # Inspect a copy of the job table so bash still announces completed jobs.
    if [[ -n $(builtin jobs -pr; builtin jobs -ps) ]]; then
        jobs_mark=1
    fi
    printf '\e]133;D;%d\e\\\e]133;A;jobs=%s\e\\' "$status" "$jobs_mark"
    __tavluk_directory
}

if (( BASH_VERSINFO[0] > 5 || BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1 )); then
    # Each array entry sees the original status, including the report after the user's hooks.
    if [[ -n ${PROMPT_COMMAND[*]-} ]]; then
        PROMPT_COMMAND=(__tavluk_before_prompt "${PROMPT_COMMAND[@]}" __tavluk_prompt)
    else
        PROMPT_COMMAND=(__tavluk_prompt)
    fi
else
    # Save the original status for the report and pass it to the user's hook without running ERR again.
    PROMPT_COMMAND=$'__tavluk_before_prompt legacy && :\n'${PROMPT_COMMAND-}$'\n__tavluk_prompt "$__tavluk_prompt_status"'
fi
PS0=$'\e]133;C\a'${PS0-}
