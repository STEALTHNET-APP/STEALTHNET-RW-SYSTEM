import { useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { Switch } from '../ui';
import '../form.css';
import './documents.css';
import { DOCS_API, DOCS_PAGE, hostOf, listItem, type AskKey, type DocRow, type DocsView, type PaymentRule, type PaymentRules } from './documentsModel';
import { SettingsLayout } from './SettingsLayout';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function Where({ row, host }: { row: DocRow; host: string | null }) {
  if (row.kind === 'page') {
    return (
      <span className="dl-where">
        Страница <b>{`${host ?? ''}${row.path ?? ''}`}</b>
        {row.english ? ' · есть английский текст' : ' · только на русском'}
      </span>
    );
  }
  return (
    <span className="dl-where">
      Ссылка <b>{row.url}</b>
    </span>
  );
}

type Ask = { key: AskKey; title: string; text: string; on: string; off: string };

const ASKS: Ask[] = [
  {
    key: 'site',
    title: 'Спрашивать согласие на сайте',
    text: 'Новый клиент после входа увидит экран «Примите документы», а на форме регистрации по почте появится галочка. Новые — те, кто зарегистрируется после включения.',
    on: 'На сайте согласие будет спрашиваться',
    off: 'На сайте согласие больше не спрашивается',
  },
  {
    key: 'miniapp',
    title: 'Спрашивать согласие в мини-приложении',
    text: 'Такой же экран перед входом в мини-приложение. Кто уже согласился в боте или на сайте, второй раз его не увидит.',
    on: 'В мини-приложении согласие будет спрашиваться',
    off: 'В мини-приложении согласие больше не спрашивается',
  },
  {
    key: 'existing',
    title: 'Спросить и у прежних клиентов',
    text: 'Экран увидят и те, кто зарегистрировался до включения, когда в следующий раз откроют сайт или мини-приложение. Подписки работают как работали.',
    on: 'Прежних клиентов тоже спросим',
    off: 'Прежних клиентов не спрашиваем',
  },
];

export function SettingsDocuments() {
  const [data, setData] = useState<DocsView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<{ text: string; bad: boolean } | null>(null);

  const load = useCallback(async () => {
    try {
      setData(await api<DocsView>(DOCS_API));
      setError(null);
    } catch (err) {
      setError(failText(err, 'Документы не загрузились'));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  if (!data) {
    return (
      <SettingsLayout>
        {error ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : (
          <p className="muted">Загружаем документы…</p>
        )}
      </SettingsLayout>
    );
  }

  const save = async (items: DocRow[], consent: boolean, done: string, asks: Partial<Record<AskKey, boolean>> & { payment?: PaymentRules } = {}) => {
    setBusy(true);
    setStatus(null);
    try {
      setData(await api<DocsView>(DOCS_API, { method: 'PUT', body: { consent, items: items.map(listItem), ...asks } }));
      setStatus({ text: done, bad: false });
    } catch (err) {
      setStatus({ text: failText(err, 'Документы не сохранились'), bad: true });
    } finally {
      setBusy(false);
    }
  };

  const move = (index: number, delta: number) => {
    const target = index + delta;
    if (target < 0 || target >= data.items.length) {
      return;
    }
    const next = [...data.items];
    const [moved] = next.splice(index, 1);
    if (moved) {
      next.splice(target, 0, moved);
    }
    void save(next, data.consent, 'Порядок сохранён');
  };

  const host = hostOf(data.base_url);
  const full = data.items.length >= data.max;
  const pagesWithoutHost = !host && data.items.some((row) => row.kind === 'page');

  return (
    <SettingsLayout>
      <section className="sec" aria-labelledby="doc-h">
        <div className="sec-head">
          <h2 id="doc-h" className="section-title">
            Документы
          </h2>
          <span className="muted">
            Оферта, политика конфиденциальности и другие правила. Документ — страница на вашем сайте или ссылка на другой сайт. Ссылки появятся в боте (кнопка «Документы»), внизу лендинга, в кабинете и в мини-приложении.
          </span>
        </div>
        {pagesWithoutHost ? (
          <div className="dl-note">
            <span className="warn-line">
              Не задан адрес сервиса («Настройки → Общие → Адрес сервиса»), поэтому бот не может дать ссылку на страницы. На сайте они работают.
            </span>
          </div>
        ) : null}
        {data.items.length === 0 ? (
          <div className="dl-note">
            <span className="cap">Документов пока нет.</span>
          </div>
        ) : null}
        {data.items.map((row, index) => (
          <div key={row.id} className="dl-row">
            <span className="dl-num num">{index + 1}</span>
            <span className="dl-main">
              <span className="dl-title">{row.title}</span>
              <Where row={row} host={host} />
            </span>
            <span className="dl-actions">
              <Link to={`${DOCS_PAGE}/${row.id}`} className="b34 hov dl-edit" aria-label={`Изменить «${row.title}»`}>
                Изменить
              </Link>
              <button type="button" className="dl-icon hov" aria-label={`«${row.title}» выше`} onClick={() => move(index, -1)} disabled={busy || index === 0}>
                <Icon name="arrow-up" size={18} />
              </button>
              <button
                type="button"
                className="dl-icon hov"
                aria-label={`«${row.title}» ниже`}
                onClick={() => move(index, 1)}
                disabled={busy || index === data.items.length - 1}
              >
                <Icon name="arrow-down" size={18} />
              </button>
            </span>
          </div>
        ))}
        <div className="dl-add">
          {full ? (
            <span className="cap">Документов уже {data.max}: чтобы добавить новый, удалите один из них</span>
          ) : (
            <>
              <Link to={`${DOCS_PAGE}/new?kind=page`} className="b34 hov dl-edit">
                Новая страница
              </Link>
              <Link to={`${DOCS_PAGE}/new?kind=link`} className="b34 hov dl-edit">
                Ссылка на другой сайт
              </Link>
              <span className="cap">До {data.max} документов</span>
            </>
          )}
        </div>
        <div className="toggle-row">
          <div>
            <strong>Спрашивать согласие в боте</strong>
            <span className="cap">
              Пока клиент не нажмёт «Принимаю», бот не откроет меню. Если изменить названия, адреса или порядок документов, согласие спросят заново. Правка текста страницы согласие не сбрасывает.
            </span>
          </div>
          <Switch
            on={data.consent}
            onToggle={() => void save(data.items, !data.consent, data.consent ? 'Согласие больше не спрашивается' : 'Согласие будет спрашиваться')}
            label="Спрашивать согласие в боте"
            disabled={busy || data.items.length === 0}
          />
        </div>
        {ASKS.map((ask) => {
          const idle = ask.key === 'existing' && !data.site && !data.miniapp && !data.existing;
          return (
            <div key={ask.key} className="toggle-row">
              <div>
                <strong>{ask.title}</strong>
                <span className="cap">
                  {ask.text}
                  {idle ? ' Сначала включите вопрос на сайте или в мини-приложении.' : ''}
                </span>
              </div>
              <Switch
                on={data[ask.key]}
                onToggle={() => void save(data.items, data.consent, data[ask.key] ? ask.off : ask.on, { [ask.key]: !data[ask.key] })}
                label={ask.title}
                disabled={busy || data.items.length === 0 || idle}
              />
            </div>
          );
        })}
      </section>
      {data.payment ? (
        <PaymentSettings
          key={JSON.stringify(data.payment)}
          saved={data.payment}
          busy={busy}
          items={data.items}
          onSave={(payment) => void save(data.items, data.consent, 'Настройки согласия перед оплатой сохранены', { payment })}
        />
      ) : null}
      {status ? (
        <p role="status" className={status.bad ? 'err' : 'muted'}>
          {status.text}
        </p>
      ) : null}
    </SettingsLayout>
  );
}

function PaymentSettings({ saved, busy, items, onSave }: {
  saved: PaymentRules;
  busy: boolean;
  items: DocRow[];
  onSave: (value: PaymentRules) => void;
}) {
  const [rules, setRules] = useState(saved);
  const changed = JSON.stringify(saved) !== JSON.stringify(rules);
  const incomplete = Object.values(rules).some((rule) => rule.mode !== 'off' && !items.some((item) => rule.document_ids.includes(item.id)));
  const field = (key: keyof PaymentRules, title: string) => {
    const rule = rules[key];
    const other = key === 'terms' ? rules.personal : rules.terms;
    const edit = (next: Partial<PaymentRule>) => setRules({ ...rules, [key]: { ...rule, ...next } });
    return (
      <fieldset className="dl-rule" disabled={busy || !items.length}>
        <legend>{title}</legend>
        <label className="dce-label">
          <span>Галочка перед кнопкой оплаты</span>
          <select className="field" value={rule.mode} onChange={(e) => edit({ mode: e.target.value as PaymentRule['mode'] })}>
            <option value="off">Скрыта</option>
            <option value="optional">Необязательная</option>
            <option value="required">Обязательная</option>
          </select>
        </label>
        {rule.mode !== 'off' ? (
          <>
            <label className="dce-label">
              <span>Текст перед ссылками</span>
              <input className="field" placeholder="Принимаю документы:" maxLength={300} value={rule.text} onChange={(e) => edit({ text: e.target.value })} />
            </label>
            <label className="dce-label">
              <span>Текст на английском</span>
              <input className="field" placeholder="I accept the documents:" maxLength={300} value={rule.text_en} onChange={(e) => edit({ text_en: e.target.value })} />
            </label>
            <span className="cap">Выберите документы для этой галочки</span>
            {items.map(({ id, title }) => {
              const taken = other.mode !== 'off' && other.document_ids.includes(id);
              const selected = rule.document_ids.includes(id);
              return (
                <label key={id} className="dl-check">
                  <input
                    type="checkbox"
                    checked={selected}
                    disabled={taken && !selected}
                    onChange={() => edit({ document_ids: selected ? rule.document_ids.filter((item) => item !== id) : [...rule.document_ids, id] })}
                  />
                  <span>{title}{taken ? ' (выбран в другом разделе)' : ''}</span>
                </label>
              );
            })}
          </>
        ) : null}
      </fieldset>
    );
  };
  return (
    <section className="sec" aria-labelledby="payment-consent-h">
      <div className="sec-head">
        <h2 id="payment-consent-h" className="section-title">Согласие перед оплатой на сайте</h2>
      </div>
      <div className="dl-payment">
        <span className="cap">{!items.length ? 'Сначала добавьте документы.' : 'У каждой галочки свои ссылки. Они откроются в новой вкладке. Клиент сможет оплатить заказ, когда отметит все обязательные галочки.'}</span>
        <div className="dl-rules">
          {field('terms', 'Условия покупки и возврата')}
          {field('personal', 'Обработка персональных данных')}
        </div>
        <button type="button" className="btn-main" disabled={!changed || busy || incomplete} onClick={() => onSave(rules)}>Сохранить настройки оплаты</button>
      </div>
    </section>
  );
}
