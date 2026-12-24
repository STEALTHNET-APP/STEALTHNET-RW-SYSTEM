import { useEffect, useRef, useState } from 'react';
import { useLocation } from 'react-router';
import { t, useLang } from '../i18n';
import { createTracker, sectionOf, type Entry, type Section, type VisitConfig } from './address';
import { answerVisits, useConsent } from './consent';
import { afterLoad, forgetVisitor, sendVisit, stopVisits } from './frame';
import './visits.css';

function question(config: VisitConfig): string {
  const metrika = config.landing.includes('metrika') || config.cabinet.includes('metrika');
  const google = config.landing.includes('google') || config.cabinet.includes('google');
  if (metrika && google) {
    return t('Сайт считает посещения с помощью Яндекс Метрики и Google Analytics. Для этого нужны файлы cookie.');
  }
  return metrika
    ? t('Сайт считает посещения с помощью Яндекс Метрики. Для этого нужны файлы cookie.')
    : t('Сайт считает посещения с помощью Google Analytics. Для этого нужны файлы cookie.');
}

export function Visits({ config, entry }: { config: VisitConfig; entry: Entry }) {
  const { pathname } = useLocation();
  const { answer, asking } = useConsent();
  const [loaded, setLoaded] = useState(false);
  const track = useRef<((section: Section | null) => void) | null>(null);
  const allowed = !config.ask || answer === 'yes';
  const section = sectionOf(pathname, config.pages);
  useLang();

  useEffect(() => afterLoad(() => setLoaded(true)), []);

  useEffect(() => {
    if (!loaded || !allowed) {
      return;
    }
    track.current ??= createTracker(window.location.origin, config, entry, sendVisit);
    track.current(sectionOf(pathname, config.pages));
  }, [loaded, allowed, pathname, config, entry]);

  useEffect(() => {
    if (config.ask && answer === 'no') {
      track.current = null;
      stopVisits();
      forgetVisitor();
    }
  }, [config, answer]);

  if (!loaded || !config.ask || (answer !== null && !asking) || !section || config[section.place].length === 0) {
    return null;
  }
  return (
    <section className="vst" aria-label={t('Файлы cookie')}>
      <p>{question(config)}</p>
      <div className="vst-btns">
        <button type="button" onClick={() => answerVisits('yes')}>
          {t('Разрешить')}
        </button>
        <button type="button" onClick={() => answerVisits('no')}>
          {t('Не разрешать')}
        </button>
      </div>
    </section>
  );
}
