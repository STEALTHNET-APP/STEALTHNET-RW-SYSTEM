import { useRef } from 'react';
import { SHOT_ACCEPT, type CarryLimits, type Shots } from './carryover';
import { t } from './i18n';
import { Icon } from './icons';
import './carryShots.css';

export function ShotGrid({ shots, limits, busy, prefix, big }: { shots: Shots; limits: CarryLimits; busy: boolean; prefix: 'mn' | 'cb'; big?: boolean }) {
  const input = useRef<HTMLInputElement>(null);
  return (
    <div className="cs-box">
      <input
        ref={input}
        type="file"
        multiple
        accept={SHOT_ACCEPT}
        hidden
        onChange={(e) => {
          shots.add(e.target.files);
          e.target.value = '';
        }}
      />
      <ul className={big ? 'cs-shots big' : 'cs-shots'} aria-label={t('Скриншоты')}>
        {shots.shots.map((shot) => (
          <li key={shot.key} className={`cs-shot ${shot.state}`}>
            <img src={shot.url} alt={shot.name} />
            {shot.state === 'uploading' ? <span className="cs-wait">{t('загружаем…')}</span> : null}
            <button type="button" className="cs-x" onClick={() => shots.remove(shot.key)} disabled={busy} aria-label={t('Убрать {name}', { name: shot.name })}>
              <Icon name="close" size={14} />
            </button>
          </li>
        ))}
        {shots.full ? null : (
          <li>
            <button type="button" className="cs-add" onClick={() => input.current?.click()} disabled={busy}>
              <Icon name="image" size={22} />
              <span>{shots.shots.length === 0 ? t('Добавить') : t('Ещё')}</span>
            </button>
          </li>
        )}
      </ul>
      <span className={`${prefix}-muted ${prefix === 'mn' ? 'small' : `${prefix}-small`}`}>
        {t('{n} из {max} · JPG, PNG или WebP до {mb} МБ', { n: shots.shots.length, max: limits.max_files, mb: Math.round(limits.max_bytes / 1048576) })}
      </span>
      {shots.problem ? (
        <span className={`${prefix}-error`} role="alert">
          {shots.problem}
        </span>
      ) : null}
    </div>
  );
}
