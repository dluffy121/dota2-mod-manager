/* The match mode pill in the status bar (renderer/shell/match-pill.ts) and the Hero builder's
 * pause marks (renderer/shell/match-state.ts): what they say for each thing Dota reports or fails
 * to, and for each step of Restart & play (crates/mm-core/src/owner/owner_match.rs). */
import test from 'node:test';
import assert from 'node:assert/strict';
import type { MatchState } from '../renderer/api/app.ts';

const g = globalThis as unknown as Record<string, unknown>;
g.window = { I18N_LANG: 'ru' };
g.L = (strings: TemplateStringsArray | string, ...values: unknown[]) => (typeof strings === 'string'
  ? strings
  : strings.reduce((out, part, i) => out + part + (i < values.length ? String(values[i]) : ''), ''));

const { pillModel, phaseWords, builtWords } = await import('../renderer/shell/match-pill.ts');
const { slotHeroes, heldSlot } = await import('../renderer/shell/match-state.ts');

const on = (over: Partial<MatchState> = {}): MatchState => ({
  on: true, listening: true, error: null, flag: true, restart: false, heard: false,
  phase: null, matchId: null, hero: null, heroId: null, heroName: null,
  applied: null, appliedName: null, looks: 0, step: null,
  dotaRunning: false, silent: false, auto: false, swapped: false, countdownMs: null, ...over,
});

const luna = (over: Partial<MatchState> = {}) => on({
  heard: true, phase: 'DOTA_GAMERULES_STATE_HERO_SELECTION',
  hero: 'npc_dota_hero_luna', heroId: 'luna', heroName: 'Luna', looks: 4, ...over,
});

test('off, the pill is the switch alone, and its click opens the dialog', () => {
  for (const s of [null, on({ on: false })]) {
    const m = pillModel(s);
    assert.equal(m.on, false);
    assert.equal(m.text, '');
    assert.equal(m.action, null);
    assert.equal(m.chevron, false);
    assert.match(m.title, /нажми/);
  }
});

test('a port somebody else holds is said first', () => {
  const m = pillModel(on({ error: 'Порт 53176 занят другой программой', flag: false }));
  assert.equal(m.tone, 'warn');
  assert.equal(m.title, 'Порт 53176 занят другой программой');
  assert.equal(m.warnIcon, false);
});

test('a Dota that is not running is waited for, whatever Steam holds: the dialog says the rest', () => {
  for (const flag of [false, null, true]) {
    const m = pillModel(on({ flag }));
    assert.equal(m.tone, 'wait', String(flag));
    assert.equal(m.text, 'Ждёт Dota');
    assert.equal(m.warnIcon, false);
    assert.equal(m.chevron, true, 'the words open the dialog and say so with an arrow');
  }
});

test('a Dota that runs and says nothing is a warning icon, with the note on hover', () => {
  const m = pillModel(on({ dotaRunning: true, silent: true }));
  assert.equal(m.tone, 'warn');
  assert.equal(m.warnIcon, true);
  assert.equal(m.text, '');
  assert.match(m.title, /-gamestateintegration/);
  // still starting up is not silent
  assert.equal(pillModel(on({ dotaRunning: true, silent: false })).warnIcon, false);
});

test('a file that went in while Dota was open asks for a restart, before it is called silent', () => {
  assert.equal(pillModel(on({ restart: true })).text, 'Перезапусти Dota');
  assert.equal(pillModel(on({ restart: true, silent: true })).text, 'Перезапусти Dota');
  assert.equal(pillModel(on()).text, 'Ждёт Dota');
});

test('once Dota posts, the flag no longer matters: the report proves it is there', () => {
  const m = pillModel(on({ heard: true, flag: false, silent: true }));
  assert.equal(m.tone, 'live');
  assert.equal(m.warnIcon, false);
  assert.equal(m.text, 'В меню');
});

test('a picked hero with looks not yet in the game is offered Restart & play', () => {
  const m = pillModel(luna());
  assert.equal(m.heroId, 'luna');
  assert.equal(m.text, 'Luna · Выбор героев');
  assert.equal(m.action?.kind, 'restart');
  assert.equal(m.done, false);
});

test('the hero whose looks the game has is ticked, with nothing to press', () => {
  const m = pillModel(luna({ applied: 'luna', appliedName: 'Luna' }));
  assert.equal(m.done, true);
  assert.equal(m.action, null);
});

test('a hero with nothing equipped needs no restart, unless another hero is still in the game', () => {
  assert.equal(pillModel(luna({ looks: 0 })).action, null);
  assert.equal(pillModel(luna({ looks: 0, applied: 'axe', appliedName: 'Axe' })).action?.kind, 'restart');
});

test('Restart & play says each step, by hand or by Auto close, and offers to end a Dota that would not close', () => {
  for (const [step, text] of [['closing', 'Закрываю Dota…'], ['building', 'Применяю образ Luna…'], ['starting', 'Запускаю Dota…']] as const) {
    const m = pillModel(luna({ step, applied: 'luna', appliedName: 'Luna' }));
    assert.equal(m.text, text);
    assert.equal(m.busy, true, `${step}: the switch waits`);
    assert.equal(m.action, null);
  }
  const force = pillModel(luna({ step: 'force', applied: 'luna', appliedName: 'Luna' }));
  assert.equal(force.action?.kind, 'force');
  assert.equal(force.busy, false);
});

test('the build is told in seconds', () => {
  assert.equal(builtWords({ heroName: 'Luna', ms: 1840 }), 'Образ Luna применён за 1.8 с');
});

test('Auto close counts down in the pill, with a way out, in place of the button', () => {
  const s = luna({ auto: true, countdownMs: 4200 });
  const m = pillModel(s);
  assert.equal(m.text, 'Перезапуск через 5…');
  assert.equal(m.action?.kind, 'cancel');
  assert.equal(m.tone, 'wait');
  // the pill ticks it down between states: the seconds are what is left now
  assert.equal(pillModel(s, 900).text, 'Перезапуск через 1…');
  assert.equal(pillModel(s, 0).text, 'Перезапуск через 1…', 'never zero while it still shows');
  // auto on but no countdown (outside the draft, say): the button as ever
  assert.equal(pillModel(luna({ auto: true })).action?.kind, 'restart');
});

test('a hero changed in the match is a swap: no countdown, the button, and a note why', () => {
  const m = pillModel(luna({ auto: true, swapped: true }));
  assert.equal(m.action?.kind, 'restart');
  assert.match(m.title, /автозакрытие в этом матче выключено/);
  assert.equal(pillModel(luna()).title.includes('автозакрытие'), false);
});

test('a state the list does not know is shown as Dota named it', () => {
  assert.equal(phaseWords('DOTA_GAMERULES_STATE_PLAYER_DRAFT'), 'player draft');
  assert.equal(phaseWords('SOMETHING_ELSE'), 'SOMETHING_ELSE');
  assert.equal(phaseWords('DOTA_GAMERULES_STATE_STRATEGY_TIME'), 'Стратегия');
  assert.equal(phaseWords(null), 'В меню');
});

test('a slot names its heroes as the Rust hold does (schema/match_hold.rs)', () => {
  assert.deepEqual(slotHeroes('item:luna:head'), ['luna']);
  assert.deepEqual(slotHeroes('item:axe+lina:weapon'), ['axe', 'lina']);
  assert.deepEqual(slotHeroes('item:npc_dota_hero_axe:head'), ['axe']);
  assert.deepEqual(slotHeroes('item::courier'), []);
  assert.deepEqual(slotHeroes('hud'), []);
});

test('a hero is held for every hero but the one in the game, and never for a look of no hero', () => {
  const off = on({ on: false });
  const resting = on();
  const playing = on({ applied: 'luna' });
  assert.equal(heldSlot('item:axe:head', off), false);
  assert.equal(heldSlot('item:axe:head', null), false);
  assert.equal(heldSlot('item:luna:head', resting), true);
  assert.equal(heldSlot('item:luna:head', playing), false);
  assert.equal(heldSlot('item:luna+axe:weapon', playing), false);
  assert.equal(heldSlot('item:axe:head', playing), true);
  assert.equal(heldSlot('item::courier', resting), false);
});
