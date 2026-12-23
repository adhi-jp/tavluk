use std::{
    thread,
    time::{Duration, Instant},
};
use tavluk_lib::notify::Notifications;
use windows::{UI::Notifications::ToastNotificationManager, core::HSTRING};

fn wait_for(id: &str, expected: Option<&str>) {
    let start = Instant::now();
    let history = ToastNotificationManager::History().unwrap();
    loop {
        let list = history.GetHistoryWithId(&HSTRING::from(id)).unwrap();
        if expected.is_none() && list.Size().unwrap() == 0 {
            return;
        }
        if let Some(label) = expected
            && list.Size().unwrap() == 1
        {
            let toast = list.GetAt(0).unwrap();
            let text = toast
                .Content()
                .unwrap()
                .GetElementsByTagName(windows::core::h!("text"))
                .unwrap();
            assert_eq!(text.Length().unwrap(), 2);
            assert_eq!(
                text.Item(0).unwrap().InnerText().unwrap().to_string(),
                "猫 <&>"
            );
            if text.Item(1).unwrap().InnerText().unwrap() == label {
                return;
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "history did not update"
        );
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn windows_toast_history_replacement_removal_and_cleanup() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let mut app = Notifications::new(&tmp.path().canonicalize().unwrap(), true);
    app.show(5, "猫 <&>", "質問", |_| {}, || {}).unwrap();
    wait_for(app.id(), Some("質問"));
    app.show(5, "猫 <&>", "完了", |_| {}, || {}).unwrap();
    wait_for(app.id(), Some("完了"));
    app.remove(5).unwrap();
    wait_for(app.id(), None);
    app.show(6, "猫 <&>", "質問", |_| {}, || {}).unwrap();
    wait_for(app.id(), Some("質問"));
    app.clear();
    wait_for(app.id(), None);
}
