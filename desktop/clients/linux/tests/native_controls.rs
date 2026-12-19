//! Use the same private display and fixture as the Xvfb integration test.
#![cfg(target_os = "linux")]

use flick_linux::atspi::{PRESS_ACTIONS, Source};
use flick_linux::atspi_dbus::DbusSource;

#[test]
fn a_hidden_menu_and_an_exact_range_value() {
    if std::env::var("FLICK_LINUX_E2E").as_deref() != Ok("1") {
        return;
    }
    let path = std::env::var("FLICK_FIXTURE_STATUS").unwrap();
    let read = || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();
    let pid = read()["pid"].as_u64().unwrap() as u32;
    let mut bus = DbusSource::connect().unwrap();
    let list = bus.commands(pid).unwrap();
    let (_, command) = list
        .iter()
        .find(|(e, _)| e.path == ["Tools", "Count"])
        .expect("hidden command");
    bus.do_action(command, &PRESS_ACTIONS).unwrap();
    let mut todo: Vec<_> = bus
        .apps()
        .unwrap()
        .into_iter()
        .filter(|app| bus.pid(&app.bus) == Some(pid))
        .collect();
    let slider = loop {
        let obj = todo.pop().expect("slider");
        let info = bus.info(&obj).unwrap();
        if info.role_name == "slider" {
            break obj;
        }
        if !info.secure() {
            todo.extend(bus.children(&obj).unwrap())
        }
    };
    assert_eq!(bus.set_range(&slider, "35 %").unwrap(), "45 (it runs from 10 to 110)");
    assert!(bus.set_range(&slider, "111").is_err());
    assert_eq!(read()["count"], 1);
    assert_eq!(read()["level"], 45);
}
