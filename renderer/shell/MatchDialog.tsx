/* The match mode dialog, opened from the status bar's pill (shell/MatchPill.tsx): the switch that
 * turns match mode on, what it asks of the player, Auto close, and the launch option Dota needs to
 * report the match. It is a sibling of the pill's group, not inside it: the group clips what
 * overflows it. */
import type { MatchState } from '../api/app.ts';
import type { PillModel } from './match-pill.ts';

/** A switch in the dialog: the status bar's own track and thumb, without the pill around them. */
function Switch({ on, label, disabled, onClick }: { on: boolean; label: string; disabled?: boolean; onClick: () => void }) {
  return (
    <button type="button" role="switch" aria-checked={on} aria-label={label} disabled={disabled}
      className={`md-switch${on ? ' on' : ''}`} onClick={onClick}>
      <span className="mods-switch-track"><span className="mods-switch-thumb" /></span>
    </button>
  );
}

export function MatchDialog({ state, m, locked, onMain, onAuto, onSteam }: {
  state: MatchState | null;
  m: PillModel;
  /** a call is in flight, or Restart & play is under way: the main switch waits */
  locked: boolean;
  onMain: (on: boolean) => void;
  onAuto: (on: boolean) => void;
  onSteam: () => void;
}) {
  const on = !!state?.on;
  const flag = state?.flag;
  const flagWords = flag === true ? L`В параметрах Steam параметр есть`
    : flag === false ? L`В параметрах Steam параметра нет`
      : L`Параметры Steam прочитать не удалось`;
  return (
    <div className="match-dialog" role="dialog" aria-label={L`Матч-режим`}>
      <div className="md-row">
        <span className="md-title">{L`Матч-режим`}</span>
        <Switch on={on} label={L`Матч-режим`} disabled={locked} onClick={() => onMain(!on)} />
      </div>
      <p className="md-note">{L`В матче образы из Конструктора героев только на твоём герое, у остальных игроков их собственные предметы.`}</p>
      <p className="md-warn">
        <span className="ms" aria-hidden="true">warning</span>
        {L`Образ героя применяется перезапуском Dota прямо в выборе героев. На медленном ПК загрузка может затянуться, а поздний возврат в матч может обернуться штрафом.`}
      </p>
      <div className="md-row">
        <span className="md-label">{L`Автозакрытие`}</span>
        <Switch on={!!state?.auto} label={L`Автозакрытие`} onClick={() => onAuto(!state?.auto)} />
      </div>
      <p className="md-note">{L`Через 5 секунд после выбора героя закрывает Dota и запускает её снова с образом героя.`}</p>
      <div className="md-flag">
        <span className="md-label">{L`Параметр запуска`}</span>
        <p className="md-note">{L`Dota сообщает о матче, только если запущена с «-gamestateintegration». «Играть» здесь добавляет его сам, а Steam спросит, можно ли; при запуске из Steam допиши его в параметры запуска Dota 2.`}</p>
        <div className="md-flag-row">
          <span className={`md-flag-state ${flag === false ? 'warn' : ''}`}>{flagWords}</span>
          <button type="button" className="btn btn-sm" onClick={onSteam}>
            <span className="ms" aria-hidden="true">content_copy</span>{L`Скопировать и открыть Steam`}
          </button>
        </div>
      </div>
      {on && m.title && <p className="md-state">{m.title}</p>}
    </div>
  );
}
