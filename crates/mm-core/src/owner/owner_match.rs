//! Match mode: the item builder's looks on the player's own hero only, so every other player keeps
//! the cosmetics they chose. Dota reports the player's match (game/gsi.rs) and the status bar's pill
//! shows it (renderer/shell/MatchPill.tsx); the build leaves out the picks of every other hero
//! (schema/match_hold.rs), and of every hero outside a match.
//!
//! Dota reads its paks only when it starts, so a hero picked in the draft needs a restart:
//! Restart & play closes Dota, builds the hero's looks and starts it again, and the player
//! reconnects. When Dota closes any other way, the build goes back to no hero's looks.
//!
//! Auto close does that restart by itself a few seconds after the hero is detected in the draft,
//! with a countdown the player can cancel. It stands down for a hero swapped with another player:
//! a hero other than the first Dota named in a match is a swap, and Dota would come back wearing
//! the wrong looks.
//!
//! Every change Dota reports goes to the app's log as Dota said it (the match id aside, gsi.rs
//! log_line).

use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::gsi::Report;
use crate::i18n::t;
use crate::owner::{arg, Owner, R};

pub const CHANNELS: &[&str] =
    &["match:state", "match:setEnabled", "match:restart", "match:setAuto", "match:cancelAuto"];

pub fn handle(o: &Owner, channel: &str, args: &[Value]) -> Option<R> {
    CHANNELS.contains(&channel).then(|| {
        Ok(match channel {
            "match:setEnabled" => set_enabled(o, crate::js::truthy(&arg(args, 0))),
            "match:restart" => restart(o, crate::js::truthy(&arg(args, 0))),
            "match:setAuto" => set_auto(o, crate::js::truthy(&arg(args, 0))),
            "match:cancelAuto" => cancel_auto(o),
            // with `true`, Steam's launch options are read even with match mode off: the dialog asks
            _ => state(o, crate::js::truthy(&arg(args, 0))),
        })
    })
}

/// How long Dota gets to close when asked, before the pill offers to end it.
const CLOSE_MS: u64 = 5000;
/// After Dota is gone, before it is started again: Steam can still count a game it just saw end
/// as running for a moment, and drop the start.
const SETTLE_MS: u64 = 1500;
/// After the hero is detected in the draft, before Auto close restarts the game.
const AUTO_MS: u64 = if cfg!(test) { 1000 } else { 5000 };
/// A Dota that has run this long without a report is called silent: the launch option is missing,
/// or Dota was started before the file was there. Dota takes some seconds to reach its menu.
const SILENT_MS: f64 = 60_000.0;
/// The phases a hero is picked and changed in. Auto close never restarts past them, so switching
/// it on in the middle of a game does not take the player out of it.
const DRAFT: [&str; 2] = ["DOTA_GAMERULES_STATE_HERO_SELECTION", "DOTA_GAMERULES_STATE_STRATEGY_TIME"];

/// What the owner keeps between Dota's posts.
#[derive(Debug, Default)]
pub struct MatchWatch {
    /// set to stop the listener's thread; None while none runs
    stop: Option<Arc<AtomicBool>>,
    /// why the listener could not open
    error: Option<String>,
    /// the file changed while Dota was open: Dota reads it at its next start
    restart: bool,
    /// the last report, while Dota is open
    last: Option<Report>,
    /// where Restart & play is: closing, force (Dota did not close), building, starting
    step: Option<&'static str>,
    /// a build that waits for Dota to close: the pak is open in the game until then
    owed: bool,
    /// the first hero Dota named in this match, by match id: a different one later is a swap
    first: Option<(Option<String>, String)>,
    swapped: bool,
    /// Auto close's countdown: the hero, and when it fires (ms). `plan_gen` stands a thread of an
    /// older countdown down
    plan: Option<(String, f64)>,
    plan_gen: u64,
    /// the hero the player cancelled the countdown for, in this match
    declined: Option<(Option<String>, String)>,
    /// when Dota was first seen running (ms), for calling it silent
    dota_since: Option<f64>,
}

/// A post taken in: true when it says something the last one did not. A post at all means Dota
/// read the file, so a restart is no longer owed.
fn take(w: &mut MatchWatch, r: Report) -> bool {
    w.restart = false;
    let changed = w.last.as_ref().is_none_or(|l| !l.same_as(&r));
    w.last = Some(r);
    changed
}

/// Dota closed: what it said of the match is over, and the file is read at the next start anyway.
fn closed(w: &mut MatchWatch) -> bool {
    let changed = w.last.is_some() || w.restart || w.plan.is_some();
    w.last = None;
    w.restart = false;
    // a countdown for a game that is gone
    w.plan = None;
    w.plan_gen += 1;
    changed
}

/// The hero in a report against the first one Dota named in this match: a different one later in
/// the same match is a swap, which Auto close must not restart for. Some((from, to)) the first time
/// it is seen; a new match starts over.
fn track_hero(w: &mut MatchWatch, r: &Report) -> Option<(String, String)> {
    let hero = r.short_hero()?;
    let first = w.first.as_ref().filter(|(id, _)| *id == r.match_id).map(|(_, h)| h.clone());
    match first {
        Some(first) if first != hero => {
            if w.swapped {
                return None;
            }
            w.swapped = true;
            Some((first, hero.to_string()))
        }
        Some(_) => None,
        None => {
            w.first = Some((r.match_id.clone(), hero.to_string()));
            w.swapped = false;
            w.declined = None;
            None
        }
    }
}

/// What decides whether Auto close restarts Dota.
#[derive(Clone, Copy)]
struct AutoFacts<'a> {
    on: bool,
    auto: bool,
    step: Option<&'static str>,
    phase: Option<&'a str>,
    hero: Option<&'a str>,
    swapped: bool,
    declined: bool,
    applied: Option<&'a str>,
    looks: usize,
}

/// The hero Auto close restarts for: only in the draft, once the hero is named, never after a
/// swap or a cancel, and only when there is something to put on or take off (what the pill's
/// Restart & play button offers).
fn auto_hero(f: &AutoFacts) -> Option<String> {
    let hero = f.hero?;
    let in_draft = f.phase.is_some_and(|p| DRAFT.contains(&p));
    let worth = f.looks > 0 || f.applied.is_some();
    (f.on && f.auto && f.step.is_none() && in_draft && !f.swapped && !f.declined && f.applied != Some(hero) && worth)
        .then(|| hero.to_string())
}

/// The builder's picks that dress this hero and are on.
fn looks_of(records: &[Value], hero: &str) -> usize {
    records
        .iter()
        .filter(|r| {
            crate::schema_build::is_item_pick(r)
                && r.get("enabled") != Some(&Value::Bool(false))
                && crate::match_hold::slot_heroes(r.get("slot").and_then(Value::as_str).unwrap_or("")).contains(&hero)
        })
        .count()
}

/// What else the pill needs of the app's state besides the watch.
struct Seen {
    on: bool,
    /// whether Steam starts Dota with -gamestateintegration
    flag: Option<bool>,
    /// the hero whose looks the build takes (settings matchHero)
    applied: Option<String>,
    /// the reported hero's looks that are on
    looks: usize,
    /// Auto close is on (settings matchAutoClose)
    auto: bool,
    /// Dota is running
    running: bool,
}

/// What the pill draws from.
fn state_of(w: &MatchWatch, seen: &Seen, now: f64) -> Value {
    let last = w.last.as_ref();
    let hero_id = last.and_then(Report::short_hero);
    json!({
        "on": seen.on,
        "listening": seen.on && w.stop.is_some() && w.error.is_none(),
        "error": w.error,
        "flag": seen.flag,
        "restart": w.restart,
        "heard": last.is_some(),
        "phase": last.and_then(|l| l.phase.clone()),
        "matchId": last.and_then(|l| l.match_id.clone()),
        "hero": last.and_then(|l| l.hero.clone()),
        "heroId": hero_id,
        "heroName": hero_id.map(crate::hero_names::display_name),
        "applied": seen.applied,
        "appliedName": seen.applied.as_deref().map(crate::hero_names::display_name),
        "looks": seen.looks,
        "step": w.step,
        "dotaRunning": seen.running,
        "silent": seen.running && last.is_none() && w.dota_since.is_some_and(|since| now - since >= SILENT_MS),
        "auto": seen.auto,
        "swapped": w.swapped,
        "countdownMs": w.plan.as_ref().map(|p| (p.1 - now).max(0.0) as u64),
    })
}

fn is_on(o: &Owner) -> bool {
    o.core().settings.get("matchMode").is_some_and(crate::js::truthy)
}

fn applied(o: &Owner) -> Option<String> {
    o.core().settings.get("matchHero").and_then(Value::as_str).filter(|h| !h.is_empty()).map(String::from)
}

fn set_applied(o: &Owner, hero: Option<&str>) {
    let _ = o.core().settings.set("matchHero", hero.map_or(Value::Null, |h| json!(h)));
}

/// Dota's launch options as Steam keeps them, and whether -gamestateintegration is among them.
/// Read off the lock: localconfig.vdf can run to a megabyte.
fn launch_options(o: &Owner) -> (Option<String>, Option<bool>) {
    let game = o.core().game();
    let g = game.as_deref();
    let options = crate::gamelang::launch_options(g);
    let flag = crate::gsi::launch_flag(options.as_deref(), crate::gamelang::steam_account_dir(g).is_some());
    (options, flag)
}

/// The state, with Steam's launch options read off the lock: with match mode on, or when `check`
/// asks for them (the dialog open, the window back in focus).
fn state(o: &Owner, check: bool) -> Value {
    let on = is_on(o);
    let flag = if on || check { launch_options(o).1 } else { None };
    let (running, now) = ((o.opts.dota_running)(), (o.opts.now)());
    let mut c = o.core();
    if !running {
        c.match_watch.dota_since = None;
    } else if c.match_watch.dota_since.is_none() {
        c.match_watch.dota_since = Some(now);
    }
    let looks = c.match_watch.last.as_ref().and_then(Report::short_hero).map_or(0, |h| looks_of(c.library.list(), h));
    let applied = c.settings.get("matchHero").and_then(Value::as_str).filter(|h| !h.is_empty()).map(String::from);
    let auto = c.settings.get("matchAutoClose").is_some_and(crate::js::truthy);
    state_of(&c.match_watch, &Seen { on, flag, applied, looks, auto, running }, now)
}

/// What Play opens. With match mode on and the flag missing from Steam's launch options, Dota is
/// started with it for this once (gsi.rs run_url): Dota started from Steam itself still lacks it,
/// which the pill says. Otherwise the plain link, as always.
pub fn launch_url(o: &Owner) -> String {
    const PLAIN: &str = "steam://rungameid/570";
    if !is_on(o) {
        return PLAIN.into();
    }
    match launch_options(o) {
        (_, Some(true)) => PLAIN.into(),
        (options, _) => {
            o.diag("match: Play adds -gamestateintegration for this start");
            crate::gsi::run_url(options.as_deref())
        }
    }
}

fn tell(o: &Owner) -> Value {
    let s = state(o, false);
    o.shell.event("match:changed", vec![s.clone()]);
    s
}

fn set_step(o: &Owner, step: Option<&'static str>) {
    o.core().match_watch.step = step;
    tell(o);
}

/// `{ ok: true, ...state }`, or `{ error }`.
fn answer(r: Result<Value, String>) -> Value {
    match r {
        Ok(v) => {
            let mut out = Map::new();
            out.insert("ok".into(), Value::Bool(true));
            if let Some(o) = v.as_object() {
                out.extend(o.clone());
            }
            Value::Object(out)
        }
        Err(e) => json!({ "error": e }),
    }
}

/// The looks built again for what match mode now holds back: at once with Dota closed, and when it
/// closes otherwise, since the game holds its paks open. `schemaPending` also has the next start
/// and Play build it, should the app close first.
fn rebuild(o: &Owner) {
    if (o.opts.dota_running)() {
        let mut c = o.core();
        c.match_watch.owed = true;
        let _ = c.settings.set("schemaPending", json!(true));
        drop(c);
        o.diag("match: the looks are built again once Dota closes");
    } else {
        drop(o.refresh_schema_in_background());
    }
}

/// The token the file gives Dota, made once and kept.
fn token(o: &Owner) -> String {
    let mut c = o.core();
    if let Some(t) = c.settings.get("matchModeToken").and_then(Value::as_str).filter(|t| !t.is_empty()) {
        return t.to_string();
    }
    let made = uuid::Uuid::new_v4().simple().to_string();
    let _ = c.settings.set("matchModeToken", json!(made));
    made
}

/// The file in place for the game in the settings; a change while Dota is open is owed a restart.
fn put_file(o: &Owner) -> Result<(), String> {
    let Some(game) = o.core().game() else {
        return Err(t("Сначала укажи путь к Dota 2 в настройках", &[]));
    };
    let token = token(o);
    match crate::gsi::write_cfg(&game, &token) {
        Ok(changed) => {
            if changed {
                o.diag(&format!("match: wrote {}", crate::gsi::cfg_path(&game).display()));
                if (o.opts.dota_running)() {
                    o.core().match_watch.restart = true;
                }
            }
            Ok(())
        }
        Err(e) => Err(t("Не удалось записать файл для Dota: {0}", &[json!(e.to_string())])),
    }
}

fn set_enabled(o: &Owner, on: bool) -> Value {
    if o.core().match_watch.step.is_some() {
        return answer(Ok(state(o, false)));
    }
    if on {
        if let Err(e) = put_file(o) {
            return answer(Err(e));
        }
        let _ = o.core().settings.set("matchMode", json!(true));
        open(o);
    } else {
        stop(o);
        if let Some(game) = o.core().game() {
            match crate::gsi::remove_cfg(&game) {
                Ok(true) => o.diag("match: removed the file for Dota"),
                Ok(false) => {}
                Err(e) => o.diag(&format!("match: the file for Dota stayed: {e}")),
            }
        }
        let _ = o.core().settings.set("matchMode", json!(false));
        set_applied(o, None);
        let mut c = o.core();
        c.match_watch.error = None;
        closed(&mut c.match_watch);
        c.match_watch.first = None;
        c.match_watch.swapped = false;
        c.match_watch.declined = None;
    }
    rebuild(o);
    answer(Ok(tell(o)))
}

/// Restart & play: the reported hero's looks built in place of whatever the game has, with Dota
/// closed for it and started again. On its own thread, the state held for no more than a step;
/// the pill follows it in `step`. With `force`, Dota is ended rather than asked.
fn restart(o: &Owner, force: bool) -> Value {
    if !is_on(o) {
        return answer(Err(t("Матч-режим выключен", &[])));
    }
    let hero = {
        let c = o.core();
        if c.match_watch.step.is_some_and(|s| s != "force") {
            drop(c);
            return answer(Ok(state(o, false)));
        }
        c.match_watch.last.as_ref().and_then(Report::short_hero).map(String::from)
    };
    let Some(hero) = hero else {
        return answer(Err(t("Dota ещё не сообщила, какой у тебя герой", &[])));
    };
    set_applied(o, Some(&hero));
    o.diag(&format!("match: restart and play as {hero}{}", if force { ", Dota ended" } else { "" }));
    {
        let mut c = o.core();
        c.match_watch.step = Some("closing");
        // Auto close's countdown, if one was running, is this restart
        c.match_watch.plan = None;
        c.match_watch.plan_gen += 1;
    }
    let me = o.me.clone();
    std::thread::spawn(move || {
        if let Some(o) = me.upgrade() {
            sequence(&o, &hero, force);
        }
    });
    answer(Ok(tell(o)))
}

/// Wait up to `ms` for Dota to be gone.
fn closes_within(o: &Owner, ms: u64) -> bool {
    let until = std::time::Instant::now() + Duration::from_millis(ms);
    while (o.opts.dota_running)() {
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    true
}

fn sequence(o: &Owner, hero: &str, force: bool) {
    if (o.opts.dota_running)() {
        set_step(o, Some("closing"));
        if let Err(e) = crate::game_watch::close_dota(force) {
            o.diag(&format!("match: closing Dota: {e}"));
        }
        if !closes_within(o, CLOSE_MS) {
            o.diag("match: Dota did not close");
            set_step(o, Some("force"));
            return;
        }
        std::thread::sleep(Duration::from_millis(SETTLE_MS));
    }
    set_step(o, Some("building"));
    let started = (o.opts.now)();
    let out = o.refresh_schema_in_background().recv().unwrap_or(Value::Null);
    let ms = ((o.opts.now)() - started).max(0.0).round();
    // a build that failed or was cancelled still starts the game: a missed reconnect costs an
    // abandon, a missing look costs nothing
    let error = out.get("error").and_then(Value::as_str).map(String::from);
    o.diag(&format!(
        "match: built {hero} in {ms} ms{}",
        error.as_deref().map(|e| format!(", {e}")).unwrap_or_default()
    ));
    o.shell.event(
        "match:built",
        vec![json!({ "heroId": hero, "heroName": crate::hero_names::display_name(hero), "ms": ms, "error": error })],
    );
    set_step(o, Some("starting"));
    crate::owner_app::launch(o);
    set_step(o, None);
}

/// Whom Auto close would restart for now, from the state as it is.
fn auto_want(o: &Owner) -> Option<String> {
    let c = o.core();
    let w = &c.match_watch;
    let last = w.last.as_ref();
    let hero = last.and_then(Report::short_hero);
    let applied = c.settings.get("matchHero").and_then(Value::as_str).filter(|h| !h.is_empty());
    let declined = match (&w.declined, last) {
        (Some((id, h)), Some(l)) => *id == l.match_id && Some(h.as_str()) == hero,
        _ => false,
    };
    auto_hero(&AutoFacts {
        on: c.settings.get("matchMode").is_some_and(crate::js::truthy),
        auto: c.settings.get("matchAutoClose").is_some_and(crate::js::truthy),
        step: w.step,
        phase: last.and_then(|l| l.phase.as_deref()),
        hero,
        swapped: w.swapped,
        declined,
        applied,
        looks: hero.map_or(0, |h| looks_of(c.library.list(), h)),
    })
}

/// Start the countdown, stand it down, or leave it, as the state now says. The caller tells the
/// window.
fn consider_auto(o: &Owner) {
    let want = auto_want(o);
    let planned = o.core().match_watch.plan.as_ref().map(|p| p.0.clone());
    match (want, planned) {
        (Some(h), Some(p)) if h == p => {}
        (Some(h), _) => schedule(o, h),
        (None, Some(_)) => {
            unplan(o);
            o.diag("match: auto close stood down");
        }
        (None, None) => {}
    }
}

fn unplan(o: &Owner) -> bool {
    let mut c = o.core();
    let had = c.match_watch.plan.take().is_some();
    c.match_watch.plan_gen += 1;
    had
}

/// The countdown: a thread that waits and then looks again, since the phase, the hero or a swap can
/// change while it runs.
fn schedule(o: &Owner, hero: String) {
    let gen = {
        let mut c = o.core();
        let w = &mut c.match_watch;
        w.plan_gen += 1;
        w.plan = Some((hero.clone(), (o.opts.now)() + AUTO_MS as f64));
        w.plan_gen
    };
    o.diag(&format!("match: auto close restarts Dota for {hero} in {} s", AUTO_MS / 1000));
    let me = o.me.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(AUTO_MS));
        if let Some(o) = me.upgrade() {
            fire(&o, gen);
        }
    });
}

fn fire(o: &Owner, gen: u64) {
    {
        let mut c = o.core();
        if c.match_watch.plan_gen != gen {
            return;
        }
        c.match_watch.plan = None;
    }
    match auto_want(o) {
        Some(hero) => {
            o.diag(&format!("match: auto close restarts Dota for {hero}"));
            restart(o, false);
        }
        None => {
            o.diag("match: auto close stood down");
            tell(o);
        }
    }
}

fn set_auto(o: &Owner, on: bool) -> Value {
    let _ = o.core().settings.set("matchAutoClose", json!(on));
    o.diag(&format!("match: auto close {}", if on { "on" } else { "off" }));
    if on {
        consider_auto(o);
    } else {
        unplan(o);
    }
    answer(Ok(tell(o)))
}

/// The player cancels the countdown: no restart for this hero in this match.
fn cancel_auto(o: &Owner) -> Value {
    {
        let mut c = o.core();
        let w = &mut c.match_watch;
        if let Some((hero, _)) = w.plan.take() {
            w.plan_gen += 1;
            w.declined = Some((w.last.as_ref().and_then(|l| l.match_id.clone()), hero));
            drop(c);
            o.diag("match: auto close cancelled by the player");
        }
    }
    answer(Ok(tell(o)))
}

/// The listener, unless one runs. A listener stopped a moment ago lets go of the port within a
/// turn of its loop, so a busy port is asked again before it counts as somebody else's.
fn open(o: &Owner) {
    if o.core().match_watch.stop.is_some() {
        return;
    }
    let mut bound = crate::gsi::listen();
    for _ in 0..5 {
        match &bound {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                std::thread::sleep(Duration::from_millis(100));
                bound = crate::gsi::listen();
            }
            _ => break,
        }
    }
    let listener = match bound {
        Ok(l) => l,
        Err(e) => {
            o.diag(&format!("match: no listener on port {}: {e}", crate::gsi::PORT));
            o.core().match_watch.error = Some(if e.kind() == std::io::ErrorKind::AddrInUse {
                t("Порт {0} занят другой программой: Dota не сможет сообщить о матче", &[json!(crate::gsi::PORT)])
            } else {
                e.to_string()
            });
            return;
        }
    };
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut c = o.core();
        c.match_watch.error = None;
        c.match_watch.stop = Some(stop.clone());
    }
    o.diag(&format!("match: listening on 127.0.0.1:{}", crate::gsi::PORT));
    let token = token(o);
    let me = o.me.clone();
    std::thread::spawn(move || run(&me, &listener, &stop, &token));
}

fn stop(o: &Owner) {
    if let Some(s) = o.core().match_watch.stop.take() {
        s.store(true, Ordering::SeqCst);
        o.diag("match: listener stopped");
    }
}

/// The listener's loop: each post answered, read, and told when it changes something. It ends
/// when match mode goes off or the owner is gone.
fn run(me: &Weak<Owner>, listener: &TcpListener, stop: &AtomicBool, token: &str) {
    if listener.set_nonblocking(true).is_err() {
        return;
    }
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((mut sock, _)) => {
                // Windows hands the accepted socket the listener's mode
                let _ = sock.set_nonblocking(false);
                let body = crate::gsi::take_post(&mut sock);
                drop(sock);
                let Some(o) = me.upgrade() else { break };
                if let Some(r) = body.and_then(|b| crate::gsi::parse(&b, token)) {
                    took(&o, r);
                }
            }
            Err(_) => {
                if me.strong_count() == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        }
    }
}

fn took(o: &Owner, r: Report) {
    let line = r.log_line();
    let (changed, swap) = {
        let mut c = o.core();
        let swap = track_hero(&mut c.match_watch, &r);
        (take(&mut c.match_watch, r), swap)
    };
    if changed {
        o.diag(&line);
        if let Some((from, to)) = swap {
            o.diag(&format!("match: the hero changed from {from} to {to}, auto close is off for this match"));
        }
        consider_auto(o);
        tell(o);
    }
}

/// Dota opened or closed, as the game watch saw it (owner_watch.rs). Every close but Restart &
/// play's own puts the build back to no hero's looks: a player quitting in the middle of a match
/// looks the same to the app as a crash, and nobody should be left in the player's looks. After a
/// crash the pill offers Restart & play again.
pub fn on_running(o: &Owner, open: bool) {
    if open {
        o.core().match_watch.dota_since = Some((o.opts.now)());
        if is_on(o) {
            tell(o);
            // a minute without a report from a running Dota is called silent: told when it is
            let me = o.me.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(SILENT_MS as u64 + 500));
                if let Some(o) = me.upgrade() {
                    if is_on(&o) {
                        tell(&o);
                    }
                }
            });
        }
        return;
    }
    let (step, owed, told) = {
        let mut c = o.core();
        let w = &mut c.match_watch;
        let step = w.step;
        // closed by the player while the pill offered to end it: the hero's looks are built, and
        // Play starts the game
        if step == Some("force") {
            w.step = None;
        }
        let owed = std::mem::take(&mut w.owed);
        (step, owed, closed(w))
    };
    // Restart & play's own close: the sequence builds and starts the game itself
    if step.is_some_and(|s| s != "force") {
        return;
    }
    let mut build = owed || step == Some("force");
    // a close while the pill offered Force close is the player finishing Restart & play by hand: the
    // hero stays, and the build is for them
    if is_on(o) && step != Some("force") {
        if let Some(hero) = applied(o) {
            o.diag(&format!("match: Dota closed, {hero}'s looks come off"));
            set_applied(o, None);
            build = true;
        }
    }
    if told {
        o.diag("match: Dota closed");
    }
    if build {
        drop(o.refresh_schema_in_background());
    }
    if told || build {
        tell(o);
    }
}

/// At the app's start, with match mode on: the file put right (a new game folder, a token that
/// changed) and the listener opened. A hero kept from a match Dota is no longer open for is let
/// go: whether that match ended cannot be known, and nobody should be left in the player's looks.
pub fn start(o: &Arc<Owner>) {
    if !is_on(o) {
        return;
    }
    if let Err(e) = put_file(o) {
        o.diag(&format!("match: {e}"));
    }
    if applied(o).is_some() && !(o.opts.dota_running)() {
        set_applied(o, None);
        drop(o.refresh_schema_in_background());
    }
    open(o);
}

#[cfg(test)]
#[path = "owner_match_tests.rs"]
mod tests;
