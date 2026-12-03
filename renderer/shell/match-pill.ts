/* What the status bar's match mode pill says (shell/MatchPill.tsx), from what Dota reported of the
 * player's match and where match mode is (crates/mm-core/src/owner/owner_match.rs). Dota's states
 * are shown by name, so a state nobody expected is still seen. */
import type { MatchState } from '../api/app.ts';
import { heroName } from '../ui/hero-name.ts';

/** idle: off; wait: on, Dota silent or a step under way; warn: something the player has to look at;
 * live: Dota posting */
export type PillTone = 'idle' | 'wait' | 'warn' | 'live';

export interface PillAction {
  kind: 'restart' | 'force' | 'cancel';
  label: string;
  title: string;
}

export interface PillModel {
  on: boolean;
  tone: PillTone;
  /** the words beside the switch; empty while match mode is off, or when a warning icon stands for them */
  text: string;
  /** what hovering the words says */
  title: string;
  /** luna: the portrait beside the words */
  heroId: string | null;
  /** the button after the words */
  action: PillAction | null;
  /** the game has this hero's looks and no other's */
  done: boolean;
  /** Restart & play is under way: the switch waits */
  busy: boolean;
  /** the words open the dialog, and say so with an arrow */
  chevron: boolean;
  /** Dota is running and silent: a warning icon in place of words */
  warnIcon: boolean;
}

/** What the dialog copies for Steam's launch options. */
export const LAUNCH_FLAG = '-gamestateintegration';

const PREFIX = 'DOTA_GAMERULES_STATE_';

/** Dota's state in words. One this list does not know is shown as Dota named it. */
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

/** Restart & play's steps, while one runs: by hand or by Auto close, the same words. */
function stepModel(s: MatchState, base: Omit<PillModel, 'tone' | 'text' | 'title'>): PillModel | null {
  const hero = heroName(s.appliedName || s.heroName || '');
  switch (s.step) {
    case 'closing':
      return { ...base, busy: true, tone: 'wait', text: L`Закрываю Dota…`, title: L`Dota закрывается, чтобы применить образ ${hero}.` };
    case 'force':
      return { ...base, tone: 'warn', text: L`Dota не закрылась`, title: L`Dota не закрылась за 5 секунд.`,
        action: { kind: 'force', label: L`Закрыть принудительно`, title: L`Завершить Dota, как это делает диспетчер задач` } };
    case 'building':
      return { ...base, busy: true, tone: 'wait', text: L`Применяю образ ${hero}…`, title: L`Применяю образ ${hero}, потом Dota запустится снова.` };
    case 'starting':
      return { ...base, busy: true, tone: 'wait', text: L`Запускаю Dota…`, title: L`Когда Dota откроется, нажми «Переподключиться».` };
    default:
      return null;
  }
}

/** `countdownMs`: what is left of Auto close's countdown now, which the pill ticks down itself
 * between the states Rust sends. */
export function pillModel(s: MatchState | null, countdownMs: number | null = s?.countdownMs ?? null): PillModel {
  const base = { on: true, heroId: null, action: null, done: false, busy: false, chevron: true, warnIcon: false };
  if (!s?.on) {
    return { ...base, on: false, chevron: false, tone: 'idle', text: '',
      title: L`Матч-режим: нажми, чтобы узнать подробности и включить.` };
  }
  const step = stepModel(s, { ...base, heroId: s.applied });
  if (step) return step;
  if (s.error) return { ...base, tone: 'warn', text: L`Порт занят`, title: s.error };
  if (!s.heard) {
    if (s.restart) {
      return { ...base, tone: 'wait', text: L`Перезапусти Dota`,
        title: L`Файл для Dota на месте, но она прочитает его только при следующем запуске.` };
    }
    // Dota is open and has said nothing for a minute: the launch option, mostly. Closed, it is just waiting
    if (s.silent) {
      return { ...base, tone: 'warn', warnIcon: true, text: '',
        title: L`Dota запущена, но не сообщает о матче. Нужен параметр «-gamestateintegration»: нажми, чтобы узнать, как его добавить.` };
    }
    return { ...base, tone: 'wait', text: L`Ждёт Dota`, title: L`Dota сообщит о матче, когда запустится.` };
  }
  const phase = phaseWords(s.phase);
  if (!s.heroName || !s.heroId) {
    return { ...base, tone: 'live', text: phase, title: L`Dota на связи. Герой появится здесь, когда ты его выберешь.` };
  }
  const hero = heroName(s.heroName);
  const live = { ...base, tone: 'live' as const, heroId: s.heroId, text: `${hero} · ${phase}` };
  if (s.applied === s.heroId) {
    return { ...live, done: true, title: L`В игре образ ${hero} и больше ничей: у остальных героев их собственные предметы.` };
  }
  // nothing of the hero's to put on, and no other hero's to take off: the game is right as it is
  if (!s.looks && !s.applied) {
    return { ...live, title: L`Для ${hero} в Конструкторе героев ничего не надето, перезапуск не нужен.` };
  }
  if (countdownMs !== null) {
    return { ...live, tone: 'wait', text: L`Перезапуск через ${Math.max(1, Math.ceil(countdownMs / 1000))}…`,
      title: L`Автозакрытие перезапустит Dota с образом ${hero}.`,
      action: { kind: 'cancel', label: L`Отмена`, title: L`Не перезапускать Dota для этого героя` } };
  }
  // a swapped hero is not restarted for by itself: the wrong looks would come back
  const swapped = s.swapped ? ` ${L`Герой сменился: автозакрытие в этом матче выключено.`}` : '';
  return { ...live, title: L`Dota сообщила: ${hero}, ${phase}.` + swapped,
    action: { kind: 'restart', label: L`Перезапустить и играть`,
      title: L`Закрыть Dota, применить образ ${hero} и запустить её снова. Затем нажми «Переподключиться».` } };
}

/** The toast after a Restart & play build. A build that failed says nothing here: Dota starts all the same. */
export function builtWords(b: { heroName: string; ms: number }): string {
  const hero = heroName(b.heroName);
  return L`Образ ${hero} применён за ${(b.ms / 1000).toFixed(1)} с`;
}
