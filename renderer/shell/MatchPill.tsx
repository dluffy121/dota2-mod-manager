/* The status bar's match mode pill: the switch, what Dota reports of the match beside it, and
 * Restart & play (crates/mm-core/src/owner/owner_match.rs). It sits left of "Mods folder | Mods: on"
 * in a pill of the same shape; what it says is decided in match-pill.ts. */
import { useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import type { MatchState } from '../api/app.ts';
import { toast } from '../ui/toast.ts';
import { builtWords, LAUNCH_FLAG, pillModel } from './match-pill.ts';
import { matchNow, onMatch, watchMatch } from './match-state.ts';

/** Portraits already asked for, by hero id: null when the game has none. */
const portraits = new Map<string, string | null>();

function MatchPill() {
  const [state, setState] = useState<MatchState | null>(matchNow());
  const [busy, setBusy] = useState(false);
  const [picture, setPicture] = useState<string | null>(null);
  // the words are drawn in the window's language, and a switch in Settings draws them again
  const [, setLang] = useState<string>(window.I18N_LANG);
  const m = pillModel(state);

  useEffect(() => {
    onMatch(setState);
    watchMatch();
    window.api.match.onBuilt((b) => toast(builtWords(b), b.error ? 'warn' : 'ok', b.error ? 9000 : 5000));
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

  const run = async (call: () => Promise<{ error?: string }>) => {
    setBusy(true);
    try {
      const r = await call();
      if (r.error) toast(r.error, 'error');
    } finally {
      setBusy(false);
    }
  };

  // the flag goes on the clipboard and Steam's page for it opens: pasted, not typed
  const toSteam = () => {
    navigator.clipboard.writeText(LAUNCH_FLAG)
      .then(() => toast(L`Скопировано: ${LAUNCH_FLAG}. Вставь в параметры запуска Dota 2.`), () => {});
    void window.api.game.steamProperties();
  };

  const words = (
    <>
      {picture && <img className="match-hero" src={picture} alt="" />}
      {m.done && <span className="ms match-done" aria-hidden="true">check_circle</span>}
      <span className="match-text">{m.text}</span>
    </>
  );
  const action = m.action;
  return (
    <>
      <button type="button" className={`mods-switch match-switch${m.on ? ' on' : ''}`} role="switch"
        aria-checked={m.on} disabled={busy || m.busy} title={m.title}
        onClick={() => { void run(() => window.api.match.setEnabled(!m.on)); }}>
        <span className="mods-switch-txt">{L`Матч-режим`}</span>
        <span className="mods-switch-track"><span className="mods-switch-thumb" /></span>
      </button>
      {m.on && (m.steam
        ? <button type="button" className={`match-status ${m.tone}`} title={m.title} onClick={toSteam}>{words}</button>
        : <span className={`match-status ${m.tone}`} title={m.title} aria-live="polite">{words}</span>)}
      {m.on && action && (
        <button type="button" className={`match-action ${action.kind}`} title={action.title} disabled={busy}
          onClick={() => { void run(() => window.api.match.restart(action.kind === 'force')); }}>
          <span className="ms" aria-hidden="true">{action.kind === 'force' ? 'cancel' : 'restart_alt'}</span>{action.label}
        </button>
      )}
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
