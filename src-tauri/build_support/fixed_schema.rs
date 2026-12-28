// Add fixed wording to i18n/fixed.json and declare matching keys here.
// Each group becomes a module under language::fixed. A function declares
// the named arguments accepted by its format template.

define_fixed! {
    agents {
        const CLAUDE_DISPLAY_NAME;
        const CODEX_DISPLAY_NAME;
    }
    bridge {
        const AUTOMATIC_EXCHANGE;
        const DELIVERY_ESTIMATE;
        const EXCHANGE_INSTRUCTIONS;
        const EXCHANGE_ON_REQUEST;
        const HOST_UNREACHABLE;
        const LIST_CURSOR_DESCRIPTION;
        const LIST_UNCONFIRMED;
        const MAIN_CONVERSATION_ONLY;
        const MESSAGES_DISABLED;
        const MESSAGE_TEXT_DESCRIPTION;
        const METHOD_NOT_FOUND;
        const OVERSIZED_REPLY;
        const OVERSIZED_REQUEST;
        const READ_DESCRIPTION;
        const READ_UNCONFIRMED;
        const RECIPIENT_DESCRIPTION;
        const REQUEST_UNCONFIRMED;
        const SENT_CURSOR_DESCRIPTION;
        const WAIT_SECONDS_DESCRIPTION;
        fn list_description(timing: &str);
        fn send_description(timing: &str);
    }
    common {
        const ELLIPSIS;
    }
    desk {
        const ADVANCE_SENT_CURSOR;
        const AGENTS_OUTSIDE_GROUP;
        const AMBIGUOUS_CODEX;
        const CODEX_NOT_ON_SCREEN;
        const DELIVERY_FAILURES_OMITTED;
        const EARLIER_REMINDERS_OMITTED;
        const HISTORY_SERIALIZABLE;
        const INVALID_AGENT_CURSOR;
        const INVALID_REPLY_ID;
        const INVALID_SENT_CURSOR;
        const INVALID_TOOL;
        const INVALID_WAIT_WITH_SENT_CURSOR;
        const MAIN_AGENT_ONLY;
        const MESSAGE_LABEL;
        const MESSAGE_READ_NOTE;
        const MESSAGE_REQUIRED;
        const MESSAGE_TOO_LONG;
        const MISSING_MESSAGE_STATUS;
        const NO_FOLLOWING_AGENTS;
        const NO_OTHER_AGENT;
        const OFF_SCREEN_CODEX;
        const OMITTED_STATUS_EXPLANATION;
        const OTHER_CLAUDE_CONVERSATION;
        const PARTIAL_UNSAVED_LOCATIONS;
        const READ_AGAIN;
        const READ_REMAINING_STATUSES;
        const RECHECK_LIMIT;
        const REPLY_LABEL;
        const REPLY_NOT_SENT;
        const RETRY_AFTER_INBOX_CLEARS;
        const REUSE_REPLY_ID;
        const REUSE_SENT_CURSOR;
        const ROOM_POISONED;
        const TAB_LOCATION_UNAVAILABLE;
        const VERIFY_RECIPIENT;
        const WAIT_ENDED;
        const WAIT_RANGE;
        fn asking_agent_disconnected(prefix: &str);
        fn asking_agent_gone(prefix: &str);
        fn asking_agent_out_of_range(prefix: &str);
        fn asking_conversation_changed(prefix: &str, address: &str);
        fn inbox_full(kind: &str);
        fn missing_agent_locations(recheck_limit: &str);
        fn partial_agent_list(total: usize, remaining: usize);
        fn recipient_disconnected(prompt: &str);
        fn tell_user_to_read(prompt: &str);
    }
    notification {
        const SUMMARIZE_ANSWER;
    }
    fonts {
        const CASCADIA_MONO;
        const CONSOLAS;
        const BIZ_UDGOTHIC;
        const MS_GOTHIC;
        const SEGOE_UI_EMOJI;
        const MONOSPACE;
        const SEGOE_UI;
        const YU_GOTHIC_UI;
        const SANS_SERIF;
    }
    git {
        const NOT_A_REPOSITORY;
        const BARE_REPOSITORY;
        const WORK_TREE_REQUIRED;
    }
    shells {
        const POWERSHELL;
        const WINDOWS_POWERSHELL;
        const WSL;
    }
    wsl {
        const FILE_NOT_FOUND;
        const NOT_A_DIRECTORY;
    }
}
