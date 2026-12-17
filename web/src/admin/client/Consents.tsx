import { Fragment, useState } from 'react';
import { dateTime } from '../../lib/format';
import { consentDevice, consentPlace, CONSENTS_SHOWN, type ConsentRecord } from './consentModel';

function Titles({ record }: { record: ConsentRecord }) {
  return (
    <>
      {record.documents.map((document, index) => (
        <Fragment key={`${index}-${document.title}`}>
          {index ? ', ' : ''}
          {document.url ? (
            <a href={document.url} target="_blank" rel="noreferrer">
              {document.title}
            </a>
          ) : (
            document.title
          )}
        </Fragment>
      ))}
    </>
  );
}

export function ClientConsents({ records, phone = false }: { records: ConsentRecord[] | undefined; phone?: boolean }) {
  const [all, setAll] = useState(false);
  if (!records?.length) {
    return null;
  }
  const shown = all ? records : records.slice(0, CONSENTS_SHOWN);
  const small = phone ? 'pc-small pc-muted' : 'cc-small muted';
  const rows = shown.map((record) => {
    const device = consentDevice(record);
    return (
      <div key={`${record.channel}-${record.at}`} className={phone ? 'pc-hist' : 'cc-consent'}>
        <span className={phone ? 'pc-hist-text cc-consent-text' : 'cc-consent-text'}>
          <b>
            {dateTime(record.at)}, {consentPlace(record.channel)}
          </b>
          <span>
            <Titles record={record} />
          </span>
          {record.current ? null : <span className={small}>С тех пор документы изменились</span>}
          {device ? <span className={small}>{device}</span> : null}
        </span>
      </div>
    );
  });
  const more =
    records.length > shown.length ? (
      <button type="button" className={phone ? 'pc-morehist press' : 'b34 hov cc-consent-more'} onClick={() => setAll(true)}>
        Показать ещё {records.length - shown.length}
      </button>
    ) : null;

  if (phone) {
    return (
      <section className="pc-group" aria-labelledby="pc-consents">
        <h2 id="pc-consents" className="hp-h2">
          Согласие с документами
        </h2>
        <div className="pc-card pc-list">
          {rows}
          {more}
        </div>
      </section>
    );
  }
  return (
    <section aria-labelledby="consents-h" className="cc-sec cc-box">
      <h2 id="consents-h" className="cc-h2">
        Согласие с документами
      </h2>
      {rows}
      {more}
    </section>
  );
}
