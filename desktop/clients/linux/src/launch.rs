use flick_client_core::{
    backend::{Launcher, Opened},
    privacy::TargetBinding,
};
use std::process::{Command, Stdio};

pub struct Desktop;
fn launch(kind: &str, value: &str, target: Option<TargetBinding>) -> Result<(), String> {
    if target.is_some() {
        return Err("off_target_app".into());
    }
    let status = Command::new("/usr/bin/python3")
        .args(["-I", "-c", include_str!("launch.py"), kind, value])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| "open_failed")?;
    match status.code() {
        Some(0) => Ok(()),
        Some(3) => Err("open_not_found".into()),
        _ => Err("open_failed".into()),
    }
}
impl Launcher for Desktop {
    fn open(&mut self, name: &str, t: Option<TargetBinding>) -> Result<Opened, String> {
        launch("app", name, t)?;
        Ok(Opened {
            name: name.into(),
            already: false,
        })
    }
    fn open_link(&mut self, url: &str, t: Option<TargetBinding>) -> Result<(), String> {
        launch("link", url, t)
    }
}
