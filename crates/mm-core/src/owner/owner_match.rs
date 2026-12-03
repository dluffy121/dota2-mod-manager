//! Match mode, its first step: what Dota reports of the player's own match (game/gsi.rs), taken in
//! and told to the status bar's pill (renderer/shell/MatchPill.tsx). The only thing written into
//! the game is the file that tells Dota where to post; building only the picked hero's looks into
//! the game comes after this.
//!
//! Every change Dota reports goes to the app's log as Dota said it (the match id aside, gsi.rs
//! log_line), so a real match shows which of its states Dota sends and when the hero arrives,
//! before anything is built on them.

use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::gsi::Report;
use crate::i18n::t;
use crate::owner::{arg, Owner, R};

pub const CHANNELS: &[&str] = &["match:state", "match:setEnabled"];

pub fn handle(o: &Owner, channel: &str, args: &[Value]) -> Option<R> {
    CHANNELS.contains(&channel).then(|| {
        Ok(match channel {
            "match:setEnabled" => set_enabled(o, crate::js::truthy(&arg(args, 0))),
            _ => state(o),
        })
    })
}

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

/// What the pill draws from. `flag`: whether Steam starts Dota with -gamestateintegration.
fn state_of(w: &MatchWatch, on: bool, flag: Option<bool>) -> Value {
    let last = w.last.as_ref();
    let hero_id = last.and_then(Report::short_hero);
    json!({
        "on": on,
        "listening": on && w.stop.is_some() && w.error.is_none(),
        "error": w.error,
        "flag": flag,
        "restart": w.restart,
        "heard": last.is_some(),
        "phase": last.and_then(|l| l.phase.clone()),
        "matchId": last.and_then(|l| l.match_id.clone()),
        "hero": last.and_then(|l| l.hero.clone()),
        "heroId": hero_id,
        "heroName": hero_id.map(crate::hero_names::display_name),
    })
}

fn is_on(o: &Owner) -> bool {
    o.core().settings.get("matchMode").is_some_and(crate::js::truthy)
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
    state_of(&o.core().match_watch, on, flag)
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
        let mut c = o.core();
        c.match_watch.error = None;
        closed(&mut c.match_watch);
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
    let changed = take(&mut o.core().match_watch, r);
    if changed {
        o.diag(&line);
        tell(o);
    }
}

/// Dota opened or closed, as the game watch saw it (owner_watch.rs).
pub fn on_running(o: &Owner, open: bool) {
    if open || !is_on(o) {
        return;
    }
    if closed(&mut o.core().match_watch) {
        o.diag("match: Dota closed");
        tell(o);
    }
}

/// At the app's start, with match mode on: the file put right (a new game folder, a token that
/// changed) and the listener opened.
pub fn start(o: &Arc<Owner>) {
    if !is_on(o) {
        return;
    }
    if let Err(e) = put_file(o) {
        o.diag(&format!("match: {e}"));
    }
    open(o);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(phase: &str, hero: Option<&str>) -> Report {
        Report { phase: Some(phase.into()), hero: hero.map(String::from), ..Default::default() }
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
        let s = state_of(&w, true, Some(true));
        assert_eq!(s["heard"], json!(true));
        assert_eq!(s["phase"], json!("DOTA_GAMERULES_STATE_STRATEGY_TIME"));
        assert_eq!(s["hero"], json!("npc_dota_hero_zuus"));
        assert_eq!(s["heroId"], json!("zuus"));
        assert_eq!(s["heroName"], json!("Zeus"));
        assert_eq!(s["listening"], json!(false), "no listener runs in this test");
    }

    #[test]
    fn nothing_heard_is_a_state_of_its_own() {
        let w = MatchWatch { error: Some("busy".into()), ..Default::default() };
        let s = state_of(&w, true, Some(false));
        assert_eq!(
            (s["heard"].clone(), s["heroId"].clone(), s["flag"].clone()),
            (json!(false), Value::Null, json!(false))
        );
        assert_eq!(s["error"], json!("busy"));
    }
}
