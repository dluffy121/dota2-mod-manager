/* What the status bar's match mode pill says (shell/MatchPill.tsx), from what Dota reported of the
 * player's match (crates/mm-core/src/owner/owner_match.rs). In this first step the pill only
 * shows it: each state Dota sends, by name, so a real match shows which ones arrive and when the
 * hero does. Nothing in the game changes yet but the one file that tells Dota where to post. */
import type { MatchState } from '../api/app.ts';
import { heroName } from '../ui/hero-name.ts';

/** idle: off; wait: on, Dota silent so far; warn: something the player has to do; live: Dota posting */
export type PillTone = 'idle' | 'wait' | 'warn' | 'live';

export interface PillModel {
  on: boolean;
  tone: PillTone;
  /** the words beside the switch; empty while match mode is off */
  text: string;
  /** what hovering the words says */
  title: string;
  /** luna: the portrait beside the words */
  heroId: string | null;
  /** the words open Dota's properties in Steam, where the launch options are */
  steam: boolean;
}

const PREFIX = 'DOTA_GAMERULES_STATE_';

/** Dota's state in words. One this list does not know is shown as Dota named it, so a state
 * nobody expected is still seen during the test. */
export function phaseWords(phase: string | null): string {
  switch (phase) {
    case null: return L`В меню`;
    case 'DOTA_GAMERULES_STATE_INIT':
    case 'DOTA_GAMERULES_STATE_WAIT_FOR_PLAYERS_TO_LOAD':
    case 'DOTA_GAMERULES_STATE_WAIT_FOR_MAP_TO_LOAD': return L`Загрузка`;
    case 'DOTA_GAMERULES_STATE_CUSTOM_GAME_SETUP': return L`Подготовка лобби`;
    case 'DOTA_GAMERULES_STATE_HERO_SELECTION': return L`Выбор героев`;
    case 'DOTA_GAMERULES_STATE_STRATEGY_TIME': return L`Стратегия`;
    case 'DOTA_GAMERULES_STATE_TEAM_SHOWCASE': return L`Показ команд`;
    case 'DOTA_GAMERULES_STATE_PRE_GAME': return L`До горна`;
    case 'DOTA_GAMERULES_STATE_GAME_IN_PROGRESS': return L`Идёт игра`;
    case 'DOTA_GAMERULES_STATE_POST_GAME': return L`Игра окончена`;
    case 'DOTA_GAMERULES_STATE_DISCONNECT': return L`Отключение`;
    default: return phase.startsWith(PREFIX) ? phase.slice(PREFIX.length).toLowerCase().replace(/_/g, ' ') : phase;
  }
}

export function pillModel(s: MatchState | null): PillModel {
  const base = { on: true, heroId: null, steam: false };
  if (!s?.on) {
    return { ...base, on: false, tone: 'idle', text: '',
      title: L`Матч-режим: моды Конструктора героев только на твоём герое в матче. Пока он только слушает, что Dota сообщает о матче.` };
  }
  if (s.error) return { ...base, tone: 'warn', text: L`Порт занят`, title: s.error };
  if (!s.heard) {
    if (s.flag === false) {
      return { ...base, tone: 'warn', steam: true, text: L`Нужен -gamestateintegration`,
        title: L`Dota сообщает о матче, только если её запускают с параметром -gamestateintegration. «Играть» здесь добавляет его сам, а Steam спросит, можно ли. Чтобы он был и при запуске из Steam, нажми и допиши его в параметры запуска Dota 2.` };
    }
    if (s.restart) {
      return { ...base, tone: 'wait', text: L`Перезапусти Dota`,
        title: L`Файл для Dota на месте, но она прочитает его только при следующем запуске.` };
    }
    return { ...base, tone: 'wait', text: L`Ждёт Dota`, title: L`Dota сообщит о матче, когда запустится.` };
  }
  const phase = phaseWords(s.phase);
  if (s.heroName) {
    const hero = heroName(s.heroName);
    return { ...base, tone: 'live', heroId: s.heroId, text: `${hero} · ${phase}`,
      title: L`Dota сообщила: ${hero}, ${phase}. Моды матч-режим пока не трогает.` };
  }
  return { ...base, tone: 'live', text: phase, title: L`Dota на связи. Герой появится здесь, когда ты его выберешь.` };
}
