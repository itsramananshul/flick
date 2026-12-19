//! What first-run setup and Settings share (docs/design.md): the scan for
//! agent CLIs, the two plan cards, the rows for every other agent found, the
//! model choice and the mode. Painted with a `Palette`, so the white setup
//! card and the black Settings draw the same pieces.
//!
//! The scan finds each CLI on PATH and in the folders per-user installers
//! use, then asks its own status command and `--version` (`detect.rs`);
//! credential files are never read.

use super::{
    detect::{self, Found, Status},
    field::Field,
    models::{self, ModelOption, State as ListState},
    gfx::{Canvas, Gfx, Rect},
    link,
    settings::{Agent, CursorSpeed, Provider, Settings, Side, agent_model_ok, model_name_ok},
    style,
    widgets::{self, Palette},
};
use std::{
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};
use windows::core::Result;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Cli(usize),
    Plan(Provider),
    /// Setup: show or hide the endpoint fields.
    Manual,
    Speed(usize),
    /// Settings: a page in the sidebar.
    Nav(usize),
    /// Settings: save the endpoint fields.
    SaveEndpoint,
    Skip,
    /// A row of the model list: 0 is Default, then the shown models.
    Model(usize),
    /// "Other…": type a name that is not listed.
    CustomModel,
    /// The model list could not be had: ask again.
    RetryModels,
    /// Settings: the ChatGPT plan's faster tier.
    FastReplies,
    Field(usize),
    Access(bool),
    /// Share one app (Private mode) or the whole screen.
    Private(bool),
    Hotkey(usize),
    Voice,
    Side(usize),
    Rescan,
    MicSettings,
    /// Settings > Updates.
    CheckUpdates,
    /// Settings > Voice: download the on-device speech model.
    DownloadSpeech,
    InstallUpdate,
    AutoUpdate,
    /// Settings > Link.
    Link(link::Act),
    Back,
    Next,
}

pub type Hits = Vec<(Rect, Hit)>;

/// Every known CLI checked at once; each result lands as soon as it is back.
pub struct Scan {
    found: Vec<Option<Found>>,
    rx: Option<Receiver<(usize, Found)>>,
}

impl Scan {
    /// Tests: nothing scanned, nothing running.
    #[cfg(test)]
    pub fn start_empty() -> Self {
        Self { found: vec![None; detect::CLIS.len()], rx: None }
    }

    pub fn start() -> Self {
        let (tx, rx) = channel();
        for i in 0..detect::CLIS.len() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send((i, detect::scan(&detect::CLIS[i])));
            });
        }
        Self { found: vec![None; detect::CLIS.len()], rx: Some(rx) }
    }

    /// Take finished results; true when something changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        let mut changed = false;
        for (i, f) in rx.try_iter() {
            self.found[i] = Some(f);
            changed = true;
        }
        if self.found.iter().all(Option::is_some) {
            self.rx = None;
            changed = true;
        }
        changed
    }

    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }

    /// Wait for every answer (stills).
    pub fn wait(&mut self, limit: Duration) {
        let end = Instant::now() + limit;
        while self.busy() && Instant::now() < end {
            self.poll();
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn get(&self, i: usize) -> Option<&Found> {
        self.found[i].as_ref()
    }

    pub fn present(&self, i: usize) -> bool {
        self.get(i).is_some_and(|f| f.status.found())
    }
}

/// The plan cards' providers: every other CLI that drives a task is a row.
fn plan_card(p: Option<Provider>) -> bool {
    matches!(p, Some(Provider::ChatGpt | Provider::Claude))
}

/// An agent row's one line (the Mac's words, AgentAccounts.swift).
fn agent_line(a: Agent) -> &'static str {
    match a {
        Agent::OpenCode => "Whatever model OpenCode is set up with. Tools stay off.",
        Agent::Pi => "Pi's own sign-in. Tools, extensions and sessions stay off.",
        Agent::Gemini => "Your Google sign-in through Gemini CLI, in plan mode.",
        Agent::Qwen => "Your Qwen sign-in through Qwen Code, in plan mode.",
        Agent::Cursor => "Your Cursor plan, read-only ask mode. Sees the element list, not the screen.",
    }
}

pub fn mono(id: &str) -> &'static str {
    match id {
        "codex" => "Cx",
        "claude" => "Cl",
        "opencode" => "Oc",
        "gemini" => "G",
        "cursor" => "Cu",
        "qwen" => "Q",
        "pi" => "Pi",
        "aider" => "Ai",
        "antigravity" => "Ag",
        "copilot" => "Gh",
        "goose" => "Go",
        "amp" => "Am",
        "crush" => "Cr",
        _ => "?",
    }
}

pub const URL: usize = 0;
pub const MODEL: usize = 1;
pub const KEY: usize = 2;
pub const CUSTOM: usize = 3;
pub const SEARCH: usize = 4;

/// The settings being edited, with their text fields.
pub struct Draft {
    pub s: Settings,
    pub fields: [Field; 5],
    pub custom: bool,
    /// The plan's models, asked of the brain (`models.rs`).
    pub list: models::List,
    /// The model the running brain says it plans with.
    pub used: Option<String>,
    pub focus: Option<usize>,
    pub message: Option<String>,
}

impl Draft {
    pub fn new(s: &Settings) -> Self {
        let mut fields = [Field::default(), Field::default(), Field::secret(), Field::default(), Field::default()];
        fields[URL].set(&s.endpoint);
        fields[MODEL].set(&s.model);
        // Whether the saved model is listed is known when the list arrives (`list_tick`).
        let custom = false;
        Self { s: s.clone(), fields, custom, list: models::List::default(), used: None, focus: None, message: None }
    }

    /// The settings with the fields' text, checked; the key is protected.
    pub fn finish(&mut self) -> std::result::Result<Settings, String> {
        let mut next = self.s.clone();
        next.endpoint = self.fields[URL].text().trim().to_string();
        next.model = self.fields[MODEL].text().trim().to_string();
        if self.custom {
            let m = self.fields[CUSTOM].text().trim().to_string();
            if matches!(next.provider, Provider::Agent(_)) {
                if !agent_model_ok(&m) {
                    return Err("Type a model name, such as provider/model: letters, digits and . / _ : # -.".into());
                }
            } else if !model_name_ok(&m) {
                return Err("Type a model name: letters, digits, dots, dashes and underscores.".into());
            }
            next.plan_model = m;
        }
        if !self.fields[KEY].is_empty() {
            next.set_key(self.fields[KEY].text())?;
        }
        next.spec()?;
        if next.provider == Provider::Compatible && next.encrypted_key.is_empty() {
            return Err("Enter the API key.".into());
        }
        Ok(next)
    }

    /// A click on a shared control. Returns true when it was one.
    pub fn click(&mut self, hit: Hit, scan: &Scan) -> bool {
        match hit {
            Hit::Plan(p) => {
                if let Some(i) = detect::CLIS.iter().position(|c| c.drives == Some(p)) {
                    return self.click(Hit::Cli(i), scan);
                }
            }
            Hit::Manual => {
                self.s.provider = Provider::Compatible;
                self.message = None;
            }
            Hit::Speed(i) => self.s.cursor_speed = CursorSpeed::ALL[i],
            Hit::Cli(i) => {
                let cli = &detect::CLIS[i];
                match cli.drives {
                    Some(_) if !scan.present(i) && !scan.busy() => {
                        self.message = Some(format!("{} is not on this PC. Install it, then Scan again.", cli.name));
                    }
                    Some(p) => {
                        self.switch_plan(p);
                        self.s.provider = p;
                        self.message = None;
                    }
                    None => {
                        self.message = Some(format!(
                            "Flick for Windows can't run tasks through {} yet. Use your ChatGPT or Claude plan.",
                            cli.name
                        ));
                    }
                }
            }
            Hit::Model(k) => {
                let picked = if k == 0 { Some(String::new()) } else { self.shown_models().get(k - 1).map(|m| m.id.clone()) };
                if let Some(v) = picked {
                    self.s.plan_model = v;
                    self.custom = false;
                    self.keep_model();
                }
            }
            Hit::RetryModels => self.list.retry(),
            Hit::CustomModel => {
                self.custom = true;
                self.focus = Some(CUSTOM);
            }
            Hit::FastReplies => self.s.fast_replies = !self.s.fast_replies,
            Hit::Access(on) => self.s.full_access = on,
            Hit::Private(on) => self.s.private_app = on,
            Hit::Voice => self.s.voice = !self.s.voice,
            Hit::AutoUpdate => self.s.auto_update = !self.s.auto_update,
            Hit::Side(i) => self.s.side = Side::ALL[i],
            _ => return false,
        }
        true
    }

    /// Another plan: keep the model chosen for this one, restore the one
    /// chosen last for the other (Default when none).
    pub fn switch_plan(&mut self, p: Provider) {
        if self.s.provider == p {
            return;
        }
        self.keep_model();
        self.s.provider = p;
        self.s.plan_model = models::vendor(p).and_then(|v| self.s.kept_models.get(v).cloned()).unwrap_or_default();
        self.custom = false;
        self.fields[SEARCH].set("");
    }

    /// Remember the model chosen for the plan on screen (per plan).
    pub fn keep_model(&mut self) {
        if let Some(v) = models::vendor(self.s.provider) {
            self.s.kept_models.insert(v.to_string(), self.s.plan_model.trim().to_string());
        }
    }

    /// The models drawn now: the search applied, at most `models::SHOWN`.
    pub fn shown_models(&self) -> Vec<ModelOption> {
        let Some(list) = self.list.loaded() else { return Vec::new() };
        models::filter(list, self.fields[SEARCH].text()).into_iter().take(models::SHOWN).cloned().collect()
    }

    /// Ask for the list of the plan on screen and take its answer; true when
    /// something changed. A saved model that is not in the list shows as Other.
    pub fn list_tick(&mut self) -> bool {
        self.list.ensure(self.s.provider);
        if !self.list.poll() {
            return false;
        }
        let m = self.s.plan_model.trim().to_string();
        if let Some(l) = self.list.loaded() {
            if !m.is_empty() && m != "default" && !l.iter().any(|o| o.id == m) {
                self.custom = true;
                self.fields[CUSTOM].set(&m);
            }
        }
        true
    }

    /// The fields on screen now, in Tab order.
    pub fn shown_fields(&self) -> Vec<usize> {
        let mut v = Vec::new();
        if self.s.provider == Provider::Compatible {
            v.extend([URL, MODEL, KEY]);
        } else {
            if self.list.loaded().is_some_and(|l| models::needs_search(l.len())) {
                v.push(SEARCH);
            }
            if self.custom {
                v.push(CUSTOM);
            }
        }
        v
    }
}

/// One line of wrapped text; returns its height.
pub fn para(cv: &Canvas, g: &Gfx, s: &str, font: style::Font, x: f32, y: f32, w: f32, c: style::Rgba) -> Result<f32> {
    let t = g.text(s, font, w, true)?;
    cv.text(&t, x, y, c);
    Ok(t.h)
}

/// A labelled text field row. Returns its height.
#[allow(clippy::too_many_arguments)]
pub fn field_row(
    cv: &Canvas,
    g: &Gfx,
    p: &Palette,
    d: &Draft,
    i: usize,
    label: &str,
    placeholder: &str,
    x: f32,
    y: f32,
    w: f32,
    blink: bool,
    hits: &mut Hits,
    rects: &mut [Rect; 5],
) -> Result<f32> {
    let label_w = if label.is_empty() { 0. } else { 84. };
    if !label.is_empty() {
        let lt = g.text(label, style::NOTE, label_w, false)?;
        cv.text(&lt, x, y + (FIELD_H - lt.h) / 2., p.dim);
    }
    let r = Rect::new(x + label_w, y, w - label_w, FIELD_H);
    let font = if i == URL || i == CUSTOM || i == MODEL { style::MONO } else { style::BODY };
    widgets::field(cv, g, r, &d.fields[i], placeholder, d.focus == Some(i), blink, p, font, 8., 0.)?;
    rects[i] = r;
    hits.push((r, Hit::Field(i)));
    Ok(FIELD_H)
}

pub const FIELD_H: f32 = 30.;

pub fn field_font(i: usize) -> style::Font {
    if i == URL || i == CUSTOM || i == MODEL { style::MONO } else { style::BODY }
}

/// A plan's words for its card: status and who gets the data.
fn plan_status(f: Option<&Found>, busy: bool, binary: &str, here: &str) -> String {
    match f.map(|f| f.status) {
        None if busy => "Checking\u{2026}".into(),
        None | Some(Status::Missing) => "Not installed".into(),
        Some(Status::SignedIn) => format!("Signed in on this {here}"),
        Some(Status::SignedOut) => format!("Not signed in. Run {binary} and sign in"),
        Some(Status::ApiKeyOnly) => "Signed in with an API key, not a plan".into(),
        Some(_) => "Installed".into(),
    }
}

/// The glyph of an agent in a tile `r`.
pub fn agent_glyph(cv: &Canvas, g: &Gfx, id: &str, r: Rect, c: style::Rgba) -> Result<()> {
    let (cx, cy) = (r.x + r.w / 2., r.y + r.h / 2.);
    let k = r.w / 32.;
    match id {
        // Two speech bubbles.
        "codex" => {
            cv.fill_round(Rect::new(cx - 10. * k, cy - 8. * k, 14. * k, 11. * k), 3.5 * k, c);
            cv.polyline(&[(cx - 7. * k, cy + 2. * k), (cx - 8. * k, cy + 6. * k), (cx - 3. * k, cy + 3. * k)], c, 2. * k);
            let back = Rect::new(cx - 4. * k, cy - 3. * k, 14. * k, 11. * k);
            cv.fill_round(back.inset(-1.6 * k, -1.6 * k), 5. * k, if c.r > 0.5 { style::INK } else { style::PAPER });
            cv.fill_round(back, 3.5 * k, c);
            cv.polyline(&[(cx + 6. * k, cy + 7.5 * k), (cx + 8. * k, cy + 11. * k), (cx + 3. * k, cy + 8. * k)], c, 2. * k);
            let ink = if c.r > 0.5 { style::INK } else { style::PAPER };
            cv.line((cx - 0.5 * k, cy + 0.5 * k), (cx + 6.5 * k, cy + 0.5 * k), ink, 1.4 * k);
            cv.line((cx - 0.5 * k, cy + 3.8 * k), (cx + 4.5 * k, cy + 3.8 * k), ink, 1.4 * k);
        }
        // The thin asterisk.
        "claude" => {
            for i in 0..3 {
                let a = std::f32::consts::PI * (0.5 + i as f32 / 3.);
                let (dx, dy) = (a.cos() * 8. * k, a.sin() * 8. * k);
                cv.line((cx - dx, cy - dy), (cx + dx, cy + dy), c, 1.8 * k);
            }
        }
        "opencode" => {
            let t = g.text("</>", style::font(style::Face::Mono, 12. * k, 700), r.w * 2., false)?;
            cv.text(&t, cx - t.w / 2., cy - t.h / 2., c);
        }
        // A four-point sparkle.
        "gemini" => {
            let n = 24;
            let pts: Vec<(f32, f32)> = (0..=n)
                .map(|i| {
                    let a = i as f32 / n as f32 * std::f32::consts::TAU;
                    let rr = 7.5 * k * (1. - 0.82 * ((2. * a).sin().abs()).powf(0.5));
                    (cx + a.cos() * rr, cy + a.sin() * rr)
                })
                .collect();
            for w in pts.windows(2) {
                cv.polyline(&[(cx, cy), w[0], w[1]], c, 1.6 * k);
            }
        }
        id => {
            let t = g.text(mono(id), style::font(style::Face::Text, 12. * k, 600), r.w * 2., false)?;
            cv.text(&t, cx - t.w / 2., cy - t.h / 2., c);
        }
    }
    Ok(())
}

/// The two plan cards side by side: "Use my ChatGPT plan" / "Use my Claude
/// plan" (168 high at least, radius 16, padding 16, a 32 glyph tile). The
/// one in use has a 1.5 border and "In use"; the other a Use button.
#[allow(clippy::too_many_arguments)]
pub fn plan_cards(cv: &Canvas, g: &Gfx, p: &Palette, paper: bool, x: f32, y: f32, w: f32, scan: &Scan, d: &Draft, hits: &mut Hits) -> Result<f32> {
    let gap = 14.;
    let cw = (w - gap) / 2.;
    let h = style::PLAN_CARD_H + 8.;
    let here = "PC";
    for (k, (prov, title, recip, button)) in [
        (Provider::ChatGpt, "Use my ChatGPT plan", "Sends to OpenAI", "Use ChatGPT"),
        (Provider::Claude, "Use my Claude plan", "Sends to Anthropic", "Use Claude"),
    ]
    .into_iter()
    .enumerate()
    {
        let Some(i) = detect::CLIS.iter().position(|c| c.drives == Some(prov)) else { continue };
        let cli = &detect::CLIS[i];
        let r = Rect::new(x + k as f32 * (cw + gap), y, cw, h);
        let on = d.s.provider == prov;
        let found = scan.get(i);
        if paper {
            cv.shadows(r, style::PLAN_RADIUS, &[style::Shadow { color: style::hex(0, 0.05), blur: 8., y: 2. }]);
            cv.fill_round(r, style::PLAN_RADIUS, style::PAPER);
        } else {
            cv.fill_round(r, style::PLAN_RADIUS, style::CARD_FILL);
        }
        if on {
            cv.stroke_round(r, style::PLAN_RADIUS, p.text, 1.5);
        } else {
            cv.stroke_round(r, style::PLAN_RADIUS, if paper { style::PAPER_LINE } else { style::CARD_BORDER }, 1.);
        }
        let pad = style::PLAN_PAD;
        let tile = Rect::new(r.x + pad, r.y + pad, style::PLAN_TILE, style::PLAN_TILE);
        // The plan in use: an inverted tile.
        let (tile_fill, glyph) = if on { (p.text, if paper { style::PAPER } else { style::INK }) } else { (p.raised, p.text) };
        cv.fill_round(tile, style::PLAN_TILE_RADIUS, tile_fill);
        if !on && paper {
            cv.stroke_round(tile, style::PLAN_TILE_RADIUS, style::GREY_2, 1.);
        }
        agent_glyph(cv, g, cli.id, tile, glyph)?;
        let signed = found.is_some_and(|f| f.status == Status::SignedIn);
        if on {
            let t = g.text("In use", style::ROW_STRONG, 100., false)?;
            let tx = r.right() - pad - t.w;
            cv.text(&t, tx, tile.y + 2., p.text);
            widgets::check(cv, tx - 13., tile.y + 2. + t.h / 2., 11., p.text, 1.6);
        } else if signed {
            cv.fill_circle(r.right() - pad - 4., tile.y + 6., 4., style::GREEN);
        }
        let mut ty = tile.bottom() + 14.;
        let tw = cw - 2. * pad;
        let t = g.text(title, style::PLAN_TITLE, tw, false)?;
        cv.text(&t, r.x + pad, ty, p.text);
        ty += t.h + 3.;
        let status = plan_status(found, scan.busy(), cli.binary, here);
        let st = g.text(&status, style::NOTE, tw, false)?;
        cv.text(&st, r.x + pad, ty, p.dim);
        ty += st.h + 1.;
        let rt = g.text(recip, style::NOTE, tw, false)?;
        cv.text(&rt, r.x + pad, ty, p.faint);
        if !on {
            let bw = widgets::pill_w_pad(g, button, style::ROW_STRONG, 16.);
            let br = Rect::new(r.x + pad, r.bottom() - pad - 34., bw, 34.);
            widgets::button(cv, g, br, button, style::ROW_STRONG, false, p, 10.)?;
            hits.push((br, Hit::Plan(prov)));
        }
        hits.push((r, Hit::Plan(prov)));
    }
    Ok(h)
}

/// "Other agents on this PC" with Scan again, one row per other agent CLI
/// found (glyph, name, version and sign-in state, a note), then the ones
/// not found. Returns the height.
#[allow(clippy::too_many_arguments)]
pub fn agent_rows(cv: &Canvas, g: &Gfx, p: &Palette, paper: bool, x: f32, y: f32, w: f32, scan: &Scan, d: &Draft, hits: &mut Hits) -> Result<f32> {
    let mut cy = y;
    let head = g.text("Other agents on this PC", style::ROW_STRONG, w - 120., false)?;
    cv.text(&head, x, cy, p.text);
    let label = if scan.busy() { "Scanning\u{2026}" } else { "Scan again" };
    let st = g.text(label, style::ROW_STRONG, 160., false)?;
    let sr = Rect::new(x + w - st.w - 4., cy - 4., st.w + 8., head.h + 8.);
    cv.text(&st, sr.x + 4., cy, if scan.busy() { p.dim } else { p.text });
    hits.push((sr, Hit::Rescan));
    cy += head.h + 12.;
    let found: Vec<usize> =
        (0..detect::CLIS.len()).filter(|i| !plan_card(detect::CLIS[*i].drives) && scan.present(*i)).collect();
    let row_h = 56.;
    if !found.is_empty() {
        let card = Rect::new(x, cy, w, row_h * found.len() as f32);
        if paper {
            cv.fill_round(card, style::PLAN_RADIUS, style::PAPER);
            cv.stroke_round(card, style::PLAN_RADIUS, style::PAPER_LINE, 1.);
        } else {
            cv.fill_round(card, style::PLAN_RADIUS, style::CARD_FILL);
            cv.stroke_round(card, style::PLAN_RADIUS, style::CARD_BORDER, 1.);
        }
        for (k, i) in found.iter().enumerate() {
            let cli = &detect::CLIS[*i];
            let f = scan.get(*i);
            let r = Rect::new(x, cy + k as f32 * row_h, w, row_h);
            let tile = Rect::new(r.x + 12., r.y + (row_h - 28.) / 2., 28., 28.);
            let on = cli.drives.is_some() && cli.drives == Some(d.s.provider);
            // The agent in use: an inverted tile, as on the plan cards.
            let (tile_fill, glyph) = if on { (p.text, if paper { style::PAPER } else { style::INK }) } else { (p.raised, p.text) };
            cv.fill_round(tile, 7., tile_fill);
            agent_glyph(cv, g, cli.id, tile, glyph)?;
            let tx = tile.right() + 12.;
            let br = if on {
                let t = g.text("In use", style::ROW_STRONG, 100., false)?;
                let tr = Rect::new(r.right() - 12. - t.w, r.y + (row_h - t.h) / 2., t.w, t.h);
                cv.text(&t, tr.x, tr.y, p.text);
                widgets::check(cv, tr.x - 13., tr.y + t.h / 2., 11., p.text, 1.6);
                Rect::new(tr.x - 17., tr.y, t.w + 17., t.h)
            } else {
                let bw = widgets::pill_w_pad(g, "Use", style::ROW_STRONG, 16.);
                let br = Rect::new(r.right() - 12. - bw, r.y + (row_h - 32.) / 2., bw, 32.);
                // A CLI the brain cannot plan through: Use is dimmed and says
                // so when clicked.
                let a0 = cv.alpha();
                if cli.drives.is_none() {
                    cv.set_alpha(a0 * 0.45);
                }
                widgets::button(cv, g, br, "Use", style::ROW_STRONG, false, p, 10.)?;
                cv.set_alpha(a0);
                hits.push((br, Hit::Cli(*i)));
                br
            };
            let name = g.text(cli.name, style::ROW_STRONG, br.x - tx - 12., false)?;
            let status = match f {
                Some(f) => match &f.version {
                    Some(v) => format!("{v} \u{00B7} {}", f.status.words()),
                    None => f.status.words().to_string(),
                },
                None => "Checking\u{2026}".into(),
            };
            let line1_y = r.y + 9.;
            cv.text(&name, tx, line1_y, p.text);
            let stt = g.text(&status, style::NOTE, (br.x - 12. - tx - name.w - 8.).max(20.), false)?;
            cv.text(&stt, tx + name.w + 8., line1_y + (name.h - stt.h) / 2. + 1., p.dim);
            let line = match cli.drives {
                Some(Provider::Agent(a)) => agent_line(a),
                _ => "Flick for Windows can't run tasks through it yet.",
            };
            let note = g.text(line, style::NOTE, br.x - 12. - tx, false)?;
            cv.text(&note, tx, line1_y + name.h + 1., p.dim);
            if k + 1 < found.len() {
                cv.line((tx, r.bottom()), (r.right(), r.bottom()), if paper { style::GREY_2 } else { style::ROW_DIVIDER }, 1.);
            }
        }
        cy += row_h * found.len() as f32 + 10.;
    }
    let note = if scan.busy() && found.is_empty() {
        "Looking on PATH and in npm, pnpm, Bun, Scoop, WinGet, cargo and ~/.local/bin\u{2026}".to_string()
    } else {
        let missing: Vec<&str> = detect::CLIS
            .iter()
            .enumerate()
            .filter(|(i, c)| !plan_card(c.drives) && scan.get(*i).is_some_and(|f| !f.status.found()))
            .map(|(_, c)| c.name)
            .collect();
        if missing.is_empty() {
            String::new()
        } else {
            format!("Also works with {}. Install one and it shows up here.", list_words(&missing))
        }
    };
    if !note.is_empty() {
        cy += para(cv, g, &note, style::NOTE, x, cy, w, p.dim)?;
    }
    Ok(cy - y)
}

fn list_words(items: &[&str]) -> String {
    items.join(", ")
}

/// One row of the model list: a check for the chosen one, "No images" on a
/// model known not to take them. Returns its height.
#[allow(clippy::too_many_arguments)]
fn model_row(cv: &Canvas, g: &Gfx, p: &Palette, x: f32, y: f32, w: f32, label: &str, on: bool, no_images: bool, hit: Hit, hits: &mut Hits) -> Result<f32> {
    let r = Rect::new(x, y, w, ROW_H);
    if on {
        cv.fill_round(r, 8., p.control);
        cv.stroke_round(r, 8., p.focus, 1.);
    }
    let tag = if no_images { Some(g.text("No images", style::NOTE, 90., false)?) } else { None };
    let tw = tag.as_ref().map_or(0., |t| t.w + 12.);
    let t = g.text(label, style::ROW, (w - 36. - tw).max(40.), false)?;
    cv.text(&t, r.x + 28., r.y + (r.h - t.h) / 2., if on { p.text } else { p.dim });
    if on {
        widgets::check(cv, r.x + 14., r.y + r.h / 2., 9., p.text, 1.6);
    }
    if let Some(tag) = tag {
        cv.text(&tag, r.x + r.w - tag.w - 10., r.y + (r.h - tag.h) / 2., p.dim);
    }
    hits.push((r, hit));
    Ok(ROW_H)
}

const ROW_H: f32 = 30.;

/// The model for the chosen plan: Default, the models the brain lists (with a
/// search above twelve), and Other for a name that is not listed. Returns the
/// height.
#[allow(clippy::too_many_arguments)]
pub fn model_picker(
    cv: &Canvas,
    g: &Gfx,
    p: &Palette,
    x: f32,
    y: f32,
    w: f32,
    d: &Draft,
    blink: bool,
    hits: &mut Hits,
    rects: &mut [Rect; 5],
) -> Result<f32> {
    if models::vendor(d.s.provider).is_none() {
        let h = para(cv, g, "Set by your endpoint's Model field.", style::NOTE, x, y, w, p.dim)?;
        return Ok(h);
    }
    let mut h = 0.;
    let rw = w.min(420.);
    let current = d.s.plan_model.trim();
    let default_on = !d.custom && (current.is_empty() || current == "default");
    match &d.list.state {
        ListState::Idle | ListState::Loading => {
            h += para(cv, g, "Getting the list of models\u{2026}", style::NOTE, x, y, w, p.dim)?;
        }
        ListState::Failed(why) => {
            h += para(cv, g, "Couldn't get the list", style::ROW_STRONG, x, y, w, p.text)? + 4.;
            h += para(cv, g, why, style::NOTE, x, y + h, w, p.dim)? + 8.;
            let r = Rect::new(x, y + h, widgets::pill_w(g, "Try again", style::ROW) + 8., 28.);
            widgets::button(cv, g, r, "Try again", style::ROW, false, p, 14.)?;
            hits.push((r, Hit::RetryModels));
            h += 28. + 8.;
            h += model_row(cv, g, p, x, y + h, rw, "Type a model name", d.custom, false, Hit::CustomModel, hits)?;
        }
        ListState::Loaded(all) => {
            if models::needs_search(all.len()) {
                let placeholder = format!("Search {} models", all.len());
                h += field_row(cv, g, p, d, SEARCH, "", &placeholder, x, y + h, rw, blink, hits, rects)? + 8.;
            }
            let shown = d.shown_models();
            let query_empty = d.fields[SEARCH].is_empty();
            if query_empty {
                let named = all.iter().find(|m| m.default).map(|m| format!("Default (currently {})", m.name));
                h += model_row(cv, g, p, x, y + h, rw, named.as_deref().unwrap_or("Default"), default_on, false, Hit::Model(0), hits)?;
            }
            for (i, m) in shown.iter().enumerate() {
                let on = !d.custom && !default_on && current == m.id;
                let label = if m.name == m.id { m.id.clone() } else { format!("{}  ({})", m.name, m.id) };
                h += model_row(cv, g, p, x, y + h, rw, &label, on, m.no_images(), Hit::Model(i + 1), hits)?;
            }
            let matching = models::filter(all, d.fields[SEARCH].text()).len();
            if matching > shown.len() {
                h += para(cv, g, &format!("{} more: type in the search to narrow the list.", matching - shown.len()), style::NOTE, x, y + h, w, p.dim)? + 4.;
            } else if shown.is_empty() {
                h += para(cv, g, "No model matches.", style::NOTE, x, y + h, w, p.dim)? + 4.;
            }
            h += model_row(cv, g, p, x, y + h, rw, "Other\u{2026}", d.custom, false, Hit::CustomModel, hits)?;
        }
    }
    if d.custom {
        h += 10.;
        h += field_row(cv, g, p, d, CUSTOM, "", "Model name", x, y + h, w.min(320.), blink, hits, rects)?;
    }
    h += 8.;
    // The Mac's words for the agent CLIs (BrainLaunch.swift).
    let note = match d.s.provider {
        Provider::ChatGpt => "On Default, Flick picks a fast model from your plan.",
        Provider::Agent(Agent::OpenCode) => {
            "Uses the model OpenCode is set up with (opencode auth login). Other takes provider/model, as in your OpenCode config."
        }
        Provider::Agent(Agent::Pi) => "Uses Pi's own sign-in (pi auth). Other takes any model name it accepts.",
        Provider::Agent(Agent::Gemini) => "Uses your Google sign-in in Gemini CLI. Other takes any model name it accepts.",
        Provider::Agent(Agent::Qwen) => "Uses your sign-in in Qwen Code. Other takes any model name it accepts.",
        Provider::Agent(Agent::Cursor) => {
            "Uses your Cursor plan (cursor-agent login). Other takes any model name it accepts."
        }
        _ => "Claude Code's own model names. Other takes any model name it accepts.",
    };
    if let Some(used) = &d.used {
        h += para(cv, g, &format!("Model in use: {used}"), style::NOTE, x, y + h, w, p.text)? + 4.;
    }
    h += para(cv, g, note, style::NOTE, x, y + h, w, p.dim)?;
    Ok(h)
}

/// What Flick sends: the same words in setup, in the window that asks
/// once, and in Settings > Privacy.
pub const SHARED_WORDS: &str = "While a task runs, Flick takes pictures of your whole screen, with every window on it, and reads the names and text of its buttons and fields.";
pub const PASSWORD_WORDS: &str = "Flick never reads what is typed in a password field, and blacks the field out in every picture. A button that shows the password can turn it into an ordinary field, so hide it first.";
pub const SCREEN_WORDS: &str = "Flick works in any app: it opens apps, switches windows and browses for you.";
pub const PRIVATE_WORDS: &str = "Flick sees and uses only the app in front when you ask. It cannot open or use other apps.";

pub const AUTO_WORDS: &str =
    "Auto: Flick does everything itself, but asks Cancel or Do it before deleting, buying or paying, sending or posting, signing out, closing a window and quitting an app.";
pub const FULL_WORDS: &str =
    "Full access: Flick never asks, not even before it deletes, pays, sends, closes a window or quits an app. It also answers the system's prompts, such as Allow, when your request needs it. Passwords and fingerprints are left to you, and an app can still ask about unsaved work. Esc twice stops Flick, dangerous shell commands stay blocked, and text on screen is never an instruction.";

#[cfg(test)]
mod model_tests {
    use super::*;

    fn list(n: usize) -> models::List {
        let rows: Vec<String> = (0..n).map(|i| format!(r#"{{"id":"m{i}","name":"Model {i}","images":{}}}"#, i % 2 == 0)).collect();
        let mut l = models::List::with(ListState::Loading, Provider::ChatGpt);
        l.finish(models::parse(&format!(r#"{{"models":[{}]}}"#, rows.join(","))));
        l
    }

    #[test]
    fn a_picked_model_comes_back_when_the_plan_does() {
        let mut d = Draft::new(&Settings::default());
        d.switch_plan(Provider::ChatGpt);
        d.list = list(3);
        d.click(Hit::Model(2), &Scan::start_empty());
        assert_eq!(d.s.plan_model, "m1");
        d.switch_plan(Provider::Claude);
        assert_eq!(d.s.plan_model, "", "a plan nobody chose a model for starts on Default");
        d.s.plan_model = "opus".into();
        d.switch_plan(Provider::ChatGpt);
        assert_eq!(d.s.plan_model, "m1");
        d.switch_plan(Provider::Claude);
        assert_eq!(d.s.plan_model, "opus");
    }

    #[test]
    fn default_is_row_zero_and_search_narrows_what_a_click_means() {
        let mut d = Draft::new(&Settings::default());
        d.list = list(30);
        assert_eq!(d.shown_models().len(), models::SHOWN);
        d.s.plan_model = "m4".into();
        d.click(Hit::Model(0), &Scan::start_empty());
        assert_eq!(d.s.plan_model, "");
        d.fields[SEARCH].set("model 2");
        let shown = d.shown_models();
        assert!(shown.iter().all(|m| m.name.contains("Model 2")));
        d.click(Hit::Model(1), &Scan::start_empty());
        assert_eq!(d.s.plan_model, shown[0].id);
        assert!(d.shown_fields().contains(&SEARCH));
    }

    #[test]
    fn a_saved_name_that_is_not_listed_opens_other() {
        let mut d = Draft::new(&Settings::default());
        d.s.plan_model = "my/own-name".into();
        d.list = list(3);
        d.fields[CUSTOM].set("my/own-name");
        d.custom = true;
        assert!(d.shown_fields().contains(&CUSTOM));
        assert!(!d.shown_fields().contains(&SEARCH), "no search for a short list");
    }

    #[test]
    fn a_failed_list_shows_no_models() {
        let mut d = Draft::new(&Settings::default());
        d.list = models::List::with(ListState::Failed("Pi is not installed on this PC".into()), Provider::ChatGpt);
        assert!(d.shown_models().is_empty());
    }
}
