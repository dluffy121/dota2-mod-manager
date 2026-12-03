//! Match mode's hold on the item builder's picks (owner/owner_match.rs). With match mode on, the
//! build takes only the picks of the hero the player is in a match with, and outside a match none
//! that dress a hero: every other player on a hero keeps the cosmetics they chose.
//!
//! The library is not changed. A held pick stays on in it, and its tick and the hero's looks say so;
//! only the copy of the records a build works from has it off, marked `heldForMatch` so the build
//! keeps what it made of it (schema_build.rs) and the hero's next match is quick to build. Turning
//! match mode off builds every pick again, and nothing has to be put back.
//!
//! A look that dresses no hero (a courier, wards, the HUD, the weather) is never held.

use serde_json::Value;

use crate::schema_build::is_item_pick;
use crate::settings::Settings;

/// Whom the build is for, from the settings: None with match mode off (every pick), Some(None)
/// outside a match (no hero's), Some(Some("luna")) in one.
pub fn target(settings: &Settings) -> Option<Option<String>> {
    if !settings.get("matchMode").is_some_and(crate::js::truthy) {
        return None;
    }
    Some(settings.get("matchHero").and_then(Value::as_str).map(short).filter(|h| !h.is_empty()).map(String::from))
}

fn short(hero: &str) -> &str {
    hero.strip_prefix("npc_dota_hero_").unwrap_or(hero)
}

/// The heroes a builder slot dresses: item:luna:head is luna's, item:axe+lina:weapon both's, and
/// a slot of no hero (item::courier, hud) nobody's.
pub fn slot_heroes(slot: &str) -> Vec<&str> {
    let Some((heroes, _)) = slot.strip_prefix("item:").and_then(|r| r.split_once(':')) else { return Vec::new() };
    heroes.split('+').map(short).filter(|h| !h.is_empty()).collect()
}

/// Whether match mode leaves this record out of the build.
pub fn held(rec: &Value, target: Option<&Option<String>>) -> bool {
    let Some(target) = target else { return false };
    if !is_item_pick(rec) || rec.get("enabled") == Some(&Value::Bool(false)) {
        return false;
    }
    let heroes = slot_heroes(rec.get("slot").and_then(Value::as_str).unwrap_or(""));
    !heroes.is_empty() && target.as_deref().is_none_or(|h| !heroes.contains(&h))
}

/// The records as a build sees them: the held picks off, and marked.
pub fn as_built(records: &[Value], settings: &Settings) -> Vec<Value> {
    let t = target(settings);
    records
        .iter()
        .map(|r| {
            let mut copy = r.clone();
            if held(r, t.as_ref()) {
                copy["enabled"] = Value::Bool(false);
                copy["heldForMatch"] = Value::Bool(true);
            }
            copy
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pick(slot: &str) -> Value {
        json!({ "categoryId": "cosmetic", "slot": slot, "itemId": "1" })
    }

    #[test]
    fn a_slot_names_its_heroes_in_either_form() {
        assert_eq!(slot_heroes("item:luna:head"), vec!["luna"]);
        assert_eq!(slot_heroes("item:axe+lina:weapon"), vec!["axe", "lina"]);
        assert_eq!(slot_heroes("item:npc_dota_hero_axe:head"), vec!["axe"]);
        assert!(slot_heroes("item::courier").is_empty());
        assert!(slot_heroes("items").is_empty());
        assert!(slot_heroes("hud").is_empty());
    }

    #[test]
    fn off_holds_nothing_resting_holds_every_hero_and_a_match_all_but_one() {
        let off: Option<Option<String>> = None;
        let resting = Some(None);
        let luna = Some(Some("luna".to_string()));
        let mine = pick("item:luna:head");
        let shared = pick("item:luna+axe:weapon");
        let other = pick("item:axe:head");
        let courier = pick("item::courier");
        let hud = json!({ "categoryId": "cosmetic", "slot": "hud", "itemId": "2" });
        let a_mod = json!({ "categoryId": "imported", "name": "DR_Arc" });
        for r in [&mine, &shared, &other, &courier, &hud, &a_mod] {
            assert!(!held(r, off.as_ref()));
        }
        assert!(held(&mine, resting.as_ref()) && held(&other, resting.as_ref()) && held(&shared, resting.as_ref()));
        assert!(!held(&mine, luna.as_ref()), "the hero played");
        assert!(!held(&shared, luna.as_ref()), "an item of hers that another hero shares");
        assert!(held(&other, luna.as_ref()));
        for r in [&courier, &hud, &a_mod] {
            assert!(!held(r, resting.as_ref()) && !held(r, luna.as_ref()), "{r}: dresses no hero");
        }
        let off_pick = json!({ "categoryId": "cosmetic", "slot": "item:axe:head", "itemId": "1", "enabled": false });
        assert!(!held(&off_pick, resting.as_ref()), "a pick taken off is off already");
    }

    #[test]
    fn the_build_sees_held_picks_off_and_the_library_keeps_them_on() {
        let dir = std::env::temp_dir().join(format!("mm-hold-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut settings = Settings::new(&dir);
        settings.set("matchMode", json!(true)).unwrap();
        settings.set("matchHero", json!("npc_dota_hero_luna")).unwrap();
        let records = vec![pick("item:luna:head"), pick("item:axe:head")];
        let built = as_built(&records, &settings);
        assert_eq!(built[0].get("enabled"), None);
        assert_eq!((built[1]["enabled"].clone(), built[1]["heldForMatch"].clone()), (json!(false), json!(true)));
        assert_eq!(records[1].get("enabled"), None, "the library's records are not touched");
        settings.set("matchMode", json!(false)).unwrap();
        assert_eq!(as_built(&records, &settings), records);
        let _ = std::fs::remove_dir_all(dir);
    }
}
