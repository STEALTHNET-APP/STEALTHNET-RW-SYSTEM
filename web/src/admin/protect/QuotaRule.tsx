import { useEffect, useState } from 'react';
import { MessageField, Segs, TARGETS, TariffPick, type Target } from './LimitRule';
import type { LimitsData } from './Limits';
import { draftProblem, followCommon, type Lang, type MessageDraft } from './limitMessage';
import { failText, SCOPES, type Squad } from './model';
import { emptyQuota, PERIOD_HINTS, QUOTA_PERIODS, quotaInput, quotaProblem, quotaSample, type Quota, type QuotaInput, type QuotaNode } from './quotaModel';
import type { QuotasData } from './Quotas';

type Source = 'nodes' | 'squad';

const SOURCES: Array<[Source, string]> = [
  ['nodes', 'Выбранные ноды'],
  ['squad', 'Все ноды сквада'],
];

function NodePick({ nodes, picked, onChange, disabled }: { nodes: QuotaNode[] | null | undefined; picked: string[]; onChange: (ids: string[]) => void; disabled: boolean }) {
  if (nodes === undefined) {
    return <span className="cap">Загружаем ноды…</span>;
  }
  const list = nodes ?? [];
  const gone = picked.filter((uuid) => !list.some((n) => n.uuid === uuid));
  return (
    <div className="lm-tariffs" role="group" aria-label="Ноды правила">
      <div className="pf-chips">
        {[...list, ...gone.map((uuid) => ({ uuid, name: 'Ноды нет в списке' }))].map((n) => (
          <label key={n.uuid} className="pf-chip">
            <input type="checkbox" checked={picked.includes(n.uuid)} onChange={(e) => onChange(e.target.checked ? [...picked, n.uuid] : picked.filter((id) => id !== n.uuid))} disabled={disabled} />
            <span>{n.name}</span>
          </label>
        ))}
      </div>
      {list.length === 0 ? <span className={nodes === null ? 'err' : 'cap'}>{nodes === null ? 'Remnawave не отдала список нод' : 'В Remnawave пока нет нод'}</span> : null}
    </div>
  );
}

function SquadPick({ label, hint, empty, value, squads, onChange, disabled }: { label: string; hint: string; empty: string; value: string | null; squads: Squad[] | null; onChange: (uuid: string | null) => void; disabled: boolean }) {
  const list = squads ?? [];
  const missing = value !== null && squads !== null && !list.some((s) => s.uuid === value);
  return (
    <label className="pf-field">
      <span className="pf-label">{label}</span>
      <select className="field" value={value ?? ''} onChange={(e) => onChange(e.target.value || null)} disabled={disabled || squads === null}>
        <option value="">{squads === null ? 'Загружаем сквады…' : empty}</option>
        {missing ? <option value={value ?? ''}>Сквада нет в Remnawave</option> : null}
        {list.map((s) => (
          <option key={s.uuid} value={s.uuid}>
            {s.name}
          </option>
        ))}
      </select>
      <span className="cap">{squads !== null && list.length === 0 ? 'Сквады не загрузились: нужно право «Тарифы» и подключённый Remnawave' : hint}</span>
    </label>
  );
}

export function QuotaForm({ rule, data, quotas, onDone, phone }: { rule: Quota | null; data: LimitsData; quotas: QuotasData; onDone: (text: string | null) => void; phone?: boolean }) {
  const [form, setForm] = useState<QuotaInput>(() => (rule ? quotaInput(rule) : emptyQuota()));
  const [source, setSource] = useState<Source>(() => (rule?.squad ? 'squad' : 'nodes'));
  const [cut, setCut] = useState(() => (rule ? rule.cut_squad !== null : true));
  const [target, setTarget] = useState<Target>(() => (rule?.tariff_ids.length ? 'tariffs' : (rule?.audience ?? 'all')));
  const [message, setMessage] = useState<MessageDraft>(() => ({ own: Boolean(rule?.message), ru: rule?.message ?? '', en: rule?.message_en ?? '' }));
  const [early, setEarly] = useState<MessageDraft>(() => ({ own: Boolean(rule?.early_message), ru: rule?.early_message ?? '', en: rule?.early_message_en ?? '' }));
  const [percent, setPercent] = useState(() => (rule?.early_percent ? String(rule.early_percent) : ''));
  const [earlyLang, setEarlyLang] = useState<Lang>('ru');
  const [lang, setLang] = useState<Lang>('ru');
  const [gb, setGb] = useState(() => String(form.limit_gb).replace('.', ','));
  const [devices, setDevices] = useState(() => (rule?.devices_min ? String(rule.devices_min) : ''));
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const set = <K extends keyof QuotaInput>(key: K, value: QuotaInput[K]) => setForm((f) => ({ ...f, [key]: value }));
  const { loadSquads, loadOptions } = data;
  const { options } = quotas;
  const english = data.options?.english ?? false;
  const limit = Number(gb.trim().replace(',', '.'));
  const common = options ? (cut ? options.cut : options.warning) : null;
  const rules = data.options && common ? { vars: common.vars, max: data.options.message_max } : null;
  const earlyRules = data.options && options ? { vars: options.early.vars, max: data.options.message_max } : null;
  const share = percent.trim() ? Number(percent.trim()) : null;

  useEffect(() => {
    void loadSquads();
    void loadOptions();
  }, [loadOptions, loadSquads]);

  useEffect(() => {
    setError(null);
  }, [form, source, cut, target, message, early, percent, gb, devices]);

  const toggleCut = (next: boolean) => {
    if (options) {
      setMessage((draft) => followCommon(draft, cut ? options.cut : options.warning, next ? options.cut : options.warning));
    }
    setCut(next);
  };

  const save = async () => {
    const problem = quotaProblem(form, source, cut);
    if (problem) {
      setError(problem);
      return;
    }
    if (target === 'tariffs' && form.tariff_ids.length === 0) {
      setError('Отметьте хотя бы один тариф');
      return;
    }
    if (!Number.isFinite(limit) || limit <= 0) {
      setError('Квота — число гигабайт больше нуля');
      return;
    }
    const min = devices.trim() ? Number(devices.trim()) : null;
    if (min !== null && (!Number.isInteger(min) || min < 1)) {
      setError('Устройств — целое число от 1 или пусто');
      return;
    }
    const wrong = draftProblem(message, rules);
    if (wrong && form.warn) {
      setLang(wrong.lang);
      setError(wrong.text);
      return;
    }
    const own = message.own && !wrong;
    if (share !== null && (!Number.isInteger(share) || share < 1 || share > 99)) {
      setError('Предупредить можно на 1–99% квоты, пусто — не предупреждать');
      return;
    }
    const wrongEarly = share === null ? null : draftProblem(early, earlyRules);
    if (wrongEarly) {
      setEarlyLang(wrongEarly.lang);
      setError(wrongEarly.text);
      return;
    }
    const ownEarly = share !== null && early.own;
    setBusy(true);
    setError(null);
    try {
      await quotas.save(rule?.id ?? null, {
        ...form,
        title_en: form.title_en?.trim() || null,
        nodes: source === 'nodes' ? form.nodes : [],
        squad: source === 'squad' ? form.squad : null,
        audience: target === 'tariffs' ? 'all' : target,
        traffic: target === 'tariffs' ? 'any' : form.traffic,
        tariff_ids: target === 'tariffs' ? form.tariff_ids : [],
        devices_min: min,
        limit_gb: limit,
        cut_squad: cut ? form.cut_squad : null,
        fallback_squad: cut ? form.fallback_squad : null,
        message: own ? message.ru.trim() : null,
        message_en: own ? message.en.trim() || null : null,
        sell: cut && form.sell,
        early_percent: share,
        early_message: ownEarly ? early.ru.trim() : null,
        early_message_en: ownEarly ? early.en.trim() || null : null,
        note: form.note?.trim() || null,
      });
      onDone(rule ? 'Квота сохранена' : 'Квота добавлена, трафик считается с этого момента');
    } catch (err) {
      setError(failText(err, 'Квота не сохранилась'));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className={phone ? 'hp-card pt-form' : 'card pt-form'}
      aria-labelledby="qt-form-h"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <h2 id="qt-form-h" className="section-title">
        {rule ? 'Квота на серверы' : 'Новая квота на серверы'}
      </h2>
      <div className="pt-grid">
        <label className="pf-field">
          <span className="pf-label">Название для клиента</span>
          <input className="field" value={form.title} onChange={(e) => set('title', e.target.value)} placeholder="Игровые серверы" maxLength={60} disabled={busy} />
          <span className="cap">Так эти серверы названы в сообщениях</span>
        </label>
        {english || form.title_en ? (
          <label className="pf-field">
            <span className="pf-label">Название на английском</span>
            <input className="field" value={form.title_en ?? ''} onChange={(e) => set('title_en', e.target.value)} placeholder="Gaming servers" maxLength={60} lang="en" disabled={busy} />
            <span className="cap">Пусто — клиенты с английским увидят русское</span>
          </label>
        ) : null}
        <div className="pf-field lm-wide">
          <span className="pf-label">Где считать трафик</span>
          <Segs label="Где считать трафик" options={SOURCES} value={source} onChange={setSource} disabled={busy} />
          {source === 'nodes' ? <NodePick nodes={options ? options.nodes : quotas.optionsError ? null : undefined} picked={form.nodes} onChange={(ids) => set('nodes', ids)} disabled={busy} /> : null}
        </div>
        {source === 'squad' ? (
          <SquadPick label="Сквад" hint="Если состав нод сквада изменится, правило это учтёт" empty="Выберите сквад" value={form.squad} squads={data.squads} onChange={(uuid) => set('squad', uuid)} disabled={busy} />
        ) : null}
        <div className="pf-field lm-wide">
          <span className="pf-label">Каким подпискам</span>
          <Segs label="Каким подпискам" options={TARGETS} value={target} onChange={setTarget} disabled={busy} />
          {target === 'tariffs' ? <TariffPick data={data} kept={rule?.tariffs ?? []} picked={form.tariff_ids} onChange={(ids) => set('tariff_ids', ids)} disabled={busy} /> : null}
        </div>
        {target === 'tariffs' ? null : (
          <div className="pf-field">
            <span className="pf-label">Трафик по тарифу</span>
            <Segs label="Трафик по тарифу" options={SCOPES} value={form.traffic} onChange={(v) => set('traffic', v)} disabled={busy} />
          </div>
        )}
        <label className="pf-field">
          <span className="pf-label">Устройств в подписке, не меньше</span>
          <input className="field num" inputMode="numeric" value={devices} onChange={(e) => setDevices(e.target.value)} placeholder="Любое число" maxLength={4} disabled={busy} />
        </label>
        <div className="pf-field lm-wide">
          <span className="pf-label">Период</span>
          <Segs label="Период" options={QUOTA_PERIODS} value={form.period} onChange={(v) => set('period', v)} disabled={busy} />
          <span className="cap">{PERIOD_HINTS[form.period]}</span>
        </div>
        <label className="pf-field">
          <span className="pf-label">Квота, ГБ</span>
          <input className="field num" inputMode="decimal" value={gb} onChange={(e) => setGb(e.target.value)} maxLength={9} disabled={busy} />
          <span className="cap">Докупленный трафик прибавляется к квоте. У тарифа без лимита — если ниже включена продажа</span>
        </label>
        <label className="pf-check pt-check">
          <input type="checkbox" checked={form.per_device} onChange={(e) => set('per_device', e.target.checked)} disabled={busy} />
          <span>
            На каждое устройство
            <span className="cap">Квота умножается на число устройств в подписке</span>
          </span>
        </label>
      </div>
      <fieldset className="pt-modes">
        <legend className="pf-label">Когда квота израсходована</legend>
        <label className="pf-check">
          <input type="checkbox" checked={cut} onChange={(e) => toggleCut(e.target.checked)} disabled={busy} />
          <span>
            Снять сквад до конца периода
            <span className="cap">Остальные сквады клиента остаются. Сквад вернётся сам в новом периоде, после продления или докупки трафика</span>
          </span>
        </label>
        {cut ? (
          <div className="pt-grid">
            <SquadPick
              label="Какой сквад снять"
              hint="Обычно тот, который открывает эти серверы"
              empty="Выберите сквад"
              value={form.cut_squad}
              squads={data.squads}
              onChange={(uuid) => set('cut_squad', uuid)}
              disabled={busy}
            />
            <SquadPick
              label="Что выдать вместо него"
              hint="Нужен, если у клиента это единственный сквад: без заглушки такой сквад не снимется"
              empty="Ничего"
              value={form.fallback_squad}
              squads={data.squads}
              onChange={(uuid) => set('fallback_squad', uuid)}
              disabled={busy}
            />
          </div>
        ) : null}
        <label className="pf-check">
          <input type="checkbox" checked={form.warn} onChange={(e) => set('warn', e.target.checked)} disabled={busy} />
          <span>
            Написать клиенту
            <span className="cap">Сообщение в боте и письмо на почту, если она есть. Ещё одно сообщение в боте — когда сквад вернётся</span>
          </span>
        </label>
        <label className="pf-check">
          <input type="checkbox" checked={form.alert} onChange={(e) => set('alert', e.target.checked)} disabled={busy} />
          <span>
            Сообщить админам
            <span className="cap">В группу уведомлений Telegram, тема «Трафик»</span>
          </span>
        </label>
      </fieldset>
      {form.warn ? (
        <MessageField
          draft={message}
          common={common}
          rules={rules}
          english={english}
          sample={(template, _, shown) =>
            quotaSample(template, { title: form.title, titleEn: form.title_en ?? '', period: form.period, gb: limit, offset: data.summary?.offset_minutes ?? 0, now: new Date() }, shown)
          }
          lang={lang}
          onLang={setLang}
          onChange={setMessage}
          disabled={busy}
        />
      ) : null}
      <fieldset className="pt-modes">
        <legend className="pf-label">Что видит клиент</legend>
        <label className="pf-check">
          <input type="checkbox" checked={form.show_client} onChange={(e) => set('show_client', e.target.checked)} disabled={busy} />
          <span>
            Показывать остаток клиенту
            <span className="cap">В боте, мини-приложении и кабинете: сколько израсходовано, когда обновится и когда проверяли</span>
          </span>
        </label>
        <label className="pf-check">
          <input type="checkbox" checked={cut && form.sell} onChange={(e) => set('sell', e.target.checked)} disabled={busy || !cut} />
          <span>
            Продавать гигабайты к этой квоте
            <span className="cap">
              {cut
                ? 'Для тарифов без лимита трафика. Пакеты и цены берутся из тарифа: «Докупка трафика». Если таких квот у подписки несколько, пакет прибавится к каждой'
                : 'Доступно, когда квота снимает сквад: иначе клиент заплатит ни за что'}
            </span>
          </span>
        </label>
        <label className="pf-check">
          <input type="checkbox" checked={form.carry} onChange={(e) => set('carry', e.target.checked)} disabled={busy} />
          <span>
            Переносить докупленный остаток
            <span className="cap">Неизрасходованное из докупленного перейдёт в следующий период и не сгорит при продлении. Сама квота не копится</span>
          </span>
        </label>
        <label className="pf-field">
          <span className="pf-label">Предупредить, когда израсходовано, %</span>
          <input className="field num" inputMode="numeric" value={percent} onChange={(e) => setPercent(e.target.value.replace(/\D/g, '').slice(0, 2))} placeholder="Не предупреждать" disabled={busy} style={{ maxWidth: 220 }} />
          <span className="cap">Одно сообщение за период, в боте и на почту. Если квота кончилась между проверками, придёт только сообщение о квоте</span>
        </label>
      </fieldset>
      {share !== null ? (
        <MessageField
          id="qt-early"
          legend="Предупреждение заранее"
          draft={early}
          common={options?.early ?? null}
          rules={earlyRules}
          english={english}
          sample={(template, _, shown) =>
            quotaSample(template, { title: form.title, titleEn: form.title_en ?? '', period: form.period, gb: limit, offset: data.summary?.offset_minutes ?? 0, now: new Date() }, shown, share)
          }
          lang={earlyLang}
          onLang={setEarlyLang}
          onChange={setEarly}
          disabled={busy}
        />
      ) : null}
      <label className="pf-field">
        <span className="pf-label">Заметка</span>
        <input className="field" value={form.note ?? ''} onChange={(e) => set('note', e.target.value)} maxLength={200} placeholder="Видят только администраторы" disabled={busy} />
      </label>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="pf-actions">
        <button type="submit" className="btn-main btn" disabled={busy}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={() => onDone(null)} disabled={busy}>
          Отменить
        </button>
      </div>
    </form>
  );
}
