import { useState } from 'react';
import { Icon } from '../../lib/icons';
import { tgLength } from '../../lib/tgMarkup';
import { CAPTION_MAX, DESCRIPTION_MAX, DESCRIPTION_RAW_MAX, DescriptionField, descriptionProblem } from './Description';
import { hasText, LOCATIONS_MAX, LOCATIONS_RAW_MAX, TEXT_KEYS, type TextKey, type Texts } from './model';

type Lang = 'ru' | 'en';

const FIELDS: Record<TextKey, { tab: string; label: string; hint: string; what: string; placeholder: string; max: number; rawMax: number }> = {
  bot: {
    tab: 'Бот',
    label: 'Описание для бота',
    hint: 'На экране тарифа при покупке. Пусто — бот покажет «Описание для клиента».',
    what: 'описание',
    placeholder: 'Чем этот текст отличается от общего описания?',
    max: DESCRIPTION_MAX,
    rawMax: DESCRIPTION_RAW_MAX,
  },
  site: {
    tab: 'Сайт',
    label: 'Описание для сайта',
    hint: 'На лендинге, в кабинете и в мини-приложении. Пусто — там будет «Описание для клиента».',
    what: 'описание',
    placeholder: 'Например: одна-две строки о тарифе',
    max: DESCRIPTION_MAX,
    rawMax: DESCRIPTION_RAW_MAX,
  },
  locations: {
    tab: 'Локации',
    label: 'Текст кнопки «Локации»',
    hint: 'Кнопка «Локации» появится в боте, в карточке подписки с этим тарифом. Пусто — кнопки нет.',
    what: 'текст',
    placeholder: 'Например: страны и города тарифа, для чего какой сервер',
    max: LOCATIONS_MAX,
    rawMax: LOCATIONS_RAW_MAX,
  },
};

const PICTURE_NOTE = 'С картинкой Telegram показывает до 1024 знаков: если у раздела «Подписка» в боте есть картинка, этот экран уйдёт без неё.';

type Props = {
  texts: Texts;
  name: string;
  english: boolean;
  disabled: boolean;
  onChange: (texts: Texts) => void;
};

export function OwnTexts({ texts, name, english, disabled, onChange }: Props) {
  const [key, setKey] = useState<TextKey>('bot');
  const [picked, setPicked] = useState<Lang>('ru');
  const lang: Lang = english ? picked : 'ru';
  const field = FIELDS[key];
  const value = texts[key][lang];
  const broken = (item: TextKey) => (['ru', 'en'] as const).some((l) => descriptionProblem(texts[item][l], undefined, FIELDS[item].max, FIELDS[item].rawMax) !== null);
  const translation = lang === 'en' ? ' Если английского текста нет, клиент увидит русский.' : '';
  const long = key === 'locations' && tgLength(value) + 40 > CAPTION_MAX;

  return (
    <div className="tf-block tf-own" role="group" aria-label="Тексты">
      <div className="tf-col" style={{ gap: 4 }}>
        <span className="tf-bt">Тексты</span>
        <span className="muted">Свой текст для бота и для сайта вместо общего описания, а также «Локации».</span>
      </div>
      <div className="tf-own-bar">
        <div className="segs" role="group" aria-label="Какой текст редактировать">
          {TEXT_KEYS.map((item) => (
            <button key={item} type="button" aria-pressed={key === item} className={broken(item) ? 'tf-own-bad' : undefined} onClick={() => setKey(item)}>
              {FIELDS[item].tab}
              {hasText(texts[item], english) ? (
                <>
                  <Icon name="check" size={14} stroke={2.4} />
                  <span className="sr-only">заполнено</span>
                </>
              ) : null}
            </button>
          ))}
        </div>
        {english ? (
          <div className="segs" role="group" aria-label="Язык текста">
            <button type="button" aria-pressed={lang === 'ru'} onClick={() => setPicked('ru')}>
              Русский
            </button>
            <button type="button" aria-pressed={lang === 'en'} onClick={() => setPicked('en')}>
              English
            </button>
          </div>
        ) : null}
      </div>
      <DescriptionField
        key={`${key}-${lang}`}
        value={value}
        name={name}
        own={{ label: field.label, hint: long ? PICTURE_NOTE : `${field.hint}${translation}`, what: field.what, max: field.max, rawMax: field.rawMax }}
        placeholder={field.placeholder}
        lang={lang}
        onChange={(next) => onChange({ ...texts, [key]: { ...texts[key], [lang]: next } })}
        disabled={disabled}
      />
    </div>
  );
}
