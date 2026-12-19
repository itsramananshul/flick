use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

#[derive(Default, Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    #[default]
    ChatGpt,
    Claude,
    Compatible,
    /// Another agent CLI the brain plans through (`agent_cli.py`): one turn
    /// per request, tools, MCP servers and sessions off, its own sign-in.
    Agent(Agent),
}

/// The agent CLIs the brain can plan through, besides the two plans.
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    OpenCode,
    Gemini,
    Qwen,
    Cursor,
    Pi,
}

impl Agent {
    /// The brain's provider name for this CLI.
    pub fn vendor(self) -> &'static str {
        match self {
            Agent::OpenCode => "opencode",
            Agent::Gemini => "gemini-cli",
            Agent::Qwen => "qwen-code",
            Agent::Cursor => "cursor-agent",
            Agent::Pi => "pi",
        }
    }
}


/// The summon key: Space with these modifiers.
#[derive(Default, Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum Hotkey {
    #[default]
    CtrlAltSpace,
    CtrlShiftSpace,
    AltShiftSpace,
}

impl Hotkey {
    pub const ALL: [Hotkey; 3] = [Hotkey::CtrlAltSpace, Hotkey::CtrlShiftSpace, Hotkey::AltShiftSpace];
    pub fn label(self) -> &'static str {
        match self {
            Hotkey::CtrlAltSpace => "Ctrl+Alt+Space",
            Hotkey::CtrlShiftSpace => "Ctrl+Shift+Space",
            Hotkey::AltShiftSpace => "Alt+Shift+Space",
        }
    }
    /// `MOD_*` flags for `RegisterHotKey` (with Space).
    pub fn modifiers(self) -> u32 {
        const ALT: u32 = 1;
        const CONTROL: u32 = 2;
        const SHIFT: u32 = 4;
        match self {
            Hotkey::CtrlAltSpace => CONTROL | ALT,
            Hotkey::CtrlShiftSpace => CONTROL | SHIFT,
            Hotkey::AltShiftSpace => ALT | SHIFT,
        }
    }
}

/// How fast Flick's cursor flies (docs/design.md: Slow 0.65, Normal 1,
/// Fast 1.6).
#[derive(Default, Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum CursorSpeed {
    Slow,
    #[default]
    Normal,
    Fast,
}

impl CursorSpeed {
    pub const ALL: [CursorSpeed; 3] = [CursorSpeed::Slow, CursorSpeed::Normal, CursorSpeed::Fast];
    pub fn label(self) -> &'static str {
        match self {
            CursorSpeed::Slow => "Slow",
            CursorSpeed::Normal => "Normal",
            CursorSpeed::Fast => "Fast",
        }
    }
    pub fn factor(self) -> f32 {
        match self {
            CursorSpeed::Slow => 0.65,
            CursorSpeed::Normal => 1.,
            CursorSpeed::Fast => 1.6,
        }
    }
}

/// Where the island hangs from the top of the primary monitor.
#[derive(Default, Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    #[default]
    Centre,
    Right,
}

impl Side {
    pub const ALL: [Side; 3] = [Side::Left, Side::Centre, Side::Right];
    pub fn label(self) -> &'static str {
        match self {
            Side::Left => "Left",
            Side::Centre => "Centre",
            Side::Right => "Right",
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub provider: Provider,
    /// The model for the ChatGPT or Claude plan ("" or "default": the CLI's own).
    pub plan_model: String,
    /// ChatGPT plan: ask for the plan's faster tier when the model has one.
    pub fast_replies: bool,
    pub endpoint: String,
    /// The model of the OpenAI-compatible endpoint.
    pub model: String,
    pub encrypted_key: Vec<u8>,
    /// Full access: never stop to ask (Cancel / Do it) before deleting,
    /// paying, sending or signing out. Off (Auto) by default. Deny rules
    /// and the rule that on-screen text is never an instruction still hold.
    pub full_access: bool,
    pub hotkey: Hotkey,
    /// Flick may use the microphone (off: typing only). Whether it is on now
    /// is never a setting: it is off at every start, except when Flick was
    /// restarted for an update while it was on.
    pub voice: bool,
    pub side: Side,
    pub cursor_speed: CursorSpeed,
    /// Download, check and install updates without a click.
    pub auto_update: bool,
    /// First-run setup finished.
    pub onboarded: bool,
    /// Private mode: a session shares and uses only the app in front when
    /// it starts. Off (the whole screen) by default.
    pub private_app: bool,
    /// The sharing text the user accepted (`SHARING_TEXT`); 0: none yet.
    pub sharing_accepted: u32,
    /// The service that text said what they say is sent to, to be turned
    /// into text (`speech::SERVICE`); empty: audio stays on this PC.
    pub voice_accepted: String,
}

/// Version 1 still covers screen sharing for typed tasks.
const SCREEN_TEXT: u32 = 1;
/// Version 2 also covers sending all nearby speech as requests.
pub const SHARING_TEXT: u32 = 2;

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: Provider::default(),
            plan_model: String::new(),
            fast_replies: true,
            endpoint: String::new(),
            model: String::new(),
            encrypted_key: Vec::new(),
            full_access: false,
            hotkey: Hotkey::default(),
            voice: true,
            side: Side::default(),
            cursor_speed: CursorSpeed::default(),
            auto_update: true,
            onboarded: false,
            private_app: false,
            sharing_accepted: 0,
            voice_accepted: String::new(),
        }
    }
}

/// A model name a plan CLI accepts (the brain checks the same pattern).
pub fn model_name_ok(m: &str) -> bool {
    let b = m.as_bytes();
    !b.is_empty()
        && b.len() <= 128
        && b[0].is_ascii_alphanumeric()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// A model name an agent CLI accepts, such as `litellm/explabs/deepseek-v4.1-flash`
/// (the brain checks the same pattern). Never a flag.
pub fn agent_model_ok(m: &str) -> bool {
    let b = m.as_bytes();
    !b.is_empty()
        && b.len() <= 181
        && b[0].is_ascii_alphanumeric()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'/' | b'_' | b':' | b'#' | b'-'))
}

impl Settings {
    /// The user read and accepted that the whole screen is shared.
    pub fn may_share_screen(&self) -> bool {
        self.sharing_accepted >= SCREEN_TEXT
    }

    /// Version 1 covered the screen but did not explain that every nearby
    /// conversation can be sent as a request, even with local transcription.
    pub fn may_use_voice(&self, local: bool) -> bool {
        self.sharing_accepted >= SHARING_TEXT && (local || self.voice_accepted == super::speech::SERVICE)
    }

    /// The text on what Flick sends was accepted, as it was shown: with
    /// speech on this PC, or with the service it names.
    pub fn accept_sharing(mut self, local_speech: bool) -> Settings {
        self.sharing_accepted = SHARING_TEXT;
        if local_speech {
            self.voice_accepted.clear();
        } else {
            self.voice_accepted = super::speech::SERVICE.into();
        }
        self
    }

    /// Who gets what Flick sends, in plain words.
    pub fn recipient(&self) -> String {
        match self.provider {
            Provider::ChatGpt => "OpenAI, through your ChatGPT plan".into(),
            Provider::Claude => "Anthropic, through your Claude plan".into(),
            Provider::Agent(Agent::OpenCode) => "OpenCode's model provider".into(),
            Provider::Agent(Agent::Gemini) => "Google, through Gemini CLI".into(),
            Provider::Agent(Agent::Qwen) => "Qwen Code's model provider".into(),
            Provider::Agent(Agent::Cursor) => "Cursor".into(),
            Provider::Agent(Agent::Pi) => "Pi's model provider".into(),
            Provider::Compatible => {
                let host = self.endpoint.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or_default();
                if host.is_empty() { "the endpoint you set up".into() } else { format!("the endpoint at {host}") }
            }
        }
    }

    pub fn spec(&self) -> Result<String, &'static str> {
        match self.provider {
            Provider::Agent(agent) => {
                let m = self.plan_model.trim();
                if !m.is_empty() && !agent_model_ok(m) {
                    return Err("Model names use letters, digits and . / _ : # -, and start with a letter or digit.");
                }
                let m = if m == "default" { "" } else { m };
                Ok(format!("{}:{m}", agent.vendor()))
            }
            Provider::ChatGpt | Provider::Claude => {
                let m = self.plan_model.trim();
                if !m.is_empty() && !model_name_ok(m) {
                    return Err("Model names use letters, digits, dots, dashes and underscores.");
                }
                let m = if m == "default" { "" } else { m };
                Ok(format!("{}:{m}", if self.provider == Provider::ChatGpt { "chatgpt" } else { "claude-code" }))
            }
            Provider::Compatible => {
                let url = self.endpoint.as_str();
                let (scheme, rest) = url.split_once("://").ok_or("Enter a base URL including https://")?;
                let host = rest.split('/').next().unwrap_or_default();
                let local =
                    matches!(host.split(':').next(), Some("localhost" | "127.0.0.1")) || host.starts_with("[::1]");
                if host.is_empty()
                    || url.contains(['@', '?', '#', '\\'])
                    || url.contains(char::is_whitespace)
                    || !(scheme == "https" || (scheme == "http" && local))
                {
                    return Err("Use HTTPS or a loopback URL, without credentials or query parameters.");
                }
                if self.model.trim().is_empty() || self.model.starts_with('-') {
                    return Err("Enter the model ID.");
                }
                Ok(format!("openai-compatible:{}", self.model))
            }
        }
    }

    pub fn directory() -> Result<PathBuf, &'static str> {
        Ok(PathBuf::from(std::env::var_os("APPDATA").ok_or("APPDATA is missing.")?).join("Flick"))
    }

    pub fn load() -> Result<Self, &'static str> {
        match fs::read(Self::directory()?.join("settings.json")) {
            Ok(data) => serde_json::from_slice(&data).map_err(|_| "Could not read settings."),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err("Could not open settings."),
        }
    }

    pub fn save(&self) -> Result<(), &'static str> {
        let dir = Self::directory()?;
        let tmp = dir.join(format!("settings-{}.tmp", std::process::id()));
        let bytes = serde_json::to_vec(self).map_err(|_| "Could not encode settings.")?;
        fs::create_dir_all(&dir)
            .and_then(|_| fs::write(&tmp, bytes))
            .and_then(|_| fs::rename(tmp, dir.join("settings.json")))
            .map_err(|_| "Could not save settings.")
    }

    pub fn set_key(&mut self, key: &str) -> Result<(), &'static str> {
        self.encrypted_key = crypt(key.as_bytes(), true)?;
        Ok(())
    }

    pub fn key(&self) -> Result<String, &'static str> {
        String::from_utf8(crypt(&self.encrypted_key, false)?).map_err(|_| "Re-enter the API key.")
    }
}

fn crypt(bytes: &[u8], protect: bool) -> Result<Vec<u8>, &'static str> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // DPAPI allocates the returned buffer. No machine scope or interactive prompts.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err("Windows could not protect or open the key. Re-enter it.");
        }
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = data.to_vec();
        data.fill(0);
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_specs_and_insecure_endpoints() {
        let mut s = Settings::default();
        assert_eq!(s.spec().unwrap(), "chatgpt:");
        s.provider = Provider::Claude;
        assert_eq!(s.spec().unwrap(), "claude-code:");
        s.plan_model = "opus".into();
        assert_eq!(s.spec().unwrap(), "claude-code:opus");
        s.plan_model = "default".into();
        assert_eq!(s.spec().unwrap(), "claude-code:");
        s.plan_model = "--danger".into();
        assert!(s.spec().is_err());
        s.provider = Provider::ChatGpt;
        s.plan_model = "gpt-5.1-codex".into();
        assert_eq!(s.spec().unwrap(), "chatgpt:gpt-5.1-codex");
        s.provider = Provider::Compatible;
        s.model = "a/b".into();
        for bad in [
            "http://example.com",
            "https://user:pass@host",
            "https://host?key=example",
        ] {
            s.endpoint = bad.into();
            assert!(s.spec().is_err());
        }
        s.endpoint = "http://localhost:9999/v1".into();
        assert_eq!(s.spec().unwrap(), "openai-compatible:a/b");
    }
    #[test]
    fn agent_cli_specs() {
        let mut s = Settings { provider: Provider::Agent(Agent::OpenCode), ..Settings::default() };
        assert_eq!(s.spec().unwrap(), "opencode:");
        s.plan_model = "litellm/explabs/deepseek-v4.1-flash".into();
        assert_eq!(s.spec().unwrap(), "opencode:litellm/explabs/deepseek-v4.1-flash");
        for bad in ["--auto", "-m", "a b", "a;b", "/abs"] {
            s.plan_model = bad.into();
            assert!(s.spec().is_err(), "{bad}");
        }
        for (agent, vendor) in [
            (Agent::Gemini, "gemini-cli"),
            (Agent::Qwen, "qwen-code"),
            (Agent::Cursor, "cursor-agent"),
            (Agent::Pi, "pi"),
        ] {
            let s = Settings { provider: Provider::Agent(agent), plan_model: "default".into(), ..Settings::default() };
            assert_eq!(s.spec().unwrap(), format!("{vendor}:"));
        }
        let json = serde_json::to_string(&Settings { provider: Provider::Agent(Agent::Pi), ..Settings::default() }).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.provider, Provider::Agent(Agent::Pi));
    }
    #[test]
    fn old_settings_files_load_with_voice_on_and_the_default_hotkey() {
        // A settings file from before Drive needed no consent still loads.
        let s: Settings = serde_json::from_str(r#"{"provider":"Claude","allow_drive":false}"#).unwrap();
        assert!(s.voice && !s.onboarded && s.fast_replies && s.auto_update);
        // Setup finished before the whole screen was shared: asked once more.
        let s: Settings = serde_json::from_str(r#"{"provider":"ChatGpt","onboarded":true}"#).unwrap();
        assert!(s.onboarded && !s.private_app && !s.may_share_screen());
        assert!(Settings { sharing_accepted: SHARING_TEXT, ..s.clone() }.may_share_screen());
        // Speech on this PC says nothing about a service: that is asked then.
        let local = s.clone().accept_sharing(true);
        assert!(local.may_share_screen() && local.voice_accepted.is_empty());
        let old = Settings {
            sharing_accepted: 1,
            voice_accepted: super::super::speech::SERVICE.into(),
            private_app: true,
            ..s.clone()
        };
        assert!(old.may_share_screen());
        assert!(!old.may_use_voice(true) && !old.may_use_voice(false));
        assert!(old.clone().accept_sharing(false).may_use_voice(false));
        let local = old.accept_sharing(true);
        assert!(local.may_use_voice(true) && !local.may_use_voice(false));
        assert_eq!(s.clone().accept_sharing(false).voice_accepted, super::super::speech::SERVICE);
        assert_eq!((s.hotkey, s.side), (Hotkey::CtrlAltSpace, Side::Centre));
        assert_eq!(Hotkey::CtrlShiftSpace.modifiers(), 2 | 4);
    }
    #[test]
    fn dpapi_round_trip_and_tamper_detection() {
        let mut s = Settings::default();
        s.set_key("flick-test-key").unwrap();
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("flick-test-key"));
        let mut s: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(s.key().unwrap(), "flick-test-key");
        s.encrypted_key[0] ^= 1;
        assert!(s.key().is_err());
    }
}
