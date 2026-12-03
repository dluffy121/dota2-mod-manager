/* The status bar's match mode pill (crates/mm-core/src/owner/owner_match.rs): the switch, what Dota
 * reports of the match beside it, and the one thing to press. It sits left of "Mods folder | Mods:
 * on" in a pill of the same shape; what it says is decided in match-pill.ts.
 *
 * Off, the switch opens the dialog (shell/MatchDialog.tsx), whose own switch turns match mode on;
 * on, it turns it off with a click. The words open the same dialog. */
import { useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import type { MatchState } from '../api/app.ts';
import { toast } from '../ui/toast.ts';
import { MatchDialog } from './MatchDialog.tsx';
import { builtWords, LAUNCH_FLAG, pillModel } from './match-pill.ts';
import { matchNow, onMatch, refreshMatch, watchMatch } from './match-state.ts';

/** Portraits already asked for, by hero id: null when the game has none. */
const portraits = new Map<string, string | null>();

const ICONS = { restart: 'restart_alt', force: 'cancel', cancel: 'close' } as const;

function MatchPill() {
  const [state, setState] = useState<MatchState | null>(matchNow());
  const [receivedAt, setReceivedAt] = useState(Date.now());
  const [, tick] = useState(0);
  const [busy, setBusy] = useState(false);
  const [open, setOpen] = useState(false);
  const [picture, setPicture] = useState<string | null>(null);
  // the words are drawn in the window's language, and a switch in Settings draws them again
  const [, setLang] = useState<string>(window.I18N_LANG);
  // Auto close's countdown ticks here between the states Rust sends
  const counting = state?.countdownMs != null;
  const left = counting && state ? Math.max(0, (state.countdownMs ?? 0) - (Date.now() - receivedAt)) : null;
  const m = pillModel(state, left);

  useEffect(() => {
    onMatch((s) => { setState(s); setReceivedAt(Date.now()); });
    watchMatch();
    // a build that failed says nothing: Dota starts all the same
    window.api.match.onBuilt((b) => { if (!b.error) toast(builtWords(b), 'ok', 5000); });
    const again = (e: Event) => setLang(String((e as CustomEvent<string>).detail));
    document.addEventListener('mm:language', again);
    return () => document.removeEventListener('mm:language', again);
  }, []);

  useEffect(() => {
    if (!counting) return;
    const id = setInterval(() => tick((n) => n + 1), 250);
    return () => clearInterval(id);
  }, [counting, receivedAt]);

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

  // the dialog goes away with a click outside it and with Escape
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      if (!document.getElementById('matchPill')?.contains(e.target as Node)) setOpen(false);
    };
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false); };
    document.addEventListener('mousedown', away);
    document.addEventListener('keydown', esc);
    return () => { document.removeEventListener('mousedown', away); document.removeEventListener('keydown', esc); };
  }, [open]);

  const run = async (call: () => Promise<{ error?: string }>) => {
    setBusy(true);
    try {
      const r = await call();
      if (r.error) toast(r.error, 'error');
    } finally {
      setBusy(false);
    }
  };

  // the dialog asks for Steam's launch options anew each time it opens
  const toggleDialog = () => {
    if (!open) refreshMatch(true);
    setOpen(!open);
  };

  // the flag goes on the clipboard and Steam's page for it opens: pasted, not typed
  const toSteam = () => {
    navigator.clipboard.writeText(LAUNCH_FLAG)
      .then(() => toast(L`Скопировано: ${LAUNCH_FLAG}. Вставь в параметры запуска Dota 2.`), () => {});
    void window.api.game.steamProperties();
  };

  const act = (kind: 'restart' | 'force' | 'cancel') => {
    if (kind === 'cancel') return window.api.match.cancelAuto();
    return window.api.match.restart(kind === 'force');
  };

  const action = m.action;
  return (
    <>
      <div className="sb-group">
        <button type="button" className={`mods-switch match-switch${m.on ? ' on' : ''}`} role="switch"
          aria-checked={m.on} aria-haspopup={m.on ? undefined : 'dialog'} disabled={busy || m.busy} title={m.title}
          onClick={() => { if (m.on) void run(() => window.api.match.setEnabled(false)); else toggleDialog(); }}>
          <span className="mods-switch-txt">{L`Матч-режим`}</span>
          <span className="mods-switch-track"><span className="mods-switch-thumb" /></span>
        </button>
        {m.on && (
          <button type="button" className={`match-status ${m.tone}`} title={m.title}
            aria-haspopup="dialog" aria-expanded={open} onClick={toggleDialog}>
            {picture && <img className="match-hero" src={picture} alt="" />}
            {m.done && <span className="ms match-done" aria-hidden="true">check_circle</span>}
            {m.warnIcon
              ? <span className="ms match-warn" role="img" aria-label={m.title}>warning</span>
              : <span className="match-text">{m.text}</span>}
            {m.chevron && <span className={`ms match-chev${open ? ' open' : ''}`} aria-hidden="true">expand_less</span>}
          </button>
        )}
        {m.on && action && (
          <button type="button" className={`match-action ${action.kind}`} title={action.title} disabled={busy}
            onClick={() => { void run(() => act(action.kind)); }}>
            <span className="ms" aria-hidden="true">{ICONS[action.kind]}</span>{action.label}
          </button>
        )}
      </div>
      {open && (
        <MatchDialog state={state} m={m} locked={busy || m.busy}
          onMain={(on) => { void run(() => window.api.match.setEnabled(on)); }}
          onAuto={(on) => { void run(() => window.api.match.setAuto(on)); }}
          onSteam={toSteam} />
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
