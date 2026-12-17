import { useRef, useState, type DragEvent } from 'react';
import { upload } from '../../lib/api';
import { ACCEPT_LIST, foundBy, foundClients, listFacts, listFileProblem, missingText, type ListAudience, type LoadedList, type Numbers } from './listFile';
import { BASE, count, failText, type Limits } from './model';

type Source = { body: Blob; name: string | null };

type Picked = {
  value: ListAudience | null;
  loaded: LoadedList | null;
  source: Source | null;
  numbers: Numbers;
  text: string;
  loading: boolean;
  problem: string | null;
};

export function useClientList(initial: ListAudience | null, limits: Limits) {
  const [state, setState] = useState<Picked>({
    value: initial,
    loaded: null,
    source: null,
    numbers: 'telegram',
    text: '',
    loading: false,
    problem: null,
  });
  const turn = useRef(0);
  const patch = (next: Partial<Picked>) => setState((current) => ({ ...current, ...next }));

  const load = async (source: Source, numbers: Numbers) => {
    turn.current += 1;
    const mine = turn.current;
    patch({ source, numbers, loading: true, problem: null, value: null, loaded: null });
    try {
      const loaded = await upload<LoadedList>(`${BASE}/lists?numbers=${numbers}`, source.body);
      if (mine === turn.current) {
        patch({
          loading: false,
          loaded,
          value: loaded.list_id === null ? null : { kind: 'list', list_id: loaded.list_id, total: loaded.total },
        });
      }
    } catch (err) {
      if (mine === turn.current) {
        patch({ loading: false, problem: failText(err, 'Список не загрузился') });
      }
    }
  };

  return {
    ...state,
    setText: (text: string) => patch({ text, problem: null }),
    setNumbers: (numbers: Numbers) => {
      if (state.source && state.loaded) {
        void load(state.source, numbers);
      } else {
        patch({ numbers });
      }
    },
    pickFile: (file: File | undefined) => {
      if (!file) {
        return;
      }
      const problem = listFileProblem(file, limits);
      if (problem) {
        patch({ problem });
        return;
      }
      void load({ body: new Blob([file], { type: 'text/csv' }), name: file.name }, state.numbers);
    },
    readText: () => {
      const body = new Blob([state.text], { type: 'text/csv' });
      if (body.size > limits.list_bytes) {
        patch({ problem: 'Список слишком большой: загрузите его файлами по частям' });
        return;
      }
      void load({ body, name: null }, state.numbers);
    },
    reset: () => {
      turn.current += 1;
      patch({ value: null, loaded: null, source: null, problem: null, loading: false });
    },
  };
}

export type ClientListState = ReturnType<typeof useClientList>;

function NumbersChoice({ list }: { list: ClientListState }) {
  return (
    <span className="bl-numbers">
      <span className="cap">Числа в списке — это</span>
      <span className="segs" role="group" aria-label="Что означают числа в списке">
        <button type="button" aria-pressed={list.numbers === 'telegram'} onClick={() => list.setNumbers('telegram')} disabled={list.loading}>
          Telegram ID
        </button>
        <button type="button" aria-pressed={list.numbers === 'client'} onClick={() => list.setNumbers('client')} disabled={list.loading}>
          Номера клиентов
        </button>
      </span>
    </span>
  );
}

function Missing({ loaded }: { loaded: LoadedList }) {
  const [copied, setCopied] = useState<'ok' | 'bad' | null>(null);
  const shown = loaded.missing_values;
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(missingText(shown));
      setCopied('ok');
    } catch {
      setCopied('bad');
    }
  };
  return (
    <details className="bl-missing">
      <summary>Кого не нашли: {count(loaded.missing)}</summary>
      <textarea className="field" readOnly rows={Math.min(6, Math.max(2, shown.length))} value={missingText(shown)} aria-label="Кого не нашли" />
      {loaded.missing > shown.length ? <span className="cap">Здесь первые {count(shown.length)}</span> : null}
      <span className="bc-drop-line">
        <button type="button" className="btn-line hov" onClick={() => void copy()}>
          Скопировать
        </button>
        <span role="status" className="cap">
          {copied === 'ok' ? 'Скопировано' : copied === 'bad' ? 'Браузер не дал скопировать: выделите текст и скопируйте вручную' : ''}
        </span>
      </span>
    </details>
  );
}

export function ClientList({ list, limits }: { list: ClientListState; limits: Limits }) {
  const file = useRef<HTMLInputElement>(null);
  const [over, setOver] = useState(false);
  const { loaded, value } = list;

  const drop = (event: DragEvent<HTMLElement>) => {
    event.preventDefault();
    setOver(false);
    list.pickFile(event.dataTransfer.files[0]);
  };

  if (loaded || (value && !list.loading)) {
    const by = loaded ? foundBy(loaded) : null;
    return (
      <div className="bl">
        {loaded ? (
          <>
            {list.source?.name ? <b className="bl-name">{list.source.name}</b> : null}
            <dl className="bc-dl">
              {listFacts(loaded).map((fact) => (
                <div key={fact.title}>
                  <dt>{fact.title}</dt>
                  <dd className="num">{count(fact.value)}</dd>
                </div>
              ))}
            </dl>
            {by ? <span className="cap">{by}</span> : null}
            {loaded.unread > 0 ? <span className="cap">Не прочитано — строки без Telegram ID, почты и номера клиента</span> : null}
            {loaded.blocked > 0 ? <span className="cap">Заблокированы в панели: {count(loaded.blocked)}. Им сообщение не уйдёт</span> : null}
            {loaded.total === 0 ? <span className="err">В панели нет ни одного клиента из этого списка</span> : null}
            {loaded.numeric ? <NumbersChoice list={list} /> : null}
            {loaded.missing > 0 ? <Missing loaded={loaded} /> : null}
          </>
        ) : (
          <>
            <b>В списке {foundClients(value?.total ?? 0)}</b>
            <span className="cap">Если кого-то из них с тех пор удалили, сообщение ему не уйдёт</span>
          </>
        )}
        <span>
          <button type="button" className="b38" onClick={list.reset}>
            Загрузить другой список
          </button>
        </span>
      </div>
    );
  }

  return (
    <div
      className={`bl ${over ? 'over' : ''}`}
      onDragOver={(event) => {
        event.preventDefault();
        setOver(true);
      }}
      onDragLeave={() => setOver(false)}
      onDrop={drop}
    >
      <label className="cap" htmlFor="bl-text">
        Telegram ID, почта или номера клиентов, по одному в строке. Подойдёт и таблица в CSV с названиями столбцов
      </label>
      <textarea
        id="bl-text"
        className="field"
        rows={5}
        value={list.text}
        placeholder={'123456789\nclient@example.com\n№1024'}
        spellCheck={false}
        data-lpignore="true"
        disabled={list.loading}
        aria-invalid={list.problem !== null}
        onChange={(event) => list.setText(event.target.value)}
      />
      <NumbersChoice list={list} />
      <input
        ref={file}
        className="sr-only"
        type="file"
        accept={ACCEPT_LIST}
        aria-label="Файл со списком клиентов"
        tabIndex={-1}
        onChange={(event) => {
          list.pickFile(event.target.files?.[0]);
          event.target.value = '';
        }}
      />
      <span className="bc-drop-line">
        <button type="button" className="btn-line hov" onClick={list.readText} disabled={list.loading || !list.text.trim()}>
          {list.loading ? 'Ищем клиентов…' : 'Найти клиентов'}
        </button>
        <button type="button" className="btn-line hov" onClick={() => file.current?.click()} disabled={list.loading}>
          Загрузить файл
        </button>
      </span>
      {list.problem ? (
        <span className="err" role="alert">
          {list.problem}
        </span>
      ) : (
        <span className="cap">
          Файл .csv или .txt, до {count(limits.list_rows)} строк. Сам файл панель не хранит, только найденных клиентов. Тем, кого в панели нет, ничего не уйдёт
        </span>
      )}
    </div>
  );
}
