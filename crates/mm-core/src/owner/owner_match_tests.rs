//! Match mode's watch and its owner-level flows: what Dota's posts do, Restart & play, and Auto close
//! (owner_match.rs). The countdown is long enough in a test that a state read, which looks at Steam's
//! own files, cannot outlast it.

use super::*;
use crate::owner::{Options, Shell};
use std::sync::Mutex;

fn report(phase: &str, hero: Option<&str>) -> Report {
    Report { phase: Some(phase.into()), hero: hero.map(String::from), ..Default::default() }
}

fn seen(on: bool) -> Seen {
    Seen { on, flag: Some(true), applied: None, looks: 0, auto: false, running: false }
}

fn report_in(phase: &str, hero: &str, match_id: &str) -> Report {
    Report {
        phase: Some(phase.into()),
        hero: Some(format!("npc_dota_hero_{hero}")),
        match_id: Some(match_id.into()),
        ..Default::default()
    }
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
    let s = state_of(&w, &Seen { applied: Some("zuus".into()), looks: 3, ..seen(true) }, 0.0);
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
    let s = state_of(&w, &Seen { flag: Some(false), ..seen(true) }, 0.0);
    assert_eq!((s["heard"].clone(), s["heroId"].clone(), s["flag"].clone()), (json!(false), Value::Null, json!(false)));
    assert_eq!(s["error"], json!("busy"));
}

#[test]
fn a_different_hero_in_the_same_match_is_a_swap_and_a_new_match_starts_over() {
    let mut w = MatchWatch::default();
    let draft = DRAFT[1];
    assert_eq!(track_hero(&mut w, &report_in(draft, "luna", "1")), None);
    assert_eq!(track_hero(&mut w, &report_in(draft, "luna", "1")), None);
    assert!(!w.swapped);
    assert_eq!(track_hero(&mut w, &report_in(draft, "axe", "1")), Some(("luna".into(), "axe".into())));
    assert!(w.swapped);
    assert_eq!(track_hero(&mut w, &report_in(draft, "luna", "1")), None, "told once");
    assert!(w.swapped, "and stays a swap for the match");
    assert_eq!(track_hero(&mut w, &report_in(draft, "pudge", "2")), None);
    assert!(!w.swapped, "a new match starts over");
    assert_eq!(w.first, Some((Some("2".to_string()), "pudge".to_string())));
    // no hero yet is nothing to compare
    assert_eq!(track_hero(&mut w, &Report::default()), None);
}

#[test]
fn auto_close_restarts_only_in_the_draft_for_a_hero_with_something_to_change() {
    let base = AutoFacts {
        on: true,
        auto: true,
        step: None,
        phase: Some(DRAFT[1]),
        hero: Some("luna"),
        swapped: false,
        declined: false,
        applied: None,
        looks: 3,
    };
    assert_eq!(auto_hero(&base).as_deref(), Some("luna"));
    assert_eq!(auto_hero(&AutoFacts { phase: Some(DRAFT[0]), ..base }).as_deref(), Some("luna"));
    // each of these alone stands it down
    let stops = [
        AutoFacts { on: false, ..base },
        AutoFacts { auto: false, ..base },
        AutoFacts { step: Some("building"), ..base },
        AutoFacts { phase: Some("DOTA_GAMERULES_STATE_PRE_GAME"), ..base },
        AutoFacts { phase: Some("DOTA_GAMERULES_STATE_GAME_IN_PROGRESS"), ..base },
        AutoFacts { phase: None, ..base },
        AutoFacts { hero: None, ..base },
        AutoFacts { swapped: true, ..base },
        AutoFacts { declined: true, ..base },
        AutoFacts { applied: Some("luna"), ..base },
        AutoFacts { looks: 0, ..base },
    ];
    for (i, f) in stops.iter().enumerate() {
        assert_eq!(auto_hero(f), None, "case {i}");
    }
    // nothing equipped for her, but another hero's looks are in the game: they have to come out
    assert_eq!(auto_hero(&AutoFacts { looks: 0, applied: Some("axe"), ..base }).as_deref(), Some("luna"));
}

#[test]
fn the_countdown_and_a_silent_dota_are_told_from_the_clock() {
    let mut w = MatchWatch { plan: Some(("luna".into(), 13_000.0)), ..Default::default() };
    let s = state_of(&w, &seen(true), 10_000.0);
    assert_eq!(s["countdownMs"], json!(3000));
    assert_eq!(state_of(&w, &seen(true), 20_000.0)["countdownMs"], json!(0), "never below zero");
    w.plan = None;
    assert_eq!(state_of(&w, &seen(true), 0.0)["countdownMs"], Value::Null);
    // Dota running for a minute without a post is silent; one that posted is not
    w.dota_since = Some(1_000.0);
    let running = Seen { running: true, ..seen(true) };
    assert_eq!(state_of(&w, &running, 30_000.0)["silent"], json!(false), "Dota is still starting");
    assert_eq!(state_of(&w, &running, 61_000.0)["silent"], json!(true));
    assert_eq!(state_of(&w, &seen(true), 61_000.0)["silent"], json!(false), "not running is not silent");
    take(&mut w, report("DOTA_GAMERULES_STATE_PRE_GAME", None));
    assert_eq!(state_of(&w, &running, 61_000.0)["silent"], json!(false), "a post proves it");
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

/// Equip one look for `hero`, as a library record the way the builder keeps it.
fn equip(o: &Owner, hero: &str) {
    let rec = json!({
        "id": format!("p-{hero}"), "categoryId": "cosmetic", "slot": format!("item:{hero}:head"),
        "itemId": "1", "enabled": true, "files": []
    });
    o.core().library.push_record(rec, None).unwrap();
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let until = std::time::Instant::now() + Duration::from_secs(20);
    while !done() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(done(), "{what}");
}

#[test]
fn auto_close_restarts_by_itself_once_the_hero_is_named_in_the_draft() {
    let (o, told, ud) = owner(json!({ "matchMode": true, "matchAutoClose": true }));
    equip(&o, "luna");
    took(&o, report_in(DRAFT[1], "luna", "m1"));
    assert!(o.core().match_watch.plan.is_some(), "the countdown is running");
    wait_for("the game was started", || !told.opened.lock().unwrap().is_empty());
    wait_for("the sequence ended", || o.core().match_watch.step.is_none());
    assert_eq!(applied(&o).as_deref(), Some("luna"));
    assert!(o.core().match_watch.plan.is_none());
    // told again with the same hero and phase, and nothing is scheduled: she is in the game
    took(&o, report_in(DRAFT[0], "luna", "m1"));
    assert!(o.core().match_watch.plan.is_none());
    drop(o);
    let _ = std::fs::remove_dir_all(ud);
}

#[test]
fn auto_close_stands_down_for_a_swap_a_cancel_the_game_and_its_own_switch() {
    let (o, told, ud) = owner(json!({ "matchMode": true, "matchAutoClose": true }));
    equip(&o, "luna");
    equip(&o, "axe");
    let quiet = |o: &Owner| {
        std::thread::sleep(Duration::from_millis(AUTO_MS + 500));
        assert!(told.opened.lock().unwrap().is_empty(), "no restart");
        assert!(applied(o).is_none() && o.core().match_watch.step.is_none());
    };
    // a swap during the countdown
    took(&o, report_in(DRAFT[1], "luna", "m1"));
    assert!(o.core().match_watch.plan.is_some());
    took(&o, report_in(DRAFT[1], "axe", "m1"));
    assert!(o.core().match_watch.plan.is_none(), "the hero changed: the countdown is gone");
    assert!(o.core().match_watch.swapped);
    // and the swapped match is never restarted for, whichever hero it ends on
    took(&o, report_in(DRAFT[0], "luna", "m1"));
    assert!(o.core().match_watch.plan.is_none());
    // a new match, cancelled by the player
    took(&o, report_in(DRAFT[1], "luna", "m2"));
    assert!(o.core().match_watch.plan.is_some());
    assert_eq!(cancel_auto(&o)["ok"], json!(true));
    assert!(o.core().match_watch.plan.is_none());
    consider_auto(&o);
    assert!(o.core().match_watch.plan.is_none(), "a cancel holds for this hero in this match");
    // the game itself is no place to restart from
    took(&o, report_in("DOTA_GAMERULES_STATE_GAME_IN_PROGRESS", "axe", "m3"));
    assert!(o.core().match_watch.plan.is_none());
    // switched off in the middle of the countdown
    took(&o, report_in(DRAFT[1], "axe", "m4"));
    assert!(o.core().match_watch.plan.is_some());
    assert_eq!(set_auto(&o, false)["auto"], json!(false));
    assert!(o.core().match_watch.plan.is_none());
    quiet(&o);
    drop(o);
    let _ = std::fs::remove_dir_all(ud);
}
