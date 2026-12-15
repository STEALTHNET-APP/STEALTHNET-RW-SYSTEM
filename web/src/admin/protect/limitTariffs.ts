export type TariffOption = { id: number; name: string; category: string; on_sale: boolean };

export type RuleTariff = { id: number; name: string; category: string; deleted: boolean };

export type TariffItem = { id: number; name: string; note: string | null };

export type TariffGroup = { title: string | null; items: TariffItem[] };

export function tariffGroups(options: TariffOption[] | null, kept: RuleTariff[]): TariffGroup[] {
  if (options === null) {
    return kept.length ? [{ title: null, items: kept.map((tariff) => ({ id: tariff.id, name: tariff.name, note: null })) }] : [];
  }
  const groups: TariffGroup[] = [];
  for (const tariff of options) {
    const item = { id: tariff.id, name: tariff.name, note: tariff.on_sale ? null : 'не продаётся' };
    const last = groups[groups.length - 1];
    if (last && last.title === tariff.category) {
      last.items.push(item);
    } else {
      groups.push({ title: tariff.category, items: [item] });
    }
  }
  const shown = groups.length > 1 ? groups : groups.map((group) => ({ ...group, title: null }));
  const listed = new Set(options.map((tariff) => tariff.id));
  const gone = kept.filter((tariff) => !listed.has(tariff.id)).map((tariff) => ({ id: tariff.id, name: tariff.name, note: null }));
  return gone.length ? [...shown, { title: 'Удалённые', items: gone }] : shown;
}
