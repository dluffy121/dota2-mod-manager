/* The status bar's match mode pill: the switch, and what Dota reports of the match beside it
 * (crates/mm-core/src/owner/owner_match.rs). It sits left of "Mods folder | Mods: on" in a pill
 * of the same shape; what the words say is decided in match-pill.ts. */
import { useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import type { MatchState } from '../api/app.ts';
import { toast } from '../ui/toast.ts';
import { pillModel } from './match-pill.ts';

/** Portraits already asked for, by hero id: null when the game has none. */
const portraits = new Map<string, string | null>();

function MatchPill() {
  const [state, setState] = useState<MatchState | null>(null);
  const [busy, setBusy] = useState(false);
  const [picture, setPicture] = useState<string | null>(null);
  // the words are drawn in the window's language, and a switch in Settings draws them again
  const [, setLang] = useState<string>(window.I18N_LANG);
  const m = pillModel(state);

  useEffect(() => {
    void window.api.match.state().then(setState).catch(() => {});
    window.api.match.onChanged(setState);
    const again = (e: Event) => setLang(String((e as CustomEvent<string>).detail));
    document.addEventListener('mm:language', again);
    return () => document.removeEventListener('mm:language', again);
  }, []);

  useEffect(() => {
    const id = m.heroId;
    if (!id) { setPicture(null); return; }
    if (portraits.has(id)) { setPicture(portraits.get(id) ?? null); return; }
    let live = true;
    void window.api.cosmetics.heroPortraits([id], false)
      .then((got) => got[id] || null, () => null)
      .then((src) => { portraits.set(id, src); if (live) setPicture(src); });
    return () => { live = false; };
  }, [m.heroId]);

  const toggle = async () => {
    setBusy(true);
    try {
      const r = await window.api.match.setEnabled(!m.on);
      if (r.error) { toast(r.error, 'error'); return; }
      setState(await window.api.match.state());
    } finally {
      setBusy(false);
    }
  };

  const words = (
    <>
      {picture && <img className="match-hero" src={picture} alt="" />}
      <span className="match-text">{m.text}</span>
    </>
  );
  return (
    <>
      <button type="button" className={`mods-switch match-switch${m.on ? ' on' : ''}`} role="switch"
        aria-checked={m.on} disabled={busy} onClick={() => { void toggle(); }} title={m.title}>
        <span className="mods-switch-txt">{L`Матч-режим`}</span>
        <span className="mods-switch-track"><span className="mods-switch-thumb" /></span>
      </button>
      {m.on && (m.steam
        ? <button type="button" className={`match-status ${m.tone}`} title={m.title}
            onClick={() => { void window.api.game.steamProperties(); }}>{words}</button>
        : <span className={`match-status ${m.tone}`} title={m.title} aria-live="polite">{words}</span>)}
    </>
  );
}

let mounted = false;

/** Drawn once the window knows its language (app.ts): drawn on import, its first words were
 * English in a Russian window until Dota said something. */
export function mountMatchPill(): void {
  const el = document.getElementById('matchPill');
  if (!el || mounted) return;
  mounted = true;
  createRoot(el).render(<MatchPill />);
}
