import { Fragment, useEffect, useRef, useState } from 'react';
import { api } from '../../lib/api';
import { NBSP } from '../../lib/format';
import './bot.css';
import './remna-names.css';

export const NAMES_PATH = '/api/admin/settings/username_template';

export type NameExample = {
  client: 'nick' | 'no_nick' | 'email' | 'other';
  telegram_id: number | null;
  telegram_username: string | null;
  email: string | null;
  client_id: number;
  name: string;
  second: string;
  fallback: boolean;
};

export type NamesView = { template: string; max: number; examples: NameExample[] };

export const NO_NAMES: NamesView = { template: '', max: 160, examples: [] };

type Preview = { template: string; error: string | null; examples: NameExample[]; failed?: boolean };

const VARS: Array<[string, string, string]> = [
  ['{telegram_id}', '{telegram_id}', 'Telegram ID'],
  ['{telegram_username}', '{telegram_username}', 'ник без @'],
  ['{email}', '{email}', 'почта до @'],
  ['{client_id}', '{client_id}', 'номер клиента'],
  [' | ', '|', 'или следующий вариант'],
];

const FALLBACK: Record<NameExample['client'], string> = {
  nick: 'Имя как при пустом шаблоне',
  no_nick: 'Ника нет, имя как при пустом шаблоне',
  email: 'Telegram нет, имя как при пустом шаблоне',
  other: 'Ни Telegram, ни почты, имя как при пустом шаблоне',
};

function about(example: NameExample): string {
  const parts: string[] = [];
  if (example.telegram_username) {
    parts.push(`@${example.telegram_username}`);
  } else if (example.telegram_id !== null) {
    parts.push('без ника');
  }
  if (example.email) {
    parts.push(`${example.email}, без${NBSP}Telegram`);
  } else if (example.telegram_id === null) {
    parts.push(`без Telegram и${NBSP}почты, например вход через Яндекс`);
  }
  if (example.telegram_id !== null) {
    parts.push(`Telegram ID ${example.telegram_id}`);
  }
  parts.push(`клиент №${example.client_id}`);
  return parts.join(' · ');
}

export function useNamesPreview(template: string, saved: NamesView): { preview: Preview; pending: boolean } {
  const wanted = template.trim();
  const own = wanted === saved.template;
  const [fetched, setFetched] = useState<Preview | null>(null);

  useEffect(() => {
    if (own) {
      return;
    }
    let live = true;
    const timer = window.setTimeout(() => {
      api<Omit<Preview, 'template'>>(`${NAMES_PATH}/preview`, { method: 'POST', body: { template: wanted } })
        .then((result) => {
          if (live) {
            setFetched({ template: wanted, ...result });
          }
        })
        .catch(() => {
          if (live) {
            setFetched({ template: wanted, error: null, examples: [], failed: true });
          }
        });
    }, 300);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [wanted, own]);

  if (own) {
    return { preview: { template: wanted, error: null, examples: saved.examples }, pending: false };
  }
  if (fetched && fetched.template === wanted) {
    return { preview: fetched, pending: false };
  }
  return { preview: fetched ?? { template: saved.template, error: null, examples: saved.examples }, pending: true };
}

type Props = {
  value: string;
  saved: NamesView;
  preview: Preview;
  pending: boolean;
  onChange: (value: string) => void;
};

export function RemnaNames({ value, saved, preview, pending, onChange }: Props) {
  const input = useRef<HTMLInputElement | null>(null);
  const error = preview.error;
  const bad = !!error && !pending;
  const first = preview.examples[0];

  const insert = (token: string) => {
    const field = input.current;
    const start = field?.selectionStart ?? value.length;
    const end = field?.selectionEnd ?? value.length;
    const next = (value.slice(0, start) + token + value.slice(end)).slice(0, saved.max);
    onChange(next);
    window.requestAnimationFrame(() => {
      const caret = Math.min(start + token.length, next.length);
      input.current?.focus();
      input.current?.setSelectionRange(caret, caret);
    });
  };

  return (
    <section id="names" aria-labelledby="nm-h" className="sec">
      <div className="sec-head">
        <h2 id="nm-h" className="section-title">
          Имена пользователей
        </h2>
        <span className="muted" style={{ textWrap: 'pretty' }}>
          Под каким именем панель создаёт пользователя в Remnawave для новой подписки
        </span>
      </div>
      <div className="row">
        <label htmlFor="nm-tpl" className="rl">
          Шаблон имени
        </label>
        <div className="rc">
          <input
            ref={input}
            id="nm-tpl"
            className="field mono"
            type="text"
            value={value}
            maxLength={saved.max}
            placeholder="Пусто — как сейчас"
            aria-invalid={bad}
            aria-describedby={bad ? 'nm-e nm-d nm-only' : 'nm-d nm-only'}
            autoComplete="off"
            spellCheck={false}
            onChange={(e) => onChange(e.target.value)}
          />
          <span className="bt-vars" aria-label="Подстановки">
            {VARS.map(([token, label, hint]) => (
              <button key={label} type="button" className="bt-chip hov" onClick={() => insert(token)}>
                {label}
                <span className="bt-chip-hint">{hint}</span>
              </button>
            ))}
          </span>
          {error ? (
            <span id="nm-e" className="err" style={{ opacity: pending ? 0.6 : 1 }}>
              {error}
            </span>
          ) : null}
          <span id="nm-d" className="cap">
            Латиница, цифры, «_» и «-», в итоге до 36 символов. Через «|» можно дать до 4 вариантов, например{' '}
            <code>user_{'{telegram_username}'} | user_{'{telegram_id}'} | user_email_{'{email}'} | user_{'{client_id}'}</code>: берётся
            первый, которому есть что подставить. Если не подошёл ни один, имя будет как при пустом шаблоне: ник Telegram, часть почты до
            @, tg и Telegram ID или id и номер клиента
          </span>
          <span id="nm-only" className="cap rn-only">
            Действует только на новые подписки: у уже выданных имя в Remnawave не меняется
          </span>
        </div>
      </div>
      <div className="row">
        <span className="rl" style={{ paddingTop: 0 }}>
          Пример
        </span>
        <div className="rc" aria-busy={pending} style={{ opacity: pending ? 0.6 : 1 }}>
          {error ? (
            <span className="cap">Исправьте шаблон, чтобы увидеть пример</span>
          ) : preview.failed ? (
            <span className="cap">Пример не загрузился, шаблон проверится при сохранении</span>
          ) : (
            <dl className="rn-examples">
              {preview.examples.map((example) => (
                <Fragment key={example.client}>
                  <dt className="mono">{example.name}</dt>
                  <dd>
                    {about(example)}
                    {example.fallback ? <span className="rn-fallback">{FALLBACK[example.client]}</span> : null}
                  </dd>
                </Fragment>
              ))}
              {first ? (
                <>
                  <dt className="mono">{first.second}</dt>
                  <dd>Вторая подписка того же клиента</dd>
                </>
              ) : null}
            </dl>
          )}
        </div>
      </div>
    </section>
  );
}
