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
  applied: null, appliedName: null, looks: 0, step: null, ...over,
});

const luna = (over: Partial<MatchState> = {}) => on({
  heard: true, phase: 'DOTA_GAMERULES_STATE_HERO_SELECTION',
  hero: 'npc_dota_hero_luna', heroId: 'luna', heroName: 'Luna', looks: 4, ...over,
});

test('off, the pill is the switch alone', () => {
  for (const s of [null, on({ on: false })]) {
    const m = pillModel(s);
    assert.equal(m.on, false);
    assert.equal(m.text, '');
    assert.equal(m.action, null);
  }
});

test('a port somebody else holds is said first', () => {
  const m = pillModel(on({ error: 'Порт 53176 занят другой программой', flag: false }));
  assert.equal(m.tone, 'warn');
  assert.equal(m.title, 'Порт 53176 занят другой программой');
  assert.equal(m.steam, false);
});

test('without the launch flag Dota stays silent; the words quote it, copy it and open Steam', () => {
  const m = pillModel(on({ flag: false }));
  assert.equal(m.tone, 'warn');
  assert.equal(m.steam, true);
  assert.equal(m.text, 'Нужен «-gamestateintegration»');
});

test('a Steam that could not be read is not taken for a missing flag', () => {
  const m = pillModel(on({ flag: null }));
  assert.equal(m.tone, 'wait');
  assert.equal(m.steam, false);
});

test('a file that went in while Dota was open asks for a restart', () => {
  assert.equal(pillModel(on({ restart: true })).text, 'Перезапусти Dota');
  assert.equal(pillModel(on()).text, 'Ждёт Dota');
});

test('once Dota posts, the flag no longer matters: the report proves it is there', () => {
  const m = pillModel(on({ heard: true, flag: false }));
  assert.equal(m.tone, 'live');
  assert.equal(m.steam, false);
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

test('Restart & play says each step, and offers to end a Dota that would not close', () => {
  for (const [step, text] of [['closing', 'Закрываю Dota…'], ['building', 'Собираю образ Luna…'], ['starting', 'Запускаю Dota…']] as const) {
    const m = pillModel(luna({ step, applied: 'luna', appliedName: 'Luna' }));
    assert.equal(m.text, text);
    assert.equal(m.busy, true, `${step}: the switch waits`);
    assert.equal(m.action, null);
  }
  const force = pillModel(luna({ step: 'force', applied: 'luna', appliedName: 'Luna' }));
  assert.equal(force.action?.kind, 'force');
  assert.equal(force.busy, false);
});

test('the build is told in seconds, and a failed one says the game starts without it', () => {
  assert.equal(builtWords({ heroName: 'Luna', ms: 1840, error: null }), 'Образ Luna собран за 1.8 с');
  assert.match(builtWords({ heroName: 'Luna', ms: 10, error: 'нет места' }), /нет места/);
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
