use super::test_data;
use std::{
    thread,
    time::{Duration, Instant},
};
use windows::{UI::Notifications::ToastNotificationManager, core::HSTRING};

pub(super) static STRINGS: test_data::Strings =
    test_data::Strings::new(include_str!("notify.json"));

pub(super) fn wait_for(id: &str, expected: &[(&str, &str, &[String])]) {
    let start = Instant::now();
    let history = ToastNotificationManager::History().unwrap();
    loop {
        let list = history.GetHistoryWithId(&HSTRING::from(id)).unwrap();
        let size = list.Size().unwrap();
        if size as usize == expected.len()
            && (0..size).all(|i| {
                let toast = list.GetAt(i).unwrap();
                let group = toast.Group().unwrap().to_string();
                let tag = toast.Tag().unwrap().to_string();
                let Some((_, _, lines)) =
                    expected.iter().find(|(g, t, _)| *g == group && *t == tag)
                else {
                    return false;
                };
                let text = toast
                    .Content()
                    .unwrap()
                    .GetElementsByTagName(windows::core::h!("text"))
                    .unwrap();
                let actual: Vec<_> = (0..text.Length().unwrap())
                    .map(|i| text.Item(i).unwrap().InnerText().unwrap().to_string())
                    .collect();
                actual == *lines
            })
        {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{}",
            STRINGS.get("history_timeout")
        );
        thread::sleep(Duration::from_millis(100));
    }
}
