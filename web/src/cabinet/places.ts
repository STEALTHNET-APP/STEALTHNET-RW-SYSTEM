import { count } from '../lib/format';
import { t } from '../lib/i18n';

export function placesLine(left: number, limit: number): string {
  return t('Можно подключить ещё {devices} из {limit}.', { devices: count(left, 'устройство', 'устройства', 'устройств'), limit });
}
