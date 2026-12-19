//! Stills for review (`--render DIR`): every state of the island, Flick's
//! cursor and the question capsule over a stand-in desktop, every Settings
//! page and every first-run step, drawn offscreen into PNG files with the
//! same drawing code the windows use. No window opens.
//!
//! The glass is drawn here (veil, tint, rim, highlight, shadow) over a plain
//! light grey stand-in wallpaper, as in the Mac screenshots; on screen the
//! compositor also blurs the desktop behind it.

use super::{
    capsule,
    field::Field,
    gfx::{Canvas, Gfx, Rect, write_png},
    island::{self, Ctx},
    link::{self, Link},
    onboard::Steps,
    pointer,
    prefs::{AGENT, LINK, PAGES, Page, UPDATES},
    settings::{Provider, Settings},
    style::{self, hex},
    updates::{State, Updates},
    view::{Decision, Mic, Phase, Sheet, View, Who},
};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::Duration,
};

const SCALE: f32 = 2.;
/// The stand-in desktop, the size of the Mac screenshots.
const DESK: (f32, f32) = (900., 600.);
const TASKBAR_H: f32 = 48.;

fn save(g: &Gfx, dir: &Path, name: &str, w: f32, h: f32, f: impl FnOnce(&Canvas) -> windows::core::Result<()>) -> Result<PathBuf, String> {
    let (pw, ph) = ((w * SCALE).round() as i32, (h * SCALE).round() as i32);
    let px = g.render(pw, ph, SCALE, f).map_err(|e| format!("{name}: {e}"))?;
    let path = dir.join(format!("{name}.png"));
    write_png(&path, pw as u32, ph as u32, &px).map_err(|e| format!("{name}: {e}"))?;
    Ok(path)
}

/// A stand-in wallpaper: light grey, a little darker at the bottom.
fn wallpaper(cv: &Canvas, w: f32, h: f32) {
    cv.fill_round_gradient(Rect::new(0., 0., w, h), 0., hex(0xD6D6D8, 1.), hex(0xBDBDBF, 1.));
}

/// Windows' caption buttons (minimise, maximise, close) at the top right.
fn caption_buttons(cv: &Canvas, g: &Gfx, r: Rect, c: style::Rgba) {
    for (k, code) in ['\u{E921}', '\u{E922}', '\u{E8BB}'].iter().enumerate() {
        let b = Rect::new(r.right() - (3 - k) as f32 * 46., r.y, 46., 32.);
        cv.glyph(g, *code, b, 10., c);
    }
}

/// The stand-in desktop: a note window, a calculator showing `display`, and
/// the taskbar. Returns the centre of the calculator's "=" key.
fn desk(cv: &Canvas, g: &Gfx, display: &str) -> windows::core::Result<(f32, f32)> {
    let (w, h) = DESK;
    wallpaper(cv, w, h);
    // The note.
    let note = Rect::new(50., 120., 420., 330.);
    cv.shadows(note, 8., &[style::Shadow { color: hex(0, 0.16), blur: 30., y: 10. }, style::SHADOW_CONTACT]);
    cv.fill_round(note, 8., style::PAPER);
    cv.stroke_round(note, 8., hex(0, 0.08), 1.);
    let t = g.text("Notepad", style::CAPTION, 200., false)?;
    cv.text(&t, note.x + 14., note.y + 16. - t.h / 2., hex(0x1A1A1A, 1.));
    caption_buttons(cv, g, note, hex(0x1A1A1A, 1.));
    let title = g.text("Thursday plan", style::font(style::Face::Display, 19., 700), 380., false)?;
    cv.text(&title, note.x + 18., note.y + 46., hex(0x0B0B0C, 1.));
    let mut y = note.y + 46. + title.h + 10.;
    for line in [
        "Book the room for 10:00",
        "Send Sam the agenda",
        "Print two copies of the brief",
        "Lunch with the design team",
        "Review the launch checklist",
        "Call the venue about parking",
    ] {
        let t = g.text(line, style::SUBTITLE, 380., false)?;
        cv.text(&t, note.x + 18., y, hex(0x2A2A2C, 1.));
        y += 27.;
    }
    // The calculator.
    let calc = Rect::new(500., 150., 240., 358.);
    cv.shadows(calc, 8., &[style::Shadow { color: hex(0, 0.22), blur: 30., y: 12. }, style::SHADOW_CONTACT]);
    cv.fill_round(calc, 8., hex(0x2A2A2C, 1.));
    let t = g.text("Calculator", style::CAPTION, 200., false)?;
    cv.text(&t, calc.x + 14., calc.y + 16. - t.h / 2., hex(0xE8E8EA, 1.));
    caption_buttons(cv, g, Rect::new(calc.x, calc.y, calc.w, 32.), hex(0xE8E8EA, 1.));
    let d = g.text(display, style::font(style::Face::Display, 36., 300), 220., false)?;
    cv.text(&d, calc.right() - 18. - d.w, calc.y + 46., hex(0xFFFFFF, 1.));
    let keys = [
        ["AC", "\u{00B1}", "%", "\u{00F7}"],
        ["7", "8", "9", "\u{00D7}"],
        ["4", "5", "6", "\u{2212}"],
        ["1", "2", "3", "+"],
        ["0", "", ".", "="],
    ];
    let (kw, kh) = (calc.w / 4., 53.);
    let top = calc.y + 94.;
    let mut eq = (0., 0.);
    cv.clip(calc, || {
        for (r, row) in keys.iter().enumerate() {
            for (c, k) in row.iter().enumerate() {
                if r == 4 && c == 1 {
                    continue;
                }
                let span = if r == 4 && c == 0 { 2. } else { 1. };
                let kr = Rect::new(calc.x + c as f32 * kw, top + r as f32 * kh, kw * span, kh);
                let fill = if c == 3 || r == 0 { hex(0x5E5E62, 1.) } else { hex(0x3A3A3D, 1.) };
                cv.fill_round(kr, 0., fill);
                cv.stroke_round(kr, 0., hex(0x262628, 1.), 1.);
                if let Ok(t) = g.text(k, style::font(style::Face::Text, 18., 400), kr.w, false) {
                    cv.text(&t, kr.x + (kr.w - t.w) / 2., kr.y + (kr.h - t.h) / 2., hex(0xFFFFFF, 1.));
                }
                if *k == "=" {
                    eq = (kr.x + kr.w / 2., kr.y + kr.h / 2.);
                }
            }
        }
    });
    // The taskbar.
    let bar = Rect::new(0., h - TASKBAR_H, w, TASKBAR_H);
    cv.fill_round(bar, 0., hex(0xEEEEF0, 0.92));
    cv.line((0., bar.y), (w, bar.y), hex(0, 0.08), 1.);
    for k in 0..5 {
        let r = Rect::new(w / 2. - 2.5 * 40. + k as f32 * 40. + 6., bar.y + 10., 28., 28.);
        cv.fill_round(r, 6., if k == 0 { hex(0x3A3A3D, 1.) } else { hex(0xC8C8CC, 1.) });
    }
    let clock = g.text("9:41", style::CAPTION, 80., false)?;
    cv.text(&clock, w - 16. - clock.w, bar.y + (TASKBAR_H - clock.h) / 2., hex(0x1A1A1A, 1.));
    Ok(eq)
}

fn wave() -> VecDeque<f32> {
    (0..style::WAVE_BARS).map(island::demo_level).collect()
}

fn ctx<'a>(field: &'a Field, wave: &'a VecDeque<f32>, asked_for: Option<f32>) -> Ctx<'a> {
    Ctx { field, focused: true, blink: false, wave, t: 0.6, asked_for }
}

fn field(s: &str) -> Field {
    let mut f = Field::default();
    f.set(s);
    f
}

fn working(task: &str) -> View {
    let mut v = View::default();
    v.begin_task(Some(task));
    v
}

/// The island states, each over a strip of wallpaper.
fn islands(g: &Gfx, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut scenes: Vec<(&str, View, Field, Option<f32>)> = Vec::new();
    scenes.push(("island-idle", View::default(), Field::default(), None));
    let mut notice = super::release_notice::Notice::default();
    let now = std::time::Instant::now();
    for (name, seconds, failed) in [("notice", 0, false), ("mark", 21, false), ("failure", 22, true)] {
        let offer = (flick_windows::update::Version(0, 3, 2), if failed { flick_windows::win::update::DOWNLOAD_FAILED } else { "Choose your own keyboard shortcuts." }.into(), failed);
        let release = notice.display(Some(offer), true, false, (2026, 12, 19), now + std::time::Duration::from_secs(seconds));
        scenes.push((name, View { release, ..View::default() }, Field::default(), None));
    }
    scenes.push(("island-ask", View { asking: true, ..View::default() }, Field::default(), None));
    scenes.push(("island-ask-typed", View { asking: true, ..View::default() }, field("Add 47 and 38 in Calculator"), None));
    scenes.push(("island-ask-full-access", View { asking: true, full_access: true, ..View::default() }, Field::default(), None));
    let mic_on = || View { mic: Mic::On, ..View::default() };
    scenes.push(("island-mic-on", mic_on(), Field::default(), None));
    let mut v = mic_on();
    v.hear(true);
    scenes.push(("island-hearing", v.clone(), Field::default(), None));
    v.words("add 47 and 38 in calculator", None, None);
    scenes.push(("island-listening", v, Field::default(), None));
    let mut v = mic_on();
    v.words("okay", Some(Decision::Ignore), None);
    scenes.push(("island-okay", v, Field::default(), None));
    let mut v = mic_on();
    v.words("open the budget spreadsheet from last week", Some(Decision::Ignore), Some("name"));
    scenes.push(("island-say-flick-first", v, Field::default(), None));
    scenes.push(("island-ask-mic-on", View { asking: true, ..mic_on() }, Field::default(), None));
    let mut v = View { mic: Mic::On, ..working("add 47 and 38 in Calculator") };
    scenes.push(("island-working-mic-on", v.clone(), Field::default(), None));
    v.hear(true);
    v.words("no, the second one", None, None);
    scenes.push(("island-working-hearing", v, Field::default(), None));
    let mut v = working("add 47 and 38 in Calculator");
    v.step("Pressing 4".into());
    scenes.push(("island-working", v, Field::default(), None));
    let next = |q: &str, v: View| View { queue: Some(q.into()), ..v };
    scenes.push(("island-working-next", next("Next: open Notes", working("add 47 and 38 in Calculator")), Field::default(), None));
    let long = "Next: play a video about mechanical keyboards, and 2 more";
    let v = View { full_access: true, ..working("type Paris in the City field") };
    scenes.push(("island-working-next-longest", next(long, v), Field::default(), None));
    let mut v = View { full_access: true, ..working("tidy my desktop") };
    v.step("Opening File Explorer".into());
    scenes.push(("island-working-full-access", v, Field::default(), None));
    let mut v = working("sign in to the portal");
    v.say(Who::Flick, "type your password, then say go on");
    v.phase = Phase::Waiting;
    scenes.push(("island-your-turn", v, Field::default(), None));
    let mut v = working("add 47 and 38 in Calculator");
    v.phase = Phase::Paused;
    scenes.push(("island-paused", v, Field::default(), None));
    let mut v = working("open photoshop");
    v.finish(Err(super::errors::plain("open_not_found: no installed app is called \"photoshop\"")));
    scenes.push(("island-error", v, Field::default(), None));
    let mut v = View { full_access: true, ..working("type my password") };
    v.finish(Err(super::errors::plain("bad_command: secure text fields are never read or typed by element")));
    scenes.push(("island-error-longest", v, Field::default(), None));
    let mut v = working("add 47 and 38 in Calculator");
    v.say(Who::Flick, "47 plus 38 is 85.");
    v.finish(Ok(()));
    scenes.push(("island-done", v, Field::default(), None));
    let mut v = working("send the draft to Sam");
    v.sheet = Some(Sheet::Confirm { summary: "Send the email to Sam Lee?".into(), seconds: 10. });
    v.phase = Phase::Waiting;
    v.cursor_out = true;
    scenes.push(("island-confirm", v, Field::default(), Some(4.)));
    let short = "The train leaves at 4:15.";
    let five = "Your first train leaves at 8:10 AM from platform 4. Change at Central for the airport shuttle, which runs every ten minutes. Your ticket covers both parts of the trip, so you don't need to buy anything else. You'll reach the terminal by 9:25";
    let long = (1..=9).map(|i| format!("Journey {i}\n{five}")).collect::<Vec<_>>().join("\n\n");
    for (name,text) in [("answer-1",short),("answer-5",five),("answer-long",long.as_str())] {
        let mut v=View::default();
        v.begin_task(None);
        v.say(Who::Flick,text);
        if name!="answer-5" {v.finish(Ok(()));}
        v.answer_hover=name=="answer-long";
        let strip=View::default();
        let wave=wave();
        let field=Field::default();
        let (w,h)=(900f32,if v.answer_hover{420f32}else{240f32});
        for busy in [false,true] {
            for (scale,suffix) in [(1.,"-100"),(1.5,"-150"),(2.,"")] {
                let (pw,ph)=((w*scale).round() as i32,(h*scale).round() as i32);
                let px=g.render(pw,ph,scale,|cv|{
                    if busy {
                        cv.translate(0.,-112.);
                        desk(cv,g,"47 + 38")?;
                        cv.translate(0.,112.);
                    } else {cv.fill_round(Rect::new(0.,0.,w,h),0.,style::PAPER);}
                    island::still(cv,g,&strip,&ctx(&field,&wave,None),w/2.)?;
                    super::answer::still(cv,g,&v,w,720.,island::size_for(g,&strip).1)
                }).map_err(|e|e.to_string())?;
                let bg=if busy{"-busy"}else{""};
                let path=dir.join(format!("{name}{bg}{suffix}.png"));
                write_png(&path,pw as u32,ph as u32,&px).map_err(|e|e.to_string())?;
                out.push(path);
            }
        }
    }
    let (w, h) = (DESK.0, 120.);
    let wave = wave();
    for (name, v, f, asked) in scenes {
        out.push(save(g, dir, name, w, h, |cv| {
            wallpaper(cv, w, h);
            island::still(cv, g, &v, &ctx(&f, &wave, asked), w / 2.)
        })?);
    }
    Ok(())
}

/// The whole stand-in desktop: the island at rest, at work, the cursor at a
/// key with its ring and tag, and the question capsule at the cursor.
fn desk_scenes(g: &Gfx, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let (w, h) = DESK;
    let wave = wave();
    let none = Field::default();
    out.push(save(g, dir, "desk-ready", w, h, |cv| {
        desk(cv, g, "0")?;
        island::still(cv, g, &View::default(), &ctx(&none, &wave, None), w / 2.)
    })?);
    out.push(save(g, dir, "desk-working", w, h, |cv| {
        desk(cv, g, "0")?;
        let v = working("add 47 and 38 in Calculator");
        island::still(cv, g, &v, &ctx(&none, &wave, None), w / 2.)
    })?);
    out.push(save(g, dir, "cursor-pointing", w, h, |cv| {
        let (ex, ey) = desk(cv, g, "47+38")?;
        let mut v = working("add 47 and 38 in Calculator");
        v.cursor_out = true;
        island::still(cv, g, &v, &ctx(&none, &wave, None), w / 2.)?;
        let (tx, ty) = (ex - 12., ey - 12.);
        pointer::paint_ring(cv, tx, ty, 0.55);
        let tag = g.text("Press =", style::TAG, 320., false)?;
        pointer::paint_cursor(cv, tx, ty, 1., Some(&tag));
        Ok(())
    })?);
    out.push(save(g, dir, "cursor-confirm", w, h, |cv| {
        let (ex, ey) = desk(cv, g, "47+38")?;
        let mut v = working("send the draft to Sam");
        v.sheet = Some(Sheet::Confirm { summary: "Send the email to Sam Lee?".into(), seconds: 10. });
        v.phase = Phase::Waiting;
        v.cursor_out = true;
        island::still(cv, g, &v, &ctx(&none, &wave, Some(4.)), w / 2.)?;
        let (tx, ty) = (ex - 12., ey - 12.);
        pointer::paint_cursor(cv, tx, ty, 1., None);
        capsule::still(cv, g, "Send the email to Sam Lee?", tx, ty, w, 6., 10.)
    })?);
    Ok(())
}

fn settings_scenes(g: &Gfx, dir: &Path, base: &Settings, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let (w, h) = (style::PREFS_W, style::PREFS_H);
    let mut page = Page::new(base);
    page.scan.wait(Duration::from_secs(15));
    for (i, (name, _)) in PAGES.iter().enumerate() {
        page.page = i;
        page.scroll = 0.;
        out.push(save(g, dir, &format!("settings-{}", name.to_lowercase()), w, h, |cv| page.draw(cv, g, w, h))?);
    }
    // The agent page scrolled down: the CLI scan, the endpoint, the model.
    page.page = AGENT;
    let _ = g.render(8, 8, 1., |cv| page.draw(cv, g, w, h));
    page.d.used = Some("gpt-6.1-terra".into());
    page.scroll_to_end(h);
    out.push(save(g, dir, "settings-agent-scan", w, h, |cv| page.draw(cv, g, w, h))?);
    // Updates, in each state.
    page.page = UPDATES;
    page.scroll = 0.;
    let next = flick_windows::update::Version(9, 9, 9);
    for (name, state, at) in [
        ("checking", State::Checking, None),
        ("up-to-date", State::UpToDate, Some("14:05")),
        ("not-for-windows", State::NotForWindows(next), Some("14:05")),
        ("available", State::Available(next), Some("14:05")),
        ("downloading", State::Downloading(next), Some("14:05")),
        ("ready", State::Ready(next), Some("14:05")),
        ("installing", State::Installing(next), Some("14:05")),
        ("failed", State::Failed("Could not check for updates".into(), "could not reach GitHub (Could not resolve host: api.github.com)".into()), None),
    ] {
        page.updates = Updates::fixed(state, at);
        out.push(save(g, dir, &format!("settings-updates-{name}"), w, h, |cv| page.draw(cv, g, w, h))?);
    }
    let mut s = base.clone();
    s.provider = Provider::Claude;
    s.plan_model = "opus".into();
    s.full_access = true;
    let mut page = Page::new(&s);
    page.d.list = made_up_models(Provider::Claude);
    page.scan.wait(Duration::from_secs(15));
    page.page = 3;
    out.push(save(g, dir, "settings-safety-full-access", w, h, |cv| page.draw(cv, g, w, h))?);
    page.page = AGENT;
    out.push(save(g, dir, "settings-agent-claude", w, h, |cv| page.draw(cv, g, w, h))?);
    Ok(())
}

/// Settings > Link in every state, each drawn whole (as tall as the page) at
/// 100%, 125%, 150% and 200%.
fn link_scenes(g: &Gfx, dir: &Path, base: &Settings, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut page = Page::new(base);
    page.page = LINK;
    for (name, state) in link::samples(link::unix_now()) {
        page.link = link::Ui::new(Link::fixed(state));
        if matches!(name, "found" | "joining" | "error") {
            page.link.address.set("192.168.1.30");
            page.link.code.set("ABCD-EFGH-JKMN-PQRS");
        }
        for (scale, suffix) in [(1., "-100"), (1.25, "-125"), (1.5, "-150"), (2., "")] {
            let w = style::PREFS_W;
            let mut h = style::PREFS_H;
            let _ = g.render(8, 8, scale, |cv| page.draw(cv, g, w, h));
            h = h.max(page.height());
            let (pw, ph) = ((w * scale).round() as i32, (h * scale).round() as i32);
            let px = g
                .render(pw, ph, scale, |cv| page.draw(cv, g, w, h))
                .map_err(|e| format!("{name}: {e}"))?;
            let path = dir.join(format!("settings-link-{name}{suffix}.png"));
            write_png(&path, pw as u32, ph as u32, &px).map_err(|e| format!("{name}: {e}"))?;
            out.push(path);
        }
    }
    Ok(())
}

/// A list of made-up models for a still: the brain is never asked.
fn made_up_models(p: Provider) -> super::models::List {
    use super::models::{List, State, parse};
    let text = r#"{"models":[{"id":"sonnet","name":"Sonnet (latest)"},{"id":"opus","name":"Opus (latest)"},
        {"id":"haiku","name":"Haiku (latest)","images":true}]}"#;
    List::with(State::Loaded(parse(text).unwrap_or_default()), p)
}

fn setup_scenes(g: &Gfx, dir: &Path, base: &Settings, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let (w, h) = (style::ONBOARD_W, style::ONBOARD_H);
    let names = ["welcome", "permissions", "agent", "sends", "mode", "done"];
    let mut steps = Steps::new(base);
    steps.scan.wait(Duration::from_secs(15));
    for (i, name) in names.iter().enumerate() {
        steps.go(i);
        let t = style::HALFTONE_STILL_T + i as f32 * 2.5;
        out.push(save(g, dir, &format!("setup-{}-{name}", i + 1), w, h, |cv| steps.draw(cv, g, w, h, t))?);
    }
    let mut share = Steps::share(&Settings { onboarded: true, ..base.clone() });
    out.push(save(g, dir, "share-asked-once", w, h, |cv| share.draw(cv, g, w, h, 25.))?);
    share.local_speech = !share.local_speech;
    out.push(save(g, dir, "share-other-speech", w, h, |cv| share.draw(cv, g, w, h, 25.))?);
    steps.go(2);
    steps.manual = true;
    let _ = g.render(8, 8, 1., |cv| steps.draw(cv, g, w, h, 21.));
    steps.scroll_by(1000.);
    out.push(save(g, dir, "setup-3-agent-manual", w, h, |cv| steps.draw(cv, g, w, h, 21.))?);
    steps.manual = false;
    steps.go(2);
    steps.d.s.provider = Provider::Claude;
    steps.d.s.plan_model = "sonnet".into();
    steps.d.list = made_up_models(Provider::Claude);
    out.push(save(g, dir, "setup-3-agent-claude", w, h, |cv| steps.draw(cv, g, w, h, 23.))?);
    Ok(())
}

/// Draw every still into `dir`. Returns the files written.
pub fn render_all(g: &Gfx, dir: &Path) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let base = Settings { onboarded: false, ..Settings::default() };
    let mut out = Vec::new();
    islands(g, dir, &mut out)?;
    desk_scenes(g, dir, &mut out)?;
    settings_scenes(g, dir, &base, &mut out)?;
    link_scenes(g, dir, &base, &mut out)?;
    setup_scenes(g, dir, &base, &mut out)?;
    Ok(out)
}
