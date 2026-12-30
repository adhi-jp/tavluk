# --init-file replaces the normal interactive startup files.
__tavluk_claude_scroll=${TAVLUK_CLAUDE_SCROLL-}
__tavluk_codex_scroll=${TAVLUK_CODEX_SCROLL-}
__tavluk_codex_paths=${TAVLUK_CODEX_PATHS-}
[[ -r /etc/profile ]] && . /etc/profile
for __tavluk_file in ~/.bash_profile ~/.bash_login ~/.profile; do
    if [[ -r $__tavluk_file ]]; then
        . "$__tavluk_file"
        break
    fi
done
unset __tavluk_file

# A profile can provide Claude's real setting. Ignore altered transport values.
case "$__tavluk_claude_scroll" in
    2|3|5)
        if [ "${TAVLUK_CLAUDE_SCROLL-}" = "$__tavluk_claude_scroll" ] &&
           [[ ! ${CLAUDE_CODE_SCROLL_SPEED+x} ]]; then
            export CLAUDE_CODE_SCROLL_SPEED=$__tavluk_claude_scroll
        fi ;;
esac
case "$__tavluk_codex_scroll" in
    2|3|5)
        if [ "${TAVLUK_CODEX_SCROLL-}" != "$__tavluk_codex_scroll" ]; then
            unset TAVLUK_CODEX_SCROLL
        fi ;;
    *) unset TAVLUK_CODEX_SCROLL ;;
esac
if [[ $__tavluk_codex_paths != 1 || ${TAVLUK_CODEX_PATHS-} != 1 ]]; then
    unset TAVLUK_CODEX_PATHS
fi
unset __tavluk_codex_paths TAVLUK_CLAUDE_SCROLL __tavluk_claude_scroll __tavluk_codex_scroll

if [[ -n ${TAVLUK_BIN-} && :${PATH-}: != *":$TAVLUK_BIN:"* ]]; then
    export PATH=${PATH:+$PATH:}$TAVLUK_BIN
fi

if [[ -n ${TAVLUK_REQUESTS-} ]]; then
    export TAVLUK_WSL_SHELL=$BASHPID
fi

__tavluk_codex_requests() {
    # Flag names are case-sensitive even with Bash's nocasematch on.
    [ "$1" = s ] || [ "$1" = q ] || [ "$1" = sr ] || [ "$1" = sq ] || [ "$1" = rq ] || [ "$1" = srq ]
}

__tavluk_codex_interactive_arguments() (
    shopt -u nocasematch
    local LC_ALL=C resume= target= sandbox= profile=
    while (($#)); do
        case "$1" in
            resume)
                [[ -z $resume ]] || return 1
                resume=1 ;;
            --last)
                [[ -n $resume && -z $target ]] || return 1
                target=1 ;;
            -s|--sandbox)
                [[ -z $sandbox && ${2-} == read-only ]] || return 1
                sandbox=1
                shift ;;
            -p|--profile)
                [[ -z $profile && ${2-} =~ ^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$ ]] || return 1
                profile=1
                shift ;;
            -c|--config)
                local config=${2-}
                case "$config" in
                    history.persistence=none) ;;
                    mcp_servers.tavluk=*|mcp_servers.tavluk.*) return 1 ;;
                    *)
                        [[ $config != *[[:cntrl:]]* &&
                           $config =~ ^mcp_servers(\.[a-zA-Z0-9_-]+)+=.+$ ]] || return 1 ;;
                esac
                shift ;;
            *)
                [[ -n $resume && -z $target &&
                   $1 =~ ^[a-fA-F0-9]{8}(-[a-fA-F0-9]{4}){3}-[a-fA-F0-9]{12}$ ]] || return 1
                target=1 ;;
        esac
        shift
    done
)

__tavluk_request_flags=${TAVLUK_REQUESTS-}
__tavluk_request_flags=${__tavluk_request_flags##*,}
if { [[ -n ${TAVLUK_AGENT_TEXT-}${TAVLUK_MESSAGES-}${TAVLUK_CODEX_SCROLL-}${TAVLUK_CODEX_PATHS-} ]] ||
     __tavluk_codex_requests "$__tavluk_request_flags"; } &&
   ! alias codex &>/dev/null && ! declare -F codex >/dev/null; then
    function codex {
        local options=() arg messages=${TAVLUK_MESSAGES-} no_daemon=1
        local executable= version verified= early= paths= scroll=${TAVLUK_CODEX_SCROLL-}
        local after_options= ambiguous_daemon= requests= flags=${TAVLUK_REQUESTS-}
        flags=${flags##*,}
        if __tavluk_codex_requests "$flags"; then
            local bin=${TAVLUK_BIN-}
            if [[ -n $bin && $bin != *[[:cntrl:]]* ]]; then
                bin=${bin//\\/\\\\}
                bin=${bin//\"/\\\"}
                requests="mcp_servers.tavluk_requests={command='/bin/bash',args=[\"$bin/resources/shell/requests.bash\",'requests','codex'],env_vars=['TAVLUK_REQUESTS','TAVLUK_LANGUAGE','CODEX_HOME','TAVLUK_BIN','TAVLUK_WSL_SHELL','WSLENV','WSL_INTEROP'],tool_timeout_sec=135}"
            fi
        fi
        # Codex argument names are case-sensitive even with Bash's nocasematch on.
        if [ "${1-}" = queue ] || [ "${1-}" = remote-control ]; then
            no_daemon=
        fi
        for arg do
            if [ "$arg" = exec ] || [ "$arg" = e ] || [ "$arg" = review ]; then
                messages= requests=
            elif [ "${arg#mcp_servers.tavluk_requests[.=]}" != "$arg" ]; then
                requests=
            elif [ "$arg" = -- ]; then
                after_options=1
            elif [ "$arg" = queue ] || [ "$arg" = remote-control ]; then
                ambiguous_daemon=1
                [[ -n $after_options ]] || requests=
            elif [ "$arg" = --no-daemon ] || [ "${arg:0:8}" = --remote ]; then
                if [[ -n $after_options ]]; then
                    ambiguous_daemon=1
                else
                    no_daemon= requests=
                fi
            fi
        done
        if [[ -n $no_daemon && -n $ambiguous_daemon ]]; then
            command codex "$@"
            return
        fi
        if [[ -n $messages && -n $no_daemon && ${TAVLUK_EARLY_MESSAGES-} == 1 ]]; then
            early=1
        fi
        [[ -n $no_daemon ]] || requests=
        if [[ ${TAVLUK_CODEX_PATHS-} == 1 ]]; then paths=1; fi
        case "$scroll" in 2|3|5) ;; *) scroll= ;; esac
        # Bash exposes the call's file descriptors and execution context inside the function.
        # The marker after --version preserves trailing newlines for an exact check.
        if [[ -n $early$scroll$requests$paths && $- == *i* && $BASH_SUBSHELL == 0 && ${#FUNCNAME[@]} == 1 &&
              -z ${BASH_SOURCE[1]-}${BASH_EXECUTION_STRING-} && -t 0 && -t 1 && -t 2 &&
              /dev/fd/0 -ef /dev/fd/1 && /dev/fd/0 -ef /dev/fd/2 && -x /usr/bin/timeout ]] &&
           __tavluk_codex_interactive_arguments "$@" &&
           executable=$(builtin type -P codex) && [[ -f $executable && -x $executable ]] &&
           version=$(/usr/bin/timeout -k .2s .6s "$executable" --version </dev/null &&
                     printf '\037') 2>/dev/null &&
           { [ "$version" = $'codex-cli 0.180.0\n\037' ] || [ "$version" = $'codex-cli 0.180.0\037' ]; }; then
            verified=1
        else
            requests=
        fi
        # On the shared server Codex would run with the environment of another tab.
        if [[ -n $no_daemon && -n ${TAVLUK_AGENT_TEXT-}$messages$requests ]]; then
            options+=(--no-daemon)
        fi
        if [[ -n ${TAVLUK_AGENT_TEXT-} ]]; then
            # A question can arrive while Codex keeps working, without a state change.
            options+=(-c tui.notification_method=osc9 -c tui.notification_condition=always)
        fi
        if [[ -n $messages ]]; then
            options+=(-c "mcp_servers.tavluk={command='bash',args=[\"$TAVLUK_BIN/resources/shell/codex-mcp.bash\"],env_vars=['TAVLUK_MESSAGES','TAVLUK_LANGUAGE','CODEX_HOME','CODEX_SQLITE_HOME','TAVLUK_BIN','WSLENV','WSL_INTEROP'],tool_timeout_sec=120,tools={read_tab_messages={output_token_limit=10000}}}")
        fi
        if [[ -n $verified ]]; then
            if [[ -n $scroll ]]; then
                options+=(-c "tui.mouse_scroll_speed=$scroll.0")
            fi
            if [[ -n $paths ]]; then
                options+=(--disable tui_workspace)
            fi
            if [[ -n $early ]]; then
                options+=(-c "hooks.PostToolUse=[{matcher='^(Bash|Edit|Write|exec_command|shell_command|apply_patch|mcp__.*)$',hooks=[{type='mcp_tool',server='tavluk',tool='check_tab_delivery',statusMessage='Tavluk: Check for priority messages',input={session='\${session_id}',turn='\${turn_id}',name='\${tool_name}'},timeout=2}]}]")
            fi
            if [[ -n $requests ]]; then
                options+=(-c "$requests" -c "hooks.UserPromptSubmit=[{hooks=[{type='mcp_tool',server='tavluk_requests',tool='confirm_tavluk_turn',statusMessage='Tavluk: Confirm current turn',input={session='\${session_id}',turn='\${turn_id}'},timeout=2}]}]")
            fi
            command "$executable" "${options[@]}" "$@"
            return
        fi
        # An empty list counts as unset before bash 4.4.
        command codex ${options[@]+"${options[@]}"} "$@"
    }
fi
unset __tavluk_request_flags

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
