import type { ConnectPlatform, LinkButton } from '../cabinet/connect';

export type PageApp = { id: string; name: string; icon: string | null; link: string | null; opens: boolean; install: LinkButton[] };
export type PageApps = Partial<Record<ConnectPlatform, PageApp[]>>;
export type Picked = { app: PageApp | null; here: boolean; list: PageApp[]; platform: ConnectPlatform | null };

const ORDER: ConnectPlatform[] = ['ios', 'android', 'windows', 'macos', 'linux', 'android_tv', 'apple_tv'];

function same(app: PageApp, wanted: string): boolean {
  return app.id.toLowerCase() === wanted || app.name.toLowerCase() === wanted;
}

function unique(list: PageApp[]): PageApp[] {
  return list.filter((app, index) => list.findIndex((other) => other.name === app.name && other.link === app.link) === index);
}

export function pickApp(apps: PageApps, wanted: string | null, hint: string | null, device: ConnectPlatform): Picked {
  const own = apps[device] ?? [];
  const list = own.length > 0 ? own : unique(ORDER.flatMap((platform) => apps[platform] ?? []));
  const platform = own.length > 0 ? device : null;
  const name = wanted?.trim().toLowerCase() ?? '';
  if (name) {
    const order = [device, ...ORDER.filter((item) => item === hint), ...ORDER];
    for (const place of order) {
      const app = (apps[place] ?? []).find((item) => same(item, name));
      if (app) {
        return { app, here: place === device, list, platform };
      }
    }
  }
  return { app: null, here: false, list, platform };
}
