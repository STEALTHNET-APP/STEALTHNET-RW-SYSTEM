import { ACCOUNT } from './en-account';
import { BUY } from './en-buy';
import { CABINET } from './en-cabinet';
import { CABINET2 } from './en-cabinet2';
import { COMMON } from './en-common';
import { CONNECT } from './en-connect';
import { DEVICE } from './en-device';
import { HIGHLIGHTS } from './en-highlights';
import { INVITED } from './en-invited';
import { MINI } from './en-mini';
import { NEWS } from './en-news';
import { OPEN } from './en-open';
import { OWNSUB } from './en-ownsub';
import { PROMO } from './en-promo';
import { SALE } from './en-sale';
import { SITE } from './en-site';
import { SUPPORT } from './en-support';
import { SURVEY } from './en-survey';
import { VERIFY } from './en-verify';

export const EN: Record<string, string> = { ...COMMON, ...CABINET, ...CABINET2, ...MINI, ...SITE, ...ACCOUNT, ...CONNECT, ...PROMO, ...VERIFY, ...SUPPORT, ...OPEN, ...SALE, ...NEWS, ...DEVICE, ...OWNSUB, ...BUY, ...HIGHLIGHTS, ...INVITED, ...SURVEY };

export const PLURALS: Record<string, [string, string]> = {
  день: ['day', 'days'],
  месяц: ['month', 'months'],
  минуту: ['minute', 'minutes'],
  час: ['hour', 'hours'],
  устройство: ['device', 'devices'],
  звезда: ['star', 'stars'],
  оплата: ['payment', 'payments'],
  покупку: ['purchase', 'purchases'],
  вращение: ['spin', 'spins'],
  символ: ['character', 'characters'],
  'вращение есть': ['spin left', 'spins left'],
  'день остался': ['day left', 'days left'],
  пришёл: ['joined', 'joined'],
  друг: ['friend', 'friends'],
  друга: ['friend', 'friends'],
  'новый ответ': ['new reply', 'new replies'],
};
