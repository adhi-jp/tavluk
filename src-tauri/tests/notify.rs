use std::{
    thread,
    time::{Duration, Instant},
};
use tavluk_lib::notify::Notifications;
use windows::{UI::Notifications::ToastNotificationManager, core::HSTRING};

fn wait_for(id: &str, expected: Option<&[String]>) {
    let start = Instant::now();
    let history = ToastNotificationManager::History().unwrap();
    loop {
        let list = history.GetHistoryWithId(&HSTRING::from(id)).unwrap();
        if expected.is_none() && list.Size().unwrap() == 0 {
            return;
        }
        if let Some(lines) = expected
            && list.Size().unwrap() == 1
        {
            let toast = list.GetAt(0).unwrap();
            let text = toast
                .Content()
                .unwrap()
                .GetElementsByTagName(windows::core::h!("text"))
                .unwrap();
            let actual: Vec<_> = (0..text.Length().unwrap())
                .map(|i| text.Item(i).unwrap().InnerText().unwrap().to_string())
                .collect();
            if actual == lines {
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
    let mut app = Notifications::new(
        &tmp.path().canonicalize().unwrap(),
        true,
        "app.adhi.toasttest",
    );
    assert!(app.id().starts_with("app.adhi.toasttest.test."));
    let question = ["猫 <&>".into(), "質問".into(), "犬 <&>".into()];
    let done = ["猫 <&>".into(), "完了".into()];
    app.show(5, &question, |_| {}, || {}).unwrap();
    wait_for(app.id(), Some(&question));
    app.show(5, &done, |_| {}, || {}).unwrap();
    wait_for(app.id(), Some(&done));
    app.remove(5).unwrap();
    wait_for(app.id(), None);
    app.show(6, &question[..2], |_| {}, || {}).unwrap();
    wait_for(app.id(), Some(&question[..2]));
    app.clear();
    wait_for(app.id(), None);
}
