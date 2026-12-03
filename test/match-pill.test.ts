/* The match mode pill in the status bar (renderer/shell/match-pill.ts): what it says for each
 * thing Dota reports or fails to (crates/mm-core/src/owner/owner_match.rs). */
import test from 'node:test';
import assert from 'node:assert/strict';
import type { MatchState } from '../renderer/api/app.ts';

const g = globalThis as unknown as Record<string, unknown>;
g.window = { I18N_LANG: 'ru' };
g.L = (strings: TemplateStringsArray | string, ...values: unknown[]) => (typeof strings === 'string'
  ? strings
  : strings.reduce((out, part, i) => out + part + (i < values.length ? String(values[i]) : ''), ''));

const { pillModel, phaseWords } = await import('../renderer/shell/match-pill.ts');

const on = (over: Partial<MatchState> = {}): MatchState => ({
  on: true, listening: true, error: null, flag: true, restart: false, heard: false,
  phase: null, matchId: null, hero: null, heroId: null, heroName: null, ...over,
});

test('off, the pill is the switch alone', () => {
  for (const s of [null, on({ on: false })]) {
    const m = pillModel(s);
    assert.equal(m.on, false);
    assert.equal(m.text, '');
    assert.equal(m.heroId, null);
  }
});

test('a port somebody else holds is said first', () => {
  const m = pillModel(on({ error: 'Порт 53176 занят другой программой', flag: false }));
  assert.equal(m.tone, 'warn');
  assert.equal(m.title, 'Порт 53176 занят другой программой');
  assert.equal(m.steam, false);
});

test('without the launch flag Dota stays silent, and the words open Steam', () => {
  const m = pillModel(on({ flag: false }));
  assert.equal(m.tone, 'warn');
  assert.equal(m.steam, true);
  assert.match(m.text, /-gamestateintegration/);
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

test('the picked hero is shown with its portrait id and the state', () => {
  const m = pillModel(on({
    heard: true, phase: 'DOTA_GAMERULES_STATE_HERO_SELECTION',
    hero: 'npc_dota_hero_zuus', heroId: 'zuus', heroName: 'Zeus',
  }));
  assert.equal(m.tone, 'live');
  assert.equal(m.heroId, 'zuus');
  assert.equal(m.text, 'Zeus · Выбор героев');
});

test('a state the list does not know is shown as Dota named it', () => {
  assert.equal(phaseWords('DOTA_GAMERULES_STATE_PLAYER_DRAFT'), 'player draft');
  assert.equal(phaseWords('SOMETHING_ELSE'), 'SOMETHING_ELSE');
  assert.equal(phaseWords('DOTA_GAMERULES_STATE_STRATEGY_TIME'), 'Стратегия');
  assert.equal(phaseWords(null), 'В меню');
});
