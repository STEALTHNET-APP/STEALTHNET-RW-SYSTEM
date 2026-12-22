import { count } from '../lib/format';
import type { Rejection } from './rejection';
import './rejected.css';

export function Rejected({ rejection }: { rejection: Rejection }) {
  const more = rejection.total - rejection.problems.length;
  return (
    <div className="th-err" role="alert">
      <strong>
        {rejection.archive} не загружен: {rejection.total === 1 ? 'исправьте одно место' : `исправьте ${count(rejection.total, 'место', 'места', 'мест')}`}
      </strong>
      <ul>
        {rejection.problems.map((problem, index) => (
          <li key={index}>
            {problem.file ? <code>{problem.file}</code> : null}
            {problem.file && problem.place ? ', ' : null}
            {problem.place?.startsWith('строка') ? problem.place : problem.place ? <code>{problem.place}</code> : null}
            {problem.file || problem.place ? ': ' : null}
            {problem.text}
          </li>
        ))}
      </ul>
      {more > 0 ? <span className="muted">И ещё {count(more, 'место', 'места', 'мест')}</span> : null}
    </div>
  );
}
