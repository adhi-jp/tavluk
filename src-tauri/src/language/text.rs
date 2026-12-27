use super::Locale;
use std::fmt::Display;

macro_rules! catalog {
    ($visibility:vis enum $name:ident { $($key:ident => ($ja:literal, $en:literal)),+ $(,)? }) => {
        $visibility enum $name {
            $($key),+
        }

        impl $name {
            $visibility fn in_locale(self, locale: Locale) -> &'static str {
                match (self, locale) {
                    $(
                        (Self::$key, Locale::Ja) => $ja,
                        (Self::$key, Locale::En) => $en,
                    )+
                }
            }
        }
    };
}

catalog! {
    pub enum NotifyText {
        Usage => (
            "使い方：tavluk-notify.exe [--title タイトル] [--] 本文...",
            "Usage: tavluk-notify.exe [--title TITLE] [--] MESSAGE..."
        ),
        UseTab => ("Tavluk のタブ内で実行してください。", "Run this command in a Tavluk tab."),
        Empty => ("本文を指定してください。", "Enter a message."),
        Retry => (
            "Tavluk の起動を確認して、もう一度実行してください。",
            "Make sure Tavluk is running and try the command again."
        ),
        TitleAndMessage => ("タイトルと本文を指定してください。", "Enter a title and a message."),
        TooLong => ("通知を短くしてください。", "Shorten the message."),
        Resend => ("通知を送り直してください。", "Send the notification again."),
        Invalid => ("通知の形式を確認してください。", "Check the notification format."),
        ClosedTab => ("タブは閉じられています。", "The tab is closed."),
    }
}

catalog! {
    pub enum AgentText {
        Notice => (
            "【Tavluk からの自動の知らせ。ユーザーの発言ではありません】別のタブのエージェントから伝言が届いています。tavluk の read_tab_messages を一度呼んで確認し、返事が要るものには send_tab_message で答えてください。",
            "[Automatic notice from Tavluk, not a user message] An agent in another tab sent a message. Call read_tab_messages in tavluk once. Use send_tab_message to answer any questions."
        ),
        Exchange => ("Exchange messages (伝言)", "Exchange messages"),
        MainOnly => (
            "伝言はメインの会話から送受信してください。",
            "Use the main conversation to send and receive tab messages."
        ),
        Confirmed => ("このタブの会話を確認しました。", "Tavluk confirmed the conversation in this tab."),
        Disabled => (
            "このタブでは伝言が無効です。再試行は不要です。ユーザーが伝言を再び有効にした場合は、タブを開き直す必要があります。",
            "Messages are disabled in this tab. Do not retry. If the user enables messages again, ask them to reopen the tab."
        ),
    }
}

catalog! {
    pub(crate) enum Text {
        SendLimit => (
            "Send limit reached. Tell the user 「このタブで入力して Enter を押すと、また伝言を送れます。」",
            "Send limit reached. Tell the user “Type something in this tab and press Enter to send messages again.”"
        ),
        WebviewRecovery => (
            "WebView2 の復旧処理を登録できません",
            "Could not register the WebView2 recovery handler."
        ),
        StartupFailed => ("起動できません", "Could not start Tavluk."),
        RestartUpdateFailed => (
            "更新を開始できません。もう一度お試しください。",
            "Could not start the update. Try again."
        ),
        SaveUpdateFailed => (
            "更新の記録を保存できません。空き容量と書き込み権限を確認してください。",
            "Could not save the update record. Check free space and write permissions."
        ),
        UpdateDamaged => (
            "更新ファイルが壊れています。次の確認でダウンロードし直します。",
            "The update file is damaged. Tavluk will download it again the next time it checks for updates."
        ),
        RestartToApply => ("Tavluk を再起動すると適用します。", "Restart Tavluk to apply the update."),
        UpdateDisabled => (
            "自動更新が無効です。設定とインストール先を確認してください。",
            "Automatic updates are disabled. Check your settings and installation folder."
        ),
        GitTimeout => ("Git の処理が 15 秒以内に終了しませんでした", "Git did not finish within 15 seconds."),
        GitInvalidOutput => ("Git の出力を読み取れません", "Could not read Git output."),
        GitOutputInterrupted => ("Git の出力の読み取りが中断されました", "Reading Git output was interrupted."),
        GitOutsideWorktree => ("Git の作業ツリーではありません", "This folder is outside a Git working tree."),
        GitOutputTooLarge => ("Git の出力が大きすぎます", "Git output is too large."),
        InvalidWslPath => ("WSL のパスが不正です", "The WSL path is invalid."),
        GitInterrupted => ("Git の処理が中断されました", "The Git operation was interrupted."),
        LocalFolder => ("ローカルのフォルダーを指定してください。", "Choose a local folder."),
        FolderMissing => (
            "フォルダーが見つかりません。移動や削除をしていないか確認してください。",
            "Could not find the folder. Check whether it was moved or deleted."
        ),
        FolderRefused => (
            "このフォルダーはここから開けません。信頼できる場所なら、エクスプローラーで直接開いてください。",
            "Tavluk cannot open this folder. If you trust the location, open it directly in File Explorer."
        ),
        SupportedImage => (
            "このファイルは開けません。PNG、JPEG、WebP、GIF を指定してください。",
            "Could not open this file. Choose a PNG, JPEG, WebP, or GIF image."
        ),
        ImageHomeUnknown => (
            "ホームフォルダーを確認できません。絶対パスを指定してください。",
            "Could not find the home folder. Enter an absolute path."
        ),
        CannotList => ("一覧を取得できません。パスを入力してください。", "Could not list the files. Enter a path."),
        ImageFolderUnknown => (
            "フォルダーを確認できません。絶対パスを指定してください。",
            "Could not find the folder. Enter an absolute path."
        ),
        ImagePathRefused => (
            "開けないパスです。ローカルの画像を指定してください。",
            "Could not open this path. Choose a local image."
        ),
        ImageNotFound => (
            "画像が見つかりません。絶対パスを指定してください。",
            "Could not find the image. Enter an absolute path."
        ),
        PageOutdated => ("古いページです", "This page is out of date."),
        OutputSequenceMismatch => ("出力の受信番号が一致しません", "The terminal output sequence does not match."),
        NotRegularFile => ("通常のファイルではありません", "This path does not refer to a regular file."),
        ImageHasNoFrames => ("フレームがありません", "The image has no frames."),
        UnsupportedOrIncompleteImage => (
            "未対応の形式または書き込み途中の画像です",
            "The image is in an unsupported format or is still being written."
        ),
        ImagePixelLimit => ("画像の画素数が上限を超えています", "The image exceeds the pixel limit."),
        ImageSizeLimit => ("画像が 64 MiB を超えています", "The image exceeds 64 MiB."),
        FileChanging => ("ファイルの更新中です", "The file is being updated."),
        CheckImageFile => (
            "画像の更新または拡張子を確認してください。",
            "Check whether the image has changed and verify its file extension."
        ),
        WindowsDrive => ("Windows のドライブを指定してください", "Choose a Windows drive."),
        OpenRetry => ("開けません。もう一度試してください。", "Could not open this item. Try again."),
        OpenDefaultApp => (
            "開けません。Windows の既定のアプリを確認してください。",
            "Could not open this item. Check your default apps in Windows."
        ),
        WebLink => ("HTTP または HTTPS のリンクを指定してください。", "Enter an HTTP or HTTPS link."),
        AiConnection => (
            "AI に接続できません。接続先と通信環境を確認してください。",
            "Could not connect to the AI service. Check the endpoint and your connection."
        ),
        AiEmpty => ("AI の返答が空です。モデルと設定を確認してください。", "The AI returned an empty reply. Check the model and settings."),
        AiTimeout => (
            "AI の応答が時間内に届きません。接続先と timeout を確認してください。",
            "The AI service timed out. Check the endpoint and the timeout setting."
        ),
        AiTryKeyCommand => ("api_key_command のコマンドをターミナルで試してください。", "Try running api_key_command in a terminal."),
        AiKeyTimeout => (
            "キーの取得が時間切れです。api_key_command のコマンドをターミナルで試してください。",
            "Getting the key timed out. Try running api_key_command in a terminal."
        ),
        AiEndpointChanged => (
            "接続先が変わりました。「AI のキー」を開き直してください。",
            "The endpoint changed. Close and reopen AI key."
        ),
        AiKeyDelete => (
            "AI のキーを削除できません。ファイルの権限を確認してください。",
            "Could not delete the AI key. Check the file permissions."
        ),
        AiKeyControl => (
            "制御文字を含まないキーを入力してください。",
            "Enter a key without control characters."
        ),
        AiKeyEncrypt => (
            "AI のキーを暗号化できません。もう一度お試しください。",
            "Could not encrypt the AI key. Try again."
        ),
        AiKeySave => (
            "AI のキーを保存できません。保存先の権限を確認してください。",
            "Could not save the AI key. Check write permissions for the destination."
        ),
        AiKeyFromFile => (
            "tavluk.toml にキーの取得方法が指定されています。入力するには api_key_env と api_key_command を削除してください。",
            "tavluk.toml says where the key comes from. Remove api_key_env and api_key_command to enter a key."
        ),
        AiCheckUrl => ("notifications.ai.url を確認してください。", "Check notifications.ai.url."),
        AiNeedsHttps => (
            "AI のキーを送るには接続先を HTTPS に変更してください。",
            "Use an HTTPS endpoint to send an AI key."
        ),
        AiRedirected => ("転送先を接続先に指定してください。", "Set the endpoint to the redirect destination."),
        AiCheckAll => ("接続先、モデル、キーを確認してください。", "Check the endpoint, model, and key."),
        AiCheckEndpointModel => ("接続先とモデルを確認してください。", "Check the endpoint and model."),
        AiUnreadableReply => (
            "AI の返答を読めません。接続先を確認してください。",
            "Could not read the AI reply. Check the endpoint."
        ),
        AiCheckEndpointKey => (
            "AI の接続先とキーを確認してください。",
            "Check the AI endpoint and key."
        ),
        ToastLineCount => ("通知は 1～3 行で指定してください。", "Use one to three lines for a notification."),
        ToastDisabled => ("Windows の通知が無効です", "Windows notifications are disabled."),
        ShuttingDown => ("終了中です", "Tavluk is closing."),
        LocalPathsOnly => ("ローカルのパスだけを開けます", "Use a local path."),
        ScreenUnresponsive => (
            "画面が応答しません。終了すると、実行中のプログラムもすべて終了します。",
            "Tavluk is not responding. Closing it will end all running programs in its tabs."
        ),
        Quit => ("終了", "Quit"),
        Wait => ("待つ", "Wait"),
        InvalidLayout => ("配置の形式が無効です", "The layout format is invalid."),
        InvalidGroup => ("グループが無効です", "The group is invalid."),
        InvalidTab => ("タブの設定が無効です", "The tab settings are invalid."),
        InvalidSelection => ("選択中のタブが無効です", "The selected tab is invalid."),
        LayoutPreserveFailed => (
            "元の layout.json を退避できないため配置を保存できません。保存先を確認してください。",
            "Could not back up layout.json before saving the layout. Check the destination."
        ),
        FoldersPreserveFailed => (
            "元の folders.json を退避できないため、フォルダーの記録を保存できません。Tavluk を終了すると、前の選択に戻ります。保存先を確認してください。",
            "Could not back up folders.json before saving your folder choices. After you quit Tavluk, the earlier ones apply again. Check the destination."
        ),
        ReopenImage => (
            "画像を開き直し、拡張子を確認してください。",
            "Reopen the image and check its file extension."
        ),
        Images => ("画像", "Images"),
        PickImage => ("画像を選ぶ", "Choose an image"),
        PickFolder => ("フォルダーを選ぶ", "Choose a folder"),
        PwshMissing => (
            "pwsh.exe が見つかりません。Windows PowerShell を選んでください。",
            "Could not find pwsh.exe. Choose Windows PowerShell."
        ),
        WslCheckFailed => (
            "WSL を確認できません。ディストリビューションと開始フォルダーを確認してください。",
            "Could not check WSL. Check the distribution and starting folder."
        ),
        ChooseShell => ("シェルを選び直してください。", "Choose a shell again."),
        ShellFolderMissing => (
            "開始フォルダーが見つかりません。絶対パスか、~/dev のようなホームからのパスを入力してください。",
            "Could not find the starting folder. Enter an absolute path or a path from your home folder, such as ~/dev."
        ),
        ReportedFolderRefused => (
            "ローカルのフォルダーか確認できないため、開きません。信頼できる場所なら、パスを入力し直してください。",
            "Could not confirm that this folder is local. If you trust the location, type its path."
        ),
        ShellHomeMissing => ("ホームフォルダーが見つかりません", "Could not find the home folder."),
        NeedWslDistribution => (
            "WSL を確認できません。ディストリビューションを指定して開始してください。",
            "Could not find the WSL distribution. Specify a distribution and start the tab again."
        ),
        TerminalSizeInvalid => ("端末サイズが不正です", "The terminal size is invalid."),
        TerminalExited => ("端末は終了しました", "The terminal has exited."),
        TerminalWriteFailed => ("端末への書き込みに失敗しました", "Could not write to the terminal."),
        TerminalReadFailed => ("端末の読み取りに失敗しました", "Could not read from the terminal."),
        TerminalCloseFailed => ("端末の終了に失敗しました", "Could not close the terminal."),
        TerminalStartFailed => ("この端末は開始できません", "Could not start this terminal."),
        TerminalMissing => ("端末が見つかりません", "Could not find the terminal."),
        SettingsHeader => (
            "Tavluk 設定   行頭の # を外して保存すると反映されます。",
            "Tavluk settings. Remove the leading # and save to apply a setting."
        ),
        SettingsDirectory => (
            "ホーム、~/dev のようなホームからのパス、Windows の絶対パス、または WSL の / から始まるパス",
            "Home folder, a path from it such as ~/dev, an absolute Windows path, or a WSL path starting with /"
        ),
        SettingsProfiles => (
            "「新しいタブ」の横のメニューに加える。必須は name だけ",
            "Add to the menu beside New tab. Only name is required"
        ),
        SettingsKeys => (
            "空文字にすると割り当てなし。書き方は利用手順を参照",
            "An empty text removes the key. See the user guide for the format"
        ),
        SettingsUpdate => (
            "更新を自動でダウンロードし、次の起動時に適用",
            "Download updates automatically and apply them the next time Tavluk starts"
        ),
        SettingsMessages => (
            "別のタブのエージェントとの伝言。group（同じグループ）/ all（全タブ）/ off。新しいタブから反映。届いた側が自動で動き出し、その分の料金がかかる",
            "Messages between agents in different tabs. group (same group), all (all tabs), or off. Applies to new tabs. Receiving agents start a billable turn automatically."
        ),
        SettingsAutoSend => (
            "頼まれなくても、必要ならエージェントが自分から伝言を送る。false なら頼まれたときだけ。新しいタブから反映",
            "Let agents send messages when they need to. With false, they send only when asked. Applies to new tabs."
        ),
        SettingsAgentContent => (
            "返答・質問・承認の内容を通知に入れる。新しいタブから反映",
            "Include answers, questions, and approval requests in notifications. Applies to new tabs."
        ),
        SettingsAi => (
            "完了時に返答を下記の接続先に送り、通知文を生成する",
            "Send the final answer of a finished turn to this endpoint to write the notification"
        ),
        SettingsSeconds => ("秒", "Seconds"),
        SettingsKeySource => (
            "「AI のキー」で入力する代わりに、どちらか一方を指定",
            "Set one of these two options as an alternative to entering the key in AI key"
        ),
        SettingsKeyEnvRequired => (
            "tavluk.toml の notifications.ai.api_key_env に環境変数名を指定してください。",
            "Set notifications.ai.api_key_env to an environment variable name in tavluk.toml."
        ),
        SettingsOneKeySource => (
            "tavluk.toml の notifications.ai.api_key_command と api_key_env はどちらか一方を指定してください。",
            "Set only one of notifications.ai.api_key_command and notifications.ai.api_key_env in tavluk.toml."
        ),
        SettingsKeyCommandRequired => (
            "tavluk.toml の notifications.ai.api_key_command にプログラム名と引数を配列で指定してください。",
            "Set notifications.ai.api_key_command to an array containing the program name and arguments in tavluk.toml."
        ),
        SettingsRetained => ("現在の設定を使い続けます。", "Tavluk will keep using the current settings."),
        SettingsDefaults => (
            "自動更新を停止し、ほかは既定値を使います。",
            "Tavluk will pause automatic updates and use the defaults for other settings."
        ),
    }
}

impl Text {
    pub(crate) fn get(self) -> &'static str {
        self.in_locale(Locale::current())
    }
}

macro_rules! formatted {
    ($($function:ident($($arg:ident: $ty:ty),+) => ($ja:literal, $en:literal)),+ $(,)?) => {
        $(
            pub(crate) fn $function(locale: Locale, $($arg: $ty),+) -> String {
                match locale {
                    Locale::Ja => format!($ja, $($arg),+),
                    Locale::En => format!($en, $($arg),+),
                }
            }
        )+
    };
}

formatted! {
    read_messages(tab: &str) => (
        "タブ「{}」を開き、「Tavluk の伝言を確認して」と入力してください。",
        "Open the tab ‘{}’ and type ‘Check the Tavluk tab messages’."
    ),
    undelivered(tab: &str) => (
        "タブ「{}」に伝言が届きませんでした。送り先を確認してください。",
        "Your message did not reach the tab ‘{}’. Check the recipient."
    ),
    language_save(error: impl Display) => (
        "表示言語を保存できません。空き容量と書き込み権限を確認してください。({})",
        "Could not save the display language. Check free space and write permissions. ({})"
    ),
    file_read_failed(path: impl Display, error: impl Display) => (
        "{} を読めません。ファイルと権限を確認してください。({})",
        "Could not read {}. Check the file and its permissions. ({})"
    ),
    file_preserve_failed(path: impl Display, error: impl Display) => (
        "{} を退避できません。権限を確認してください。({})",
        "Could not back up {}. Check its permissions. ({})"
    ),
    file_preserved(path: impl Display, backup: impl Display, error: impl Display) => (
        "{} を読めないため {} に退避しました。内容を確認してください。({})",
        "Could not read {}. Check the backup at {}. ({})"
    ),
    important_update(version: &str) => ("重要な更新 {}", "Important update {}"),
    image_open_failed(error: impl Display) => (
        "画像を開けません。形式とサイズを確認してください。({})",
        "Could not open the image. Check the format and size. ({})"
    ),
    ai_key_command_failed(code: i32) => (
        "キーを取得できません（終了コード {}）。api_key_command のコマンドをターミナルで試してください。",
        "Could not get the key (exit code {}). Try running api_key_command in a terminal."
    ),
    ai_http_status(status: i32, check: &str) => (
        "AI の接続先が {} を返しました。{}",
        "The AI endpoint returned HTTP {}. {}"
    ),
    ai_key_env_missing(name: &str) => (
        "環境変数 {} に AI のキーを設定してください。",
        "Set the AI key in the {} environment variable."
    ),
    ai_key_rejected(status: i32) => (
        "通知の一覧で「AI のキー」を確認してください（HTTP {}）。",
        "Check AI key in the notifications list (HTTP {})."
    ),
    ai_env_rejected(name: &str, status: i32) => (
        "環境変数 {} のキーを確認してください（HTTP {}）。",
        "Check the key in the {} environment variable (HTTP {})."
    ),
    ai_command_rejected(status: i32) => (
        "api_key_command が返すキーを確認してください（HTTP {}）。",
        "Check the key returned by api_key_command (HTTP {})."
    ),
    settings_open_failed(path: impl Display, error: impl Display) => (
        "設定を開けません。{} をエディターで開いてください。({})",
        "Could not open settings. Open {} in an editor. ({})"
    ),
    layout_save_failed(error: impl Display) => (
        "配置を保存できません。空き容量と書き込み権限を確認してください。({})",
        "Could not save the layout. Check free space and write permissions. ({})"
    ),
    folders_save_failed(error: impl Display) => (
        "フォルダーの記録を保存できません。Tavluk を終了すると、前の選択に戻ります。空き容量と書き込み権限を確認してください。({})",
        "Could not save your folder choices. After you quit Tavluk, the earlier ones apply again. Check free space and write permissions. ({})"
    ),
    settings_invalid(key: &str) => (
        "tavluk.toml の {} が無効です。設定例に合わせて修正してください。既定値を使います。",
        "{} is invalid in tavluk.toml. Check the settings example. Tavluk will use the default."
    ),
    settings_profile_invalid(key: &str) => (
        "tavluk.toml の {} が無効です。設定例に合わせて修正してください。このプロファイルは表示しません。",
        "{} is invalid in tavluk.toml. Check the settings example. Tavluk will skip this profile."
    ),
    settings_parse_failed(line: usize, error: &str, action: &str) => (
        "tavluk.toml の {} 行目（{}）の書式を修正してください。{}",
        "Fix the format on line {} of tavluk.toml ({}). {}"
    ),
    settings_create_failed(error: impl Display) => (
        "tavluk.toml を作成できません。保存先の権限を確認してください。({})",
        "Could not create tavluk.toml. Check write permissions for the destination. ({})"
    ),
    settings_save_failed(error: impl Display) => (
        "tavluk.toml を保存できません。ほかのプログラムが使用中でないか、書き込めるかを確認してください。({})",
        "Could not save tavluk.toml. Check that no other program uses it and that you may write to it. ({})"
    ),
    settings_read_failed(error: impl Display) => (
        "tavluk.toml を読めません。ファイルと権限を確認してください。({})",
        "Could not read tavluk.toml. Check the file and its permissions. ({})"
    ),
    conpty_required_file(path: impl Display) => (
        "端末に必要なファイルが見つかりません: {}",
        "The terminal needs a file that could not be found: {}"
    ),
    conpty_missing_export(name: &str) => ("conpty.dll: {} がありません", "conpty.dll is missing the {} export"),
    terminal_process_close(error: impl Display) => ("プロセスの終了に失敗しました: {}", "Could not stop the process: {}"),
}
