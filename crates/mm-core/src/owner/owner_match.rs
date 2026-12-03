//! Match mode: the item builder's looks on the player's own hero only, so every other player keeps
//! the cosmetics they chose. Dota reports the player's match (game/gsi.rs) and the status bar's pill
//! shows it (renderer/shell/MatchPill.tsx); the build leaves out the picks of every other hero
//! (schema/match_hold.rs), and of every hero outside a match.
//!
//! Dota reads its paks only when it starts, so a hero picked in the draft needs a restart:
//! Restart & play closes Dota, builds the hero's looks and starts it again, and the player
//! reconnects. When Dota closes any other way, the build goes back to no hero's looks.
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

pub const CHANNELS: &[&str] = &["match:state", "match:setEnabled", "match:restart"];

pub fn handle(o: &Owner, channel: &str, args: &[Value]) -> Option<R> {
    CHANNELS.contains(&channel).then(|| {
        Ok(match channel {
            "match:setEnabled" => set_enabled(o, crate::js::truthy(&arg(args, 0))),
            "match:restart" => restart(o, crate::js::truthy(&arg(args, 0))),
            _ => state(o),
        })
    })
}

/// How long Dota gets to close when asked, before the pill offers to end it.
const CLOSE_MS: u64 = 5000;
/// After Dota is gone, before it is started again: Steam can still count a game it just saw end
/// as running for a moment, and drop the start.
const SETTLE_MS: u64 = 1500;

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
    let changed = w.last.is_some() || w.restart;
    w.last = None;
    w.restart = false;
    changed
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
}

/// What the pill draws from.
fn state_of(w: &MatchWatch, seen: &Seen) -> Value {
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

/// The state, with Steam's launch options read off the lock.
fn state(o: &Owner) -> Value {
    let on = is_on(o);
    let flag = if on { launch_options(o).1 } else { None };
    let c = o.core();
    let looks = c.match_watch.last.as_ref().and_then(Report::short_hero).map_or(0, |h| looks_of(c.library.list(), h));
    let applied = c.settings.get("matchHero").and_then(Value::as_str).filter(|h| !h.is_empty()).map(String::from);
    state_of(&c.match_watch, &Seen { on, flag, applied, looks })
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
    let s = state(o);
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
        return answer(Ok(state(o)));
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
            return answer(Ok(state(o)));
        }
        c.match_watch.last.as_ref().and_then(Report::short_hero).map(String::from)
    };
    let Some(hero) = hero else {
        return answer(Err(t("Dota ещё не сообщила, какой у тебя герой", &[])));
    };
    set_applied(o, Some(&hero));
    o.diag(&format!("match: restart and play as {hero}{}", if force { ", Dota ended" } else { "" }));
    o.core().match_watch.step = Some("closing");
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
    let changed = take(&mut o.core().match_watch, r);
    if changed {
        o.diag(&line);
        tell(o);
    }
}

/// Dota opened or closed, as the game watch saw it (owner_watch.rs). Every close but Restart &
/// play's own puts the build back to no hero's looks: a player quitting in the middle of a match
/// looks the same to the app as a crash, and nobody should be left in the player's looks. After a
/// crash the pill offers Restart & play again.
pub fn on_running(o: &Owner, open: bool) {
    if open {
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
mod tests {
    use super::*;
    use crate::owner::{Options, Shell};
    use std::sync::Mutex;

    fn report(phase: &str, hero: Option<&str>) -> Report {
        Report { phase: Some(phase.into()), hero: hero.map(String::from), ..Default::default() }
    }

    fn seen(on: bool) -> Seen {
        Seen { on, flag: Some(true), applied: None, looks: 0 }
    }

    #[test]
    fn only_a_change_is_told_and_a_post_settles_the_restart() {
        let mut w = MatchWatch { restart: true, ..Default::default() };
        assert!(take(&mut w, report("DOTA_GAMERULES_STATE_HERO_SELECTION", None)));
        assert!(!w.restart, "Dota posting means it read the file");
        assert!(!take(&mut w, report("DOTA_GAMERULES_STATE_HERO_SELECTION", None)), "a heartbeat");
        assert!(take(&mut w, report("DOTA_GAMERULES_STATE_HERO_SELECTION", Some("npc_dota_hero_luna"))));
        assert!(closed(&mut w));
        assert!(!closed(&mut w), "closed twice is told once");
        assert!(w.last.is_none());
    }

    #[test]
    fn the_pill_gets_the_hero_by_the_builders_id_and_by_name() {
        let mut w = MatchWatch::default();
        take(&mut w, report("DOTA_GAMERULES_STATE_STRATEGY_TIME", Some("npc_dota_hero_zuus")));
        let s = state_of(&w, &Seen { applied: Some("zuus".into()), looks: 3, ..seen(true) });
        assert_eq!(s["heard"], json!(true));
        assert_eq!(s["phase"], json!("DOTA_GAMERULES_STATE_STRATEGY_TIME"));
        assert_eq!(s["hero"], json!("npc_dota_hero_zuus"));
        assert_eq!(s["heroId"], json!("zuus"));
        assert_eq!(s["heroName"], json!("Zeus"));
        assert_eq!(
            (s["applied"].clone(), s["appliedName"].clone(), s["looks"].clone()),
            (json!("zuus"), json!("Zeus"), json!(3))
        );
        assert_eq!(s["listening"], json!(false), "no listener runs in this test");
    }

    #[test]
    fn nothing_heard_is_a_state_of_its_own() {
        let w = MatchWatch { error: Some("busy".into()), ..Default::default() };
        let s = state_of(&w, &Seen { flag: Some(false), ..seen(true) });
        assert_eq!(
            (s["heard"].clone(), s["heroId"].clone(), s["flag"].clone()),
            (json!(false), Value::Null, json!(false))
        );
        assert_eq!(s["error"], json!("busy"));
    }

    #[test]
    fn a_heros_looks_are_its_own_and_shared_picks_that_are_on() {
        let recs = vec![
            json!({ "categoryId": "cosmetic", "slot": "item:luna:head", "itemId": "1" }),
            json!({ "categoryId": "cosmetic", "slot": "item:luna+axe:weapon", "itemId": "2" }),
            json!({ "categoryId": "cosmetic", "slot": "item:luna:back", "itemId": "3", "enabled": false }),
            json!({ "categoryId": "cosmetic", "slot": "item:axe:head", "itemId": "4" }),
            json!({ "categoryId": "imported", "name": "DR_Arc" }),
        ];
        assert_eq!(looks_of(&recs, "luna"), 2);
        assert_eq!(looks_of(&recs, "axe"), 2);
        assert_eq!(looks_of(&recs, "zuus"), 0);
    }

    #[derive(Default)]
    struct Told {
        events: Mutex<Vec<(String, Value)>>,
        opened: Mutex<Vec<String>>,
    }
    impl Shell for Told {
        fn event(&self, channel: &str, args: Vec<Value>) {
            self.events.lock().unwrap().push((channel.to_string(), args.into_iter().next().unwrap_or(Value::Null)));
        }
        fn request(&self, method: &str, args: Vec<Value>) -> Result<Value, String> {
            if method == "shell.openExternal" {
                self.opened.lock().unwrap().push(args.first().map(crate::js::string).unwrap_or_default());
            }
            Ok(Value::Null)
        }
    }

    fn now() -> f64 {
        crate::net_fetch::now_ms()
    }

    fn owner(settings: Value) -> (Arc<Owner>, Arc<Told>, std::path::PathBuf) {
        let ud = std::env::temp_dir().join(format!("mm-owner-match-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&ud).unwrap();
        std::fs::write(ud.join("settings.json"), settings.to_string()).unwrap();
        let told = Arc::new(Told::default());
        let o = Owner::start(
            Options {
                user_data: ud.clone(),
                app_version: "9.9.9".into(),
                app_root: ud.clone(),
                downloads: ud.clone(),
                uninstall: false,
                system_languages: None,
                find_game: Box::new(|| None),
                dota_running: Box::new(|| false),
                now,
            },
            told.clone(),
        );
        (o, told, ud)
    }

    #[test]
    fn restart_and_play_keeps_the_hero_builds_and_starts_the_game() {
        let (o, told, ud) = owner(json!({ "matchMode": true }));
        assert!(restart(&o, false).get("error").is_some(), "no hero reported yet");
        took(&o, report("DOTA_GAMERULES_STATE_STRATEGY_TIME", Some("npc_dota_hero_luna")));
        assert_eq!(restart(&o, false)["ok"], json!(true));
        // done once the window has been told the sequence ended, which comes after the step is cleared
        let ended = || {
            let events = told.events.lock().unwrap();
            let last = events.iter().rev().find(|(c, _)| c == "match:changed").map(|(_, v)| v["step"].clone());
            !told.opened.lock().unwrap().is_empty() && last == Some(Value::Null)
        };
        let until = std::time::Instant::now() + Duration::from_secs(20);
        while !ended() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(applied(&o).as_deref(), Some("luna"));
        assert!(o.core().match_watch.step.is_none(), "the sequence ran to its end");
        let opened = told.opened.lock().unwrap().clone();
        assert_eq!(opened.len(), 1);
        assert!(opened[0].starts_with("steam://"), "{opened:?}");
        let events = told.events.lock().unwrap().clone();
        let built = events.iter().find(|(c, _)| c == "match:built").expect("the build is told");
        assert_eq!((built.1["heroId"].clone(), built.1["heroName"].clone()), (json!("luna"), json!("Luna")));
        let steps: Vec<Value> =
            events.iter().filter(|(c, _)| c == "match:changed").map(|(_, v)| v["step"].clone()).collect();
        assert!(steps.contains(&json!("building")) && steps.contains(&json!("starting")), "{steps:?}");
        assert_eq!(steps.last(), Some(&Value::Null));
        drop(o);
        let _ = std::fs::remove_dir_all(ud);
    }

    #[test]
    fn every_close_of_dota_lets_the_hero_go_but_restart_and_plays_own() {
        let (o, _told, ud) = owner(json!({ "matchMode": true, "matchHero": "luna" }));
        // Restart & play closing Dota itself: the hero stays for the reconnect
        for step in ["closing", "building", "starting"] {
            took(&o, report("DOTA_GAMERULES_STATE_STRATEGY_TIME", Some("npc_dota_hero_luna")));
            o.core().match_watch.step = Some(step);
            on_running(&o, false);
            assert_eq!(applied(&o).as_deref(), Some("luna"), "{step}");
        }
        // the player closing Dota while the pill offers Force close finishes the restart by hand
        took(&o, report("DOTA_GAMERULES_STATE_STRATEGY_TIME", Some("npc_dota_hero_luna")));
        o.core().match_watch.step = Some("force");
        on_running(&o, false);
        assert_eq!(applied(&o).as_deref(), Some("luna"));
        assert_eq!(o.core().match_watch.step, None);
        // any other close, in the game or after it, takes her looks off
        o.core().match_watch.step = None;
        for phase in ["DOTA_GAMERULES_STATE_GAME_IN_PROGRESS", "DOTA_GAMERULES_STATE_POST_GAME"] {
            set_applied(&o, Some("luna"));
            took(&o, report(phase, Some("npc_dota_hero_luna")));
            on_running(&o, false);
            assert_eq!(applied(&o), None, "{phase}");
        }
        drop(o);
        let _ = std::fs::remove_dir_all(ud);
    }
}
