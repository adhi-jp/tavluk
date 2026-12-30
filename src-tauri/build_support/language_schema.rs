define_messages! {
    pub enum NotifyText {
        notify_cli {
            Usage,
            UseTab,
            Empty,
            Retry,
            TitleAndMessage,
            TooLong,
            Resend,
            Invalid,
            ClosedTab,
        }
    }

    pub enum AgentText {
        messages {
            Notice,
            CodexQueueNotice,
            ImportantMessage,
            UrgentMessage,
            Exchange,
            MainOnly,
            Confirmed,
            Disabled,
        }
    }

    pub(crate) enum Text {
        ai {
            AiConnection,
            AiEmpty,
            AiTimeout,
            AiTryKeyCommand,
            AiKeyTimeout,
            AiEndpointChanged,
            AiKeyDelete,
            AiKeyControl,
            AiKeyEncrypt,
            AiKeySave,
            AiKeyFromFile,
            AiCheckUrl,
            AiNeedsHttps,
            AiRedirected,
            AiCheckAll,
            AiCheckEndpointModel,
            AiUnreadableReply,
            AiCheckEndpointKey,
        }
        files {
            LocalPathsOnly,
        }
        folders {
            LocalFolder,
            FolderMissing,
            FolderRefused,
            FoldersPreserveFailed,
            PickFolder,
            ReportedFolderRefused,
        }
        profiling {
            SaveProfile,
            ProfileSaveFailed,
            ProfileExpired,
        }
        git {
            GitInvalidOutput,
            GitOutputInterrupted,
            GitOutsideWorktree,
            GitOutputTooLarge,
            GitInterrupted,
        }
        images {
            SupportedImage,
            ImageHomeUnknown,
            CannotList,
            ImageFolderUnknown,
            ImagePathRefused,
            ImageNotFound,
            NotRegularFile,
            ImageHasNoFrames,
            UnsupportedOrIncompleteImage,
            ImagePixelLimit,
            ImageSizeLimit,
            FileChanging,
            CheckImageFile,
            ReopenImage,
            Images,
            PickImage,
        }
        layout {
            InvalidLayout,
            InvalidGroup,
            InvalidTab,
            InvalidSelection,
            LayoutPreserveFailed,
        }
        links {
            OpenRetry,
            OpenDefaultApp,
            LinkCommand,
            LinkRepository,
            LinkDefault,
            WebLink,
        }
        messages {
            SendLimit,
        }
        notifications {
            ToastLineCount,
            ToastDisabled,
            ToastQuestionChoose,
            ToastQuestionInvalid,
            ToastQuestionOpen,
            ToastQuestionSendChoice,
            ToastQuestionSubmitAnswer,
            ToastQuestionType,
        }
        settings {
            SettingsHeader,
            SettingsDirectory,
            SettingsProfiles,
            SettingsKeys,
            SettingsUpdate,
            SettingsMessages,
            SettingsAutoSend,
            SettingsEarlyMessages,
            SettingsClaudeScrollSpeed,
            SettingsCodexScrollSpeed,
            SettingsAgentAccess,
            SettingsAgentReplies,
            SettingsCodexQuestions,
            SettingsAgentContent,
            SettingsAi,
            SettingsSeconds,
            SettingsKeySource,
            SettingsKeyEnvRequired,
            SettingsOneKeySource,
            SettingsKeyCommandRequired,
            SettingsRetained,
            SettingsDefaults,
        }
        shell {
            InvalidWslPath,
            WindowsDrive,
            PwshMissing,
            WslCheckFailed,
            ChooseShell,
            ShellFolderMissing,
            ShellHomeMissing,
            NeedWslDistribution,
        }
        startup {
            WebviewRecovery,
            StartupFailed,
            PageOutdated,
            ShuttingDown,
            ScreenUnresponsive,
            Quit,
            Wait,
        }
        terminal {
            OutputSequenceMismatch,
            TerminalSizeInvalid,
            TerminalExited,
            TerminalWriteFailed,
            TerminalReadFailed,
            TerminalCloseFailed,
            TerminalStartFailed,
            TerminalMissing,
        }
        updates {
            RestartUpdateFailed,
            SaveUpdateFailed,
            UpdateDamaged,
            RestartToApply,
            UpdateDisabled,
        }
    }

    ; formatted {
        ai {
            fn ai_key_command_failed(code: i32);
            fn ai_http_status(status: i32, check: &str);
            fn ai_key_env_missing(name: &str);
            fn ai_key_rejected(status: i32);
            fn ai_env_rejected(name: &str, status: i32);
            fn ai_command_rejected(status: i32);
        }
        files {
            fn file_read_failed(path: impl Display, error: impl Display);
            fn file_preserve_failed(path: impl Display, error: impl Display);
            fn file_preserved(path: impl Display, backup: impl Display, error: impl Display);
        }
        folders {
            fn folders_save_failed(error: impl Display);
        }
        images {
            fn image_open_failed(error: impl Display);
        }
        language {
            fn language_save(error: impl Display);
        }
        layout {
            fn layout_save_failed(error: impl Display);
        }
        messages {
            fn read_messages(tab: &str);
            fn undelivered(tab: &str);
        }
        notifications {
            fn toast_live_question(tab: u32);
        }
        settings {
            fn settings_open_failed(path: impl Display, error: impl Display);
            fn settings_invalid(key: &str);
            fn settings_profile_invalid(key: &str);
            fn settings_parse_failed(line: usize, error: &str, action: &str);
            fn settings_create_failed(error: impl Display);
            fn settings_save_failed(error: impl Display);
            fn settings_read_failed(error: impl Display);
        }
        terminal {
            fn conpty_required_file(path: impl Display);
            fn conpty_missing_export(name: &str);
            fn terminal_process_close(error: impl Display);
        }
        updates {
            fn important_update(version: &str);
            fn update_process_id(pid: u32);
        }
    }
}
