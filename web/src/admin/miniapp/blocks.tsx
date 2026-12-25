import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import type { Lang } from '../../lib/i18n';
import { extIcon } from '../../lib/extModules';
import { Icon } from '../../lib/icons';
import { ACTION_KEYS, imageUrl, isSection, moduleIn, moduleOf, moduleTarget, TAB_KEYS, tabKey, type Banner, type Header, type HomeBlock, type Item, type MiniImage, type ProfileBlock, type SectionKey, type Tab } from '../../mini/config';
import { actionText, EMPTY_TEXTS, FRIENDS_TEXTS, rowText, tabText } from '../../mini/labels';
import { Switch } from '../ui';
import { AddSelect, AudienceField, Field, GlyphField, Grip, MoveButtons, PhraseField, sectionOff, sendImage, TargetField, useDragOrder, weight } from './fields';
import {
  audienceText,
  bannerProblem,
  chars,
  editorRows,
  freeModules,
  itemIcon,
  itemName,
  linkText,
  moduleInfo,
  moved,
  ownItemProblem,
  SECTION_TITLES,
  TAB_NOTES,
  tabFixed,
  tabName,
  trimRows,
  working,
  type ImageRules,
  type Limits,
  type ModuleInfo,
  type SectionInfo,
} from './model';
import { PictureSlots } from './PictureSlots';

export type Kit = {
  lang: Lang;
  phone: boolean;
  limits: Limits;
  rules: ImageRules;
  sections: SectionInfo[];
  modules: ModuleInfo[];
  onHome: (module: string) => boolean;
  hideOnHome: (module: string) => void;
  english: boolean;
  text: (ru: string) => string;
};

type BodyProps<B> = { block: B; change: (next: B) => void; kit: Kit };

function replace<T>(list: T[], index: number, next: T): T[] {
  return list.map((item, i) => (i === index ? next : item));
}

type RowProps = {
  name: string;
  note?: string | null;
  bad?: string | null;
  icon?: ReactNode;
  open: boolean;
  muted?: boolean;
  onOpen: () => void;
  grip?: ReactNode;
  end: ReactNode;
  drag?: ReturnType<ReturnType<typeof useDragOrder>['row']>;
  mark?: string;
  children?: ReactNode;
};

function Row({ name, note, bad, icon, open, muted, onOpen, grip, end, drag, mark = '', children }: RowProps) {
  return (
    <div className={`mce-item${open ? ' open' : ''}${muted ? ' muted' : ''}${mark}`} data-drag="" {...drag}>
      <div className="mce-item-head">
        {grip}
        {icon}
        <button type="button" className="mce-item-main" aria-expanded={open} onClick={onOpen}>
          <span className="mce-item-text">
            <span className="mce-item-name">{name}</span>
            {bad ? <span className="err">{bad}</span> : note ? <span className="cap">{note}</span> : null}
          </span>
          <Icon name="chevron-down" size={16} />
        </button>
        {end}
      </div>
      {open ? <div className="mce-item-body">{children}</div> : null}
    </div>
  );
}

function sectionLabel(item: Item, to: string | null): Item['label'] {
  const own = item.label?.ru?.trim();
  const standard = !own || (isSection(item.to) && own === SECTION_TITLES[item.to]);
  if (standard && moduleOf(to)) {
    return undefined;
  }
  return standard && isSection(to) ? { ...item.label, ru: SECTION_TITLES[to] } : item.label;
}

function moduleName(label: Item['label'], button: string, lang: Lang, max: number): { standard: string | null; placeholder: string; hint?: string } {
  const standard = lang === 'en' ? label?.ru?.trim() || button : button;
  return chars(standard) > max ? { standard: null, placeholder: standard, hint: `Название модуля длиннее ${max} символов и обрежется, задайте короткое` } : { standard, placeholder: standard };
}

function ModuleHint({ value }: { value: boolean }) {
  return (
    <p className="cap mce-asks">
      {value ? 'Справа будет статус от модуля, если модуль его присылает. В превью для примера «3 из 5». ' : 'Статуса здесь не видно, он показывается в «Разделах» и в ссылках профиля. '}
      Модуль может прислать клиенту своё название или скрыть кнопку. Название, заданное здесь, главнее
    </p>
  );
}

function HideOnHome({ module, kit }: { module: string; kit: Kit }) {
  if (!kit.onHome(module)) {
    return null;
  }
  return (
    <div className="mce-twice">
      <span className="cap">Эта кнопка есть и на главной, в «Разделах»</span>
      <button type="button" className="b36" onClick={() => kit.hideOnHome(module)}>
        Скрыть на главной
      </button>
    </div>
  );
}

function ItemsList({ items, onChange, kit, standard, labelMax, removable, what }: { items: Item[]; onChange: (next: Item[]) => void; kit: Kit; standard: (key: SectionKey) => string; labelMax: number; removable: boolean; what: string }) {
  const last = items[items.length - 1];
  const placed = !!last && moduleIn(last) !== null;
  const added = !!last && !last.std && !placed && !last.label?.ru;
  const [open, setOpen] = useState<number | null>(added ? items.length - 1 : null);
  const size = useRef(items.length);
  useEffect(() => {
    if (items.length > size.current && (added || placed)) {
      setOpen(items.length - 1);
    }
    size.current = items.length;
  }, [items.length, added, placed]);
  const move = (from: number, to: number) => {
    onChange(moved(items, from, to));
    setOpen((current) => (current === from ? to : null));
  };
  const order = useDragOrder(what, move);
  const ruText = (key: SectionKey) => standard(key);
  return (
    <div className="mce-items">
      {items.map((item, index) => {
        const module = item.std ? null : moduleInfo(kit.modules, item.to);
        const name = itemName(item, ruText, kit.modules);
        const title = module ? moduleName(item.label, module.button, kit.lang, labelMax) : null;
        const bad = item.std ? null : ownItemProblem(item, labelMax, kit.limits);
        const off = item.std ? sectionOff(kit.sections, item.std) : module ? module.off : isSection(item.to) ? sectionOff(kit.sections, item.to) : null;
        const renamed = item.std && item.label?.ru?.trim() ? SECTION_TITLES[item.std] : null;
        const own = module ? `Модуль${item.label?.ru?.trim() ? ` «${module.button}»` : ''}` : linkText(item.to);
        const note = (module && off ? `${off}: клиенты не видят` : off) ?? renamed ?? (item.std === 'addons' ? 'Виден, когда подписка работает' : item.std ? null : `${own} · ${audienceText(item.for)}`);
        const hidden = item.on === false;
        const set = (next: Item) => onChange(replace(items, index, next));
        return (
          <Row
            key={item.std ?? `own-${index}`}
            name={name}
            note={note}
            bad={bad ? bad.charAt(0).toUpperCase() + bad.slice(1) : null}
            muted={hidden || !!off}
            icon={<Icon name={itemIcon(item, kit.modules)} size={18} />}
            grip={<Grip order={order} index={index} phone={kit.phone} name={name} />}
            drag={order.row(index)}
            mark={order.mark(index)}
            open={open === index}
            onOpen={() => setOpen(open === index ? null : index)}
            end={
              removable ? (
                <button type="button" className="mce-icon hov" aria-label={`Убрать: ${name}`} onClick={() => (onChange(items.filter((_, i) => i !== index)), setOpen(null))}>
                  <Icon name="close" size={16} />
                </button>
              ) : (
                <Switch on={!hidden} onToggle={() => set({ ...item, on: hidden ? undefined : false })} label={`Показывать «${name}»`} />
              )
            }
          >
            {module && what !== 'section' ? <HideOnHome module={module.module} kit={kit} /> : null}
            {module?.asks && !module.off ? <ModuleHint value={what !== 'action'} /> : null}
            <PhraseField
              label="Название"
              value={item.label}
              lang={kit.lang}
              max={labelMax}
              standard={item.std ? kit.text(standard(item.std)) : (title?.standard ?? null)}
              placeholder={title?.placeholder}
              hint={what === 'section' && item.std === 'friends' ? 'Так же называются кнопка в профиле и раздел в кабинете на сайте' : title?.hint}
              onChange={(label) => set({ ...item, label })}
            />
            {item.std ? null : (
              <>
                {module && what === 'section' ? null : (
                  <TargetField
                    label="Куда ведёт"
                    to={item.to}
                    sections={kit.sections}
                    modules={kit.modules}
                    offered={what === 'section' ? undefined : freeModules(kit.modules, items.filter((_, i) => i !== index))}
                    max={kit.limits.url}
                    onChange={(to) => set({ ...item, to: to ?? undefined, label: sectionLabel(item, to) })}
                  />
                )}
                <GlyphField value={item.icon} standard={module ? extIcon(module.icon) : undefined} shown={itemIcon(item)} onChange={(icon) => set({ ...item, icon })} />
                <AudienceField value={item.for} onChange={(next) => set({ ...item, for: next })} />
              </>
            )}
            <div className="mce-foot">
              <MoveButtons name={name} first={index === 0} last={index === items.length - 1} onUp={() => move(index, index - 1)} onDown={() => move(index, index + 1)} />
              {!item.std && !removable && (!module || module.gone || what !== 'section') ? (
                <button
                  type="button"
                  className="mce-reset"
                  onClick={() => {
                    onChange(items.filter((_, i) => i !== index));
                    setOpen(null);
                  }}
                >
                  {module ? 'Убрать отсюда' : 'Удалить ссылку'}
                </button>
              ) : null}
            </div>
          </Row>
        );
      })}
    </div>
  );
}

function moduleOptions(modules: ModuleInfo[]): Array<{ key: string; name: string }> {
  return modules.map((item) => ({ key: moduleTarget(item.module), name: `Модуль «${item.button}»` }));
}

function ownLink(): Item {
  return { label: {}, to: '' };
}

export function HeaderBody({ header, onChange }: { header: Header; onChange: (next: Header) => void }) {
  return (
    <>
      <label className="mce-toggle">
        <Switch on={header.balance} onToggle={() => onChange({ ...header, balance: !header.balance })} label="Показывать баланс в шапке" />
        <span>Показывать баланс</span>
      </label>
      <label className="mce-toggle">
        <Switch on={header.avatar} onToggle={() => onChange({ ...header, avatar: !header.avatar })} label="Показывать аватар клиента в шапке" />
        <span>Показывать аватар клиента, нажатие открывает профиль</span>
      </label>
      <span className="cap">
        Название меняется в{' '}
        <Link className="link" to="/admin/settings/general">
          «Общих»
        </Link>
        , логотип, цвет и тема — в{' '}
        <Link className="link" to="/admin/settings/look">
          «Оформлении»
        </Link>
      </span>
    </>
  );
}

function pictureOrder(english: boolean): string {
  return english ? 'Клиент с английским видит английскую в обеих темах. Остальные в светлой теме видят светлую, а если её нет — основную.' : 'В светлой теме клиент видит светлую, а если её нет — основную.';
}

function sizeOf(image: MiniImage | null | undefined): string | undefined {
  return image?.width && image.height ? `${image.width}×${image.height}` : undefined;
}

function BannersBody({ block, change, kit }: BodyProps<Extract<HomeBlock, { kind: 'banners' }>>) {
  const items = block.items ?? [];
  const [open, setOpen] = useState<number | null>(items.length === 1 ? 0 : null);
  const commit = (next: Banner[]) => change({ ...block, items: next });
  const move = (from: number, to: number) => {
    commit(moved(items, from, to));
    setOpen((current) => (current === from ? to : null));
  };
  const order = useDragOrder('banner', move);
  return (
    <>
      {items.length ? (
        <div className="mce-items">
          {items.map((banner, index) => {
            const bad = bannerProblem(banner, kit.limits);
            const name = banner.title?.ru?.trim() || `Баннер ${index + 1}`;
            const set = (next: Banner) => commit(replace(items, index, next));
            const off = isSection(banner.to) ? sectionOff(kit.sections, banner.to) : (moduleInfo(kit.modules, banner.to)?.off ?? null);
            const hidden = banner.on === false;
            return (
              <Row
                key={index}
                name={name}
                note={off ?? `${banner.to ? linkText(banner.to, kit.modules) : 'Без ссылки'} · ${audienceText(banner.for)}`}
                bad={bad ? bad.charAt(0).toUpperCase() + bad.slice(1) : null}
                muted={hidden || !!off}
                grip={<Grip order={order} index={index} phone={kit.phone || items.length < 2} name={name} />}
                drag={order.row(index)}
                mark={order.mark(index)}
                open={open === index}
                onOpen={() => setOpen(open === index ? null : index)}
                end={<Switch on={!hidden} onToggle={() => set({ ...banner, on: hidden ? undefined : false })} label={`Показывать «${name}»`} />}
              >
                <Field label="Картинка" hint={`${pictureOrder(kit.english)} PNG, JPEG, WebP до ${weight(kit.rules.max_bytes)} или SVG до 256 КБ, лучше горизонтальная от 1000 точек в ширину`}>
                  <PictureSlots
                    shape="wide"
                    what={name}
                    types={kit.rules.types}
                    send={(file) => sendImage(file, kit.rules)}
                    slots={[
                      { key: 'main', name: 'Основная', back: 'dark', src: imageUrl(banner.image), size: sizeOf(banner.image), onChange: (image) => set({ ...banner, image: image ?? undefined }) },
                      { key: 'light', name: 'Светлая тема', back: 'light', src: imageUrl(banner.image_light), size: sizeOf(banner.image_light), onChange: (image) => set({ ...banner, image_light: image ?? undefined }) },
                      ...(kit.english ? [{ key: 'en', name: 'Английский', back: 'plain' as const, src: imageUrl(banner.image_en), size: sizeOf(banner.image_en), onChange: (image: MiniImage | null) => set({ ...banner, image_en: image ?? undefined }) }] : []),
                    ]}
                  />
                </Field>
                <PhraseField label="Заголовок" value={banner.title} lang={kit.lang} max={kit.limits.banner_title} onChange={(title) => set({ ...banner, title })} />
                <PhraseField label="Текст" value={banner.text} lang={kit.lang} max={kit.limits.banner_text} multiline rows={2} onChange={(text) => set({ ...banner, text })} />
                <TargetField label="Куда ведёт" to={banner.to} none="Никуда" sections={kit.sections} modules={kit.modules} offered={working(kit.modules)} max={kit.limits.url} onChange={(to) => set({ ...banner, to: to ?? undefined })} />
                <AudienceField value={banner.for} onChange={(next) => set({ ...banner, for: next })} />
                <div className="mce-foot">
                  {items.length > 1 ? (
                    <MoveButtons name={name} first={index === 0} last={index === items.length - 1} onUp={() => move(index, index - 1)} onDown={() => move(index, index + 1)} />
                  ) : null}
                  <button
                    type="button"
                    className="mce-reset"
                    onClick={() => {
                      commit(items.filter((_, i) => i !== index));
                      setOpen(null);
                    }}
                  >
                    Удалить баннер
                  </button>
                </div>
              </Row>
            );
          })}
        </div>
      ) : (
        <span className="cap">Баннер — картинка или карточка с текстом: акция, новость, ссылка на канал. Если баннеров несколько, их листают вбок</span>
      )}
      {items.length < kit.limits.banners ? (
        <button
          type="button"
          className="mce-add"
          onClick={() => {
            commit([...items, {}]);
            setOpen(items.length);
          }}
        >
          <Icon name="plus" size={16} />
          Добавить баннер
        </button>
      ) : (
        <span className="cap">Больше {kit.limits.banners} баннеров не поместится</span>
      )}
    </>
  );
}

function GreetingBody({ block, change, kit }: BodyProps<Extract<HomeBlock, { kind: 'greeting' }>>) {
  return (
    <>
      <PhraseField
        label="Заголовок"
        value={block.title}
        lang={kit.lang}
        max={kit.limits.greeting_title}
        placeholder={kit.lang === 'en' ? 'Hi, {name}!' : 'Привет, {name}!'}
        hint="{name} — имя клиента из Telegram. Если имени нет, текст останется без него"
        onChange={(title) => change({ ...block, title })}
      />
      <PhraseField label="Текст" value={block.text} lang={kit.lang} max={kit.limits.greeting_text} multiline onChange={(text) => change({ ...block, text })} />
      <AudienceField value={block.for} onChange={(next) => change({ ...block, for: next })} />
    </>
  );
}

function SubscriptionBody({ block, change, kit }: BodyProps<Extract<HomeBlock, { kind: 'subscription' }>>) {
  const look = block.look ?? 'ring';
  const empty = block.empty ?? {};
  const set = (patch: typeof empty) => change({ ...block, empty: { ...empty, ...patch } });
  return (
    <>
      <div className="mce-field">
        <span className="mce-label">Вид</span>
        <div role="group" aria-label="Вид подписки" className="segs mce-segs">
          <button type="button" aria-pressed={look === 'ring'} onClick={() => change({ ...block, look: undefined })}>
            Круг
          </button>
          <button type="button" aria-pressed={look === 'compact'} onClick={() => change({ ...block, look: 'compact' })}>
            Компактно
          </button>
        </div>
        <span className="cap">Дни, трафик и кнопка «Подключить» или «Продлить» есть в обоих видах</span>
      </div>
      <label className="mce-toggle">
        <Switch on={block.autorenew === true} onToggle={() => change({ ...block, autorenew: block.autorenew ? undefined : true })} label="Переключатель автопродления" />
        <span>Переключатель автопродления</span>
      </label>
      <span className="cap">Клиент включает и выключает автопродление сам и видит, что и когда спишется, как в кабинете. Пока переключателя нет, клиент включает автопродление в кабинете на сайте</span>
      <span className="mce-group">Когда подписки нет</span>
      <PhraseField label="Заголовок" value={empty.title} lang={kit.lang} max={kit.limits.empty_title} standard={kit.text(EMPTY_TEXTS.title)} onChange={(title) => set({ title })} />
      <PhraseField label="Строка под ним" value={empty.line} lang={kit.lang} max={kit.limits.empty_line} standard={kit.text(EMPTY_TEXTS.line)} hint="Пустое поле — строки не будет" onChange={(line) => set({ line })} />
      <PhraseField label="Кнопка" value={empty.button} lang={kit.lang} max={kit.limits.button} standard={kit.text(EMPTY_TEXTS.button)} hint="Всегда ведёт в «Тарифы»" onChange={(button) => set({ button })} />
    </>
  );
}

function ActionsBody({ block, change, kit }: BodyProps<Extract<HomeBlock, { kind: 'actions' }>>) {
  const items = block.items ?? [];
  const left = ACTION_KEYS.filter((key) => !items.some((item) => item.std === key)).map((key) => ({ key: key as string, name: SECTION_TITLES[key] }));
  return (
    <>
      {items.length ? (
        <ItemsList items={items} kit={kit} standard={actionText} labelMax={kit.limits.button} removable what="action" onChange={(next) => change({ ...block, items: next })} />
      ) : (
        <span className="cap">Кнопок нет</span>
      )}
      {items.length < kit.limits.actions ? (
        <AddSelect
          label="Добавить кнопку"
          options={[...left, ...moduleOptions(freeModules(kit.modules, items)), { key: 'own', name: 'Своя ссылка' }]}
          onPick={(key) => change({ ...block, items: [...items, isSection(key) ? { std: key } : moduleOf(key) ? { to: key } : ownLink()] })}
        />
      ) : null}
      <span className="cap">До {kit.limits.actions} кнопок. «Продлить» и «Устройства» видны, когда подписка есть; у закончившейся вместо «Продлить» — «Подключить»</span>
    </>
  );
}

function SectionsBody({ block, change, kit }: BodyProps<Extract<HomeBlock, { kind: 'sections' }>>) {
  const items = editorRows(block.items ?? [], kit.modules);
  const own = items.filter((item) => !item.std && !moduleIn(item)).length;
  const commit = (next: Item[]) => change({ ...block, items: trimRows(next, kit.modules) });
  return (
    <>
      <ItemsList items={items} kit={kit} standard={rowText} labelMax={kit.limits.label} removable={false} what="section" onChange={commit} />
      {own < kit.limits.links ? (
        <button type="button" className="mce-add" onClick={() => commit([...items, ownLink()])}>
          <Icon name="plus" size={16} />
          Добавить свою ссылку
        </button>
      ) : null}
      <span className="cap">Скрытый раздел открывается по прямой ссылке и из бота. Поддержка и история оплат всегда есть в профиле</span>
    </>
  );
}

export function HomeBody({ block, change, kit }: BodyProps<HomeBlock>) {
  switch (block.kind) {
    case 'banners':
      return <BannersBody block={block} change={change} kit={kit} />;
    case 'greeting':
      return <GreetingBody block={block} change={change} kit={kit} />;
    case 'subscription':
      return <SubscriptionBody block={block} change={change} kit={kit} />;
    case 'actions':
      return <ActionsBody block={block} change={change} kit={kit} />;
    case 'sections':
      return <SectionsBody block={block} change={change} kit={kit} />;
  }
}

type FriendsTerms = { percent: number; gift: boolean };

function FriendsBody({ block, change, kit, percent, gift }: BodyProps<Extract<ProfileBlock, { kind: 'friends' }>> & FriendsTerms) {
  const place = block.place === 'card' ? 'card' : 'screen';
  const off = sectionOff(kit.sections, 'friends');
  return (
    <>
      {off ? <span className="warn-line">{off}: клиенты блок не видят</span> : null}
      <div className="mce-field">
        <span className="mce-label">Где показывать</span>
        <div role="group" aria-label="Где показывать друзей" className="segs mce-segs">
          <button type="button" aria-pressed={place === 'screen'} onClick={() => change({ ...block, place: undefined })}>
            Отдельным экраном
          </button>
          <button type="button" aria-pressed={place === 'card'} onClick={() => change({ ...block, place: 'card' })}>
            В профиле
          </button>
        </div>
        <span className="cap">
          {place === 'screen' ? `В профиле кнопка «Друзья», ссылка и ${gift ? 'условия подарка' : 'проценты'} на отдельном экране. Название кнопки меняется в «Главная → Разделы → Друзья»` : `Ссылка, итоги и ${gift ? 'условия подарка' : 'проценты'} прямо в профиле`}
        </span>
      </div>
      <PhraseField label="Заголовок" value={block.title} lang={kit.lang} max={kit.limits.friends_title} standard={kit.text(FRIENDS_TEXTS.title)} onChange={(title) => change({ ...block, title })} />
      <PhraseField
        label="Текст"
        value={block.text}
        lang={kit.lang}
        max={kit.limits.friends_text}
        standard={kit.text(FRIENDS_TEXTS.text)}
        multiline
        hint={
          gift
            ? 'Текст над строками с процентами. В «Рефералах» включён подарок за друга, поэтому сейчас клиенты этот текст не видят'
            : `Текст над строками с процентами. {percent} — процент первого уровня из модуля «Рефералы», сейчас ${percent}. Пустое поле — без текста`
        }
        onChange={(text) => change({ ...block, text })}
      />
      <label className="mce-toggle">
        <Switch on={block.qr === true} onToggle={() => change({ ...block, qr: block.qr === true ? undefined : true })} label="Показывать QR-код приглашения" />
        <span>QR-код приглашения</span>
      </label>
      <span className="cap">Под ссылкой появится «Показать QR-код»: клиент откроет код ссылки на сайт или на бота и покажет его другу</span>
    </>
  );
}

function PersonBody({ block, change }: BodyProps<Extract<ProfileBlock, { kind: 'person' }>>) {
  const buttons = block.buttons !== false;
  return (
    <>
      <span className="cap">Квадратное фото клиента из Telegram, под ним имя и @username. Шапка всегда сверху экрана. Если фото нет или клиент его скрыл, видна первая буква имени. Без шапки сверху будет заголовок «Профиль»</span>
      {block.on === false ? null : (
        <>
          <label className="mce-toggle">
            <Switch on={buttons} onToggle={() => change({ ...block, buttons: buttons ? false : undefined })} label="Показывать кнопки под именем" />
            <span>Кнопки под именем</span>
          </label>
          <span className="cap">«Пополнить», «Друзья», «Поддержка» и «Оплаты» — те, что клиенту доступны. Без кнопок поддержка, оплаты и «Друзья» видны ниже строками</span>
        </>
      )}
    </>
  );
}

function HelpBody({ block, change, kit }: BodyProps<Extract<ProfileBlock, { kind: 'help' }>>) {
  const gifts = block.gifts === true;
  const off = sectionOff(kit.sections, 'gifts');
  return (
    <>
      <label className="mce-toggle">
        <Switch on={gifts} onToggle={() => change({ ...block, gifts: gifts ? undefined : true })} label="Показывать «Подарить подписку» в профиле" />
        <span>Показывать «Подарить подписку»</span>
      </label>
      {gifts && off ? <span className="warn-line">{off}: клиенты строку не видят</span> : null}
      <span className="cap">
        История оплат и поддержка есть у клиента всегда. Куда приходят обращения, решается в{' '}
        <Link className="link" to="/admin/settings/general">
          «Общих»
        </Link>
      </span>
    </>
  );
}

function LinksBody({ block, change, kit }: BodyProps<Extract<ProfileBlock, { kind: 'links' }>>) {
  const items = block.items ?? [];
  return (
    <>
      {items.length ? (
        <ItemsList items={items} kit={kit} standard={rowText} labelMax={kit.limits.label} removable={false} what="link" onChange={(next) => change({ ...block, items: next })} />
      ) : (
        <span className="cap">Канал, сайт, страница статуса, раздел модуля — всё, что должно быть под рукой у клиента</span>
      )}
      {items.length < kit.limits.links ? (
        <button type="button" className="mce-add" onClick={() => change({ ...block, items: [...items, ownLink()] })}>
          <Icon name="plus" size={16} />
          Добавить ссылку
        </button>
      ) : null}
      {items.length < kit.limits.links ? <AddSelect label="Добавить модуль" options={moduleOptions(freeModules(kit.modules, items))} onPick={(key) => change({ ...block, items: [...items, { to: key }] })} /> : null}
    </>
  );
}

export function ProfileBody({ block, change, kit, percent, gift }: BodyProps<ProfileBlock> & FriendsTerms) {
  switch (block.kind) {
    case 'person':
      return <PersonBody block={block} change={change} kit={kit} />;
    case 'balance':
      return <span className="cap">Строки «Подписка» со сроком и «Баланс» с суммой. Клиент с деньгами на балансе видит баланс, даже если блок скрыт</span>;
    case 'friends':
      return <FriendsBody block={block} change={change} kit={kit} percent={percent} gift={gift} />;
    case 'links':
      return <LinksBody block={block} change={change} kit={kit} />;
    case 'help':
      return <HelpBody block={block} change={change} kit={kit} />;
    case 'documents':
      return (
        <span className="cap">
          Список берётся из раздела{' '}
          <Link className="link" to="/admin/settings/documents">
            «Документы»
          </Link>
          . Если документов нет, блока тоже нет
        </span>
      );
    case 'account':
      return (
        <span className="cap">
          Почта, пароль для сайта, вход по коду и язык. Состав зависит от{' '}
          <Link className="link" to="/admin/settings/client">
            «Кабинета и мини-приложения»
          </Link>
        </span>
      );
  }
}

export function TabsEditor({ tabs, onChange, kit }: { tabs: Tab[]; onChange: (next: Tab[]) => void; kit: Kit }) {
  const move = (from: number, to: number) => onChange(moved(tabs, from, to));
  const order = useDragOrder('tab', move);
  const left = TAB_KEYS.filter((key) => !tabs.some((tab) => tab.std === key)).map((key) => ({ key: key as string, name: SECTION_TITLES[key] }));
  return (
    <>
      <div className="card mce-list">
        {tabs.map((tab, index) => {
          const name = tabName(tab, kit.modules);
          const fixed = !!tab.std && tabFixed(tab.std);
          return (
            <div key={tabKey(tab)} className={`mce-tab${order.mark(index)}`} data-drag="" {...order.row(index)}>
              <Grip order={order} index={index} phone={kit.phone} name={name} />
              <TabFields tab={tab} kit={kit} onChange={(next) => onChange(replace(tabs, index, next))} />
              <span className="mce-tab-tools">
                <button type="button" className="mce-icon hov" aria-label={`${name}: выше`} disabled={index === 0} onClick={() => move(index, index - 1)}>
                  <Icon name="arrow-up" size={16} />
                </button>
                <button type="button" className="mce-icon hov" aria-label={`${name}: ниже`} disabled={index === tabs.length - 1} onClick={() => move(index, index + 1)}>
                  <Icon name="arrow-down" size={16} />
                </button>
                {fixed && tab.std ? (
                  <span className="mce-icon" title={`Убрать нельзя: ${TAB_NOTES[tab.std] ?? ''}`} role="img" aria-label={`Вкладку «${name}» убрать нельзя`}>
                    <Icon name="lock" size={16} />
                  </span>
                ) : (
                  <button
                    type="button"
                    className="mce-icon hov"
                    aria-label={`Убрать вкладку «${name}»`}
                    disabled={tabs.length <= kit.limits.tabs_min}
                    onClick={() => onChange(tabs.filter((_, i) => i !== index))}
                  >
                    <Icon name="close" size={16} />
                  </button>
                )}
              </span>
            </div>
          );
        })}
      </div>
      {tabs.length < kit.limits.tabs_max ? <AddSelect label="Добавить вкладку" options={[...left, ...moduleOptions(freeModules(kit.modules, tabs))]} onPick={(key) => onChange(isSection(key) ? [...tabs, { std: key }] : [...tabs.slice(0, -1), { to: key }, ...tabs.slice(-1)])} /> : null}
      <span className="cap">
        От {kit.limits.tabs_min} до {kit.limits.tabs_max} вкладок, сейчас {tabs.length}. «Главная», «Тарифы» и «Профиль» остаются всегда: без них клиент не увидит подписку, не оплатит её и не найдёт поддержку
      </span>
    </>
  );
}

function TabFields({ tab, kit, onChange }: { tab: Tab; kit: Kit; onChange: (next: Tab) => void }) {
  const module = moduleInfo(kit.modules, tab.to);
  if (module && !tab.std) {
    const title = moduleName(tab.label, module.button, kit.lang, kit.limits.tab);
    return (
      <div className={module.off ? 'mce-tab-main muted' : 'mce-tab-main'}>
        <Icon name={itemIcon({ to: tab.to, icon: tab.icon }, kit.modules)} size={20} />
        <div className="mce-tab-own">
          <PhraseField
            label={`Модуль «${module.button}»`}
            value={tab.label}
            lang={kit.lang}
            max={kit.limits.tab}
            standard={title.standard}
            placeholder={title.placeholder}
            hint={module.off ? `${module.off}: вкладки у клиента не будет` : title.hint}
            onChange={(label) => onChange({ ...tab, label })}
          />
          <span className="warn-line">Страница модуля открывается вместо мини-приложения, и этого меню на ней не видно. Назад ведёт кнопка в самом модуле</span>
          <HideOnHome module={module.module} kit={kit} />
          {module.asks && !module.off ? <ModuleHint value={false} /> : null}
          <GlyphField value={tab.icon} standard={extIcon(module.icon)} shown={module.icon} onChange={(icon) => onChange({ ...tab, icon })} />
        </div>
      </div>
    );
  }
  if (!tab.std) {
    return null;
  }
  const off = sectionOff(kit.sections, tab.std);
  return (
    <div className={off ? 'mce-tab-main muted' : 'mce-tab-main'}>
      <Icon name={itemIcon({ std: tab.std })} size={20} />
      <PhraseField label={SECTION_TITLES[tab.std]} value={tab.label} lang={kit.lang} max={kit.limits.tab} standard={kit.text(tabText(tab.std))} hint={off ? `${off}: вкладки у клиента не будет` : undefined} onChange={(label) => onChange({ ...tab, label })} />
    </div>
  );
}
