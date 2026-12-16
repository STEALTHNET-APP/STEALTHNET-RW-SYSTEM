import { useCallback, useEffect, useRef, useState } from 'react';
import { Link, Route, Routes, useNavigate, useParams } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { PhoneHeader } from '../phone';
import { AutoList } from './AutoList';
import { RuleDetail } from './AutoRule';
import { Composer } from './Composer';
import { BotWarning, List } from './List';
import { BASE, ROOT, TEMPLATES_ROOT, failText, type Broadcast, type Options } from './model';
import { Report } from './Report';
import { SiteSettings } from './Site';
import { Templates } from './Templates';
import '../form.css';
import './broadcast.css';

export function Broadcasts() {
  return (
    <Routes>
      <Route index element={<List />} />
      <Route path="templates" element={<Templates />} />
      <Route path="templates/:id" element={<Detail key="template" template />} />
      <Route path="auto" element={<AutoList />} />
      <Route path="auto/:id" element={<RuleDetail />} />
      <Route path="site" element={<SiteSettings />} />
      <Route path=":id" element={<Detail key="broadcast" />} />
    </Routes>
  );
}

type Failure = { text: string; disabled: boolean };

function failure(err: unknown, fallback: string): Failure {
  return {
    text: failText(err, fallback),
    disabled: err instanceof ApiError && err.code === 'module.disabled',
  };
}

function Detail({ template = false }: { template?: boolean }) {
  const { id = 'new' } = useParams();
  const navigate = useNavigate();
  const phone = usePhone();
  const [options, setOptions] = useState<Options | null>(null);
  const [current, setCurrent] = useState<Broadcast | null>(null);
  const [version, setVersion] = useState(0);
  const [loading, setLoading] = useState(id !== 'new');
  const [error, setError] = useState<Failure | null>(null);
  const latest = useRef<Broadcast | null>(null);
  latest.current = current;
  const home = template ? TEMPLATES_ROOT : ROOT;

  useEffect(() => {
    api<Options>(`${BASE}/options`)
      .then(setOptions)
      .catch((err) => setError(failure(err, 'Раздел не загрузился')));
  }, []);

  useEffect(() => {
    if (id === 'new') {
      setCurrent(null);
      setVersion((v) => v + 1);
      setLoading(false);
      return;
    }
    if (latest.current && String(latest.current.id) === id) {
      setLoading(false);
      return;
    }
    let alive = true;
    setLoading(true);
    api<Broadcast>(`${BASE}/broadcasts/${encodeURIComponent(id)}`)
      .then((broadcast) => {
        if (alive) {
          setCurrent(broadcast);
          setVersion((v) => v + 1);
          setError(null);
        }
      })
      .catch((err) => {
        if (alive) {
          setError(failure(err, template ? 'Шаблон не загрузился' : 'Рассылка не загрузилась'));
        }
      })
      .finally(() => {
        if (alive) {
          setLoading(false);
        }
      });
    return () => {
      alive = false;
    };
  }, [id, template]);

  const misplaced = current !== null && (current.template !== null) !== template;
  useEffect(() => {
    if (misplaced && current) {
      navigate(`${current.template !== null ? TEMPLATES_ROOT : ROOT}/${current.id}`, { replace: true });
    }
  }, [misplaced, current, navigate]);

  const saved = useCallback(
    (broadcast: Broadcast) => {
      setCurrent(broadcast);
      if (String(broadcast.id) !== id) {
        navigate(`${home}/${broadcast.id}`, { replace: true });
      }
    },
    [id, home, navigate],
  );

  const copied = useCallback(
    (broadcast: Broadcast) => {
      if (!template) {
        setCurrent(broadcast);
        setVersion((v) => v + 1);
      }
      navigate(`${ROOT}/${broadcast.id}`);
    },
    [navigate, template],
  );

  const title = template
    ? current?.template
      ? `Шаблон «${current.template}»`
      : id === 'new'
        ? 'Новый шаблон'
        : 'Шаблон'
    : current
      ? `Рассылка №${current.id}`
      : id === 'new'
        ? 'Новая рассылка'
        : 'Рассылка';
  const back = template ? 'Все шаблоны' : 'Все рассылки';

  let body;
  if (error) {
    body = (
      <section className="card card-pad" role="alert">
        <p className="err" style={{ fontSize: 15 }}>
          {error.text}
        </p>
        {error.disabled ? (
          <p className="muted">
            Включить модуль можно в разделе <Link to="/admin/modules/broadcast">«Модули»</Link>.
          </p>
        ) : null}
      </section>
    );
  } else if (!options || loading || misplaced) {
    body = <p className="muted">Загружаем…</p>;
  } else if (!current || current.status === 'draft') {
    body = (
      <Composer
        key={version}
        options={options}
        initial={current}
        template={template}
        onSaved={saved}
        onCopy={copied}
        onDeleted={() => navigate(home)}
      />
    );
  } else {
    body = <Report broadcast={current} options={options} onChange={setCurrent} onCopy={copied} />;
  }

  if (phone) {
    return (
      <div className="hp bc-phone">
        <PhoneHeader title={title} back={{ to: home, label: back }} />
        <BotWarning options={options} />
        {body}
      </div>
    );
  }

  return (
    <>
      <Link to={home} className="bc-back hov">
        <Icon name="chevron-left" size={18} />
        {back}
      </Link>
      <h1 className="page-title tight">{title}</h1>
      <BotWarning options={options} />
      {body}
    </>
  );
}
