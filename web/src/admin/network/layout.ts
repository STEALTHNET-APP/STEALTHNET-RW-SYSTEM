import type { Money } from '../../lib/format';

export type NetState = 'active' | 'ended' | 'empty' | 'blocked';

export type NetNode = {
  client_id: number;
  name: string | null;
  telegram_username: string | null;
  telegram_id?: string | null;
  email?: string | null;
  parent: number | null;
  invited: number;
  joined_at: string;
  paid?: boolean;
  state: NetState;
  deleted: boolean;
  earned?: Money;
};

export type Network = {
  root: number;
  above: NetNode[];
  above_more: boolean;
  looped: boolean;
  nodes: NetNode[];
  loaded: Record<string, number>;
};

export type Net = {
  root: number;
  nodes: Map<number, NetNode>;
  kids: Map<number, number[]>;
  loaded: Map<number, number>;
  folded: Set<number>;
};

export type Placed = {
  key: string;
  id: number;
  more: number;
  x: number;
  y: number;
  r: number;
  angle: number;
  depth: number;
  from: { x: number; y: number } | null;
};

export type Box = { left: number; top: number; right: number; bottom: number };

export type Plan = { items: Placed[]; rings: number[]; bounds: Box };

export function build(data: Network): Net {
  const net: Net = { root: data.root, nodes: new Map(), kids: new Map(), loaded: new Map(), folded: new Set() };
  for (const node of data.nodes) {
    net.nodes.set(node.client_id, node);
    if (node.parent !== null) {
      net.kids.set(node.parent, [...(net.kids.get(node.parent) ?? []), node.client_id]);
    }
  }
  for (const [id, n] of Object.entries(data.loaded)) {
    net.loaded.set(Number(id), n);
  }
  return net;
}

export function attach(net: Net, parent: number, found: NetNode[], loaded: number): Net {
  const nodes = new Map(net.nodes);
  const fresh: number[] = [];
  for (const node of found) {
    if (!nodes.has(node.client_id)) {
      nodes.set(node.client_id, { ...node, parent });
      fresh.push(node.client_id);
    }
  }
  const folded = new Set(net.folded);
  folded.delete(parent);
  return {
    ...net,
    nodes,
    folded,
    kids: new Map(net.kids).set(parent, [...(net.kids.get(parent) ?? []), ...fresh]),
    loaded: new Map(net.loaded).set(parent, loaded),
  };
}

export function fold(net: Net, id: number, closed: boolean): Net {
  const folded = new Set(net.folded);
  if (closed) {
    folded.add(id);
  } else {
    folded.delete(id);
  }
  return { ...net, folded };
}

export function shownKids(net: Net, id: number): number[] {
  return net.folded.has(id) ? [] : (net.kids.get(id) ?? []);
}

export function canOpen(net: Net, id: number): boolean {
  return net.folded.has(id) || (hiddenKids(net, id) > 0 && shownKids(net, id).length === 0);
}

export function hiddenKids(net: Net, id: number): number {
  const node = net.nodes.get(id);
  if (!node) {
    return 0;
  }
  return Math.max(0, node.invited - (net.loaded.get(id) ?? 0));
}

export function radius(invited: number, root: boolean): number {
  if (root) {
    return 30;
  }
  return invited > 0 ? 12 + Math.min(14, Math.sqrt(invited) * 4) : 8;
}

const MORE_R = 15;
const RING = 96;
const FAN = Math.PI * 0.9;

type Twig = { id: number; more: number; r: number; depth: number; twigs: Twig[]; need: number; slot: number; out: number };

const ROW = 24;
const ROWS_MAX = 6;

const room = (r: number, depth: number) => r * 2 + (depth === 1 ? 16 : 10);

function stack(twigs: Twig[]) {
  const ends = twigs.filter((twig) => twig.twigs.length === 0 && twig.more === 0);
  const rows = Math.min(ROWS_MAX, Math.ceil(Math.sqrt(ends.length / ROW)));
  if (rows < 2) {
    return;
  }
  const r = Math.max(...ends.map((twig) => twig.r));
  ends.forEach((twig, index) => {
    const edge = index === 0 || index === ends.length - 1;
    twig.slot = room(r, twig.depth) * (edge ? 1.5 : 1 / rows);
    twig.out = edge ? 0 : (index % rows) * (r * 2 + 8);
  });
}

export function plan(net: Net): Plan {
  const rooted = net.nodes.get(net.root);
  if (!rooted) {
    return { items: [], rings: [], bounds: { left: 0, top: 0, right: 0, bottom: 0 } };
  }
  const crowd: number[] = [];
  const thick: number[] = [];
  const deep: number[] = [0];
  const grow = (id: number, depth: number): Twig => {
    const node = net.nodes.get(id) as NetNode;
    const kids = shownKids(net, id);
    const r = radius(node.invited, depth === 0);
    const twig: Twig = { id, more: 0, r, depth, need: 0, slot: room(r, depth), out: 0, twigs: kids.map((kid) => grow(kid, depth + 1)) };
    const rest = hiddenKids(net, id);
    if (rest > 0 && (kids.length > 0 || depth === 0)) {
      twig.twigs.push({ id, more: rest, r: MORE_R, depth: depth + 1, need: 0, slot: room(MORE_R, depth + 1), out: 0, twigs: [] });
    }
    stack(twig.twigs);
    for (const next of twig.twigs) {
      crowd[next.depth] = (crowd[next.depth] ?? 0) + next.slot;
      deep[next.depth] = Math.max(deep[next.depth] ?? 0, next.out);
      thick[next.depth] = Math.max(thick[next.depth] ?? 0, next.r);
    }
    return twig;
  };
  const tree = grow(net.root, 0);
  thick[0] = tree.r;

  const rings: number[] = [0];
  const settle = () => {
    for (let depth = 1; depth < thick.length; depth += 1) {
      const step = Math.max(RING, (thick[depth - 1] as number) + (thick[depth] as number) + 34);
      const least = (rings[depth - 1] as number) + (deep[depth - 1] as number) + (depth === 1 ? step + 40 : step);
      rings[depth] = Math.max(rings[depth] ?? 0, least);
    }
  };
  const kidsNeed = (twig: Twig) => twig.twigs.reduce((sum, next) => sum + next.need, 0);
  const ask = (twig: Twig): number => {
    for (const next of twig.twigs) {
      next.need = Math.max((next.slot * 1.04) / (rings[next.depth] as number), ask(next));
    }
    return kidsNeed(twig);
  };
  settle();
  while (ask(tree) > Math.PI * 2) {
    let tight = 1;
    for (let depth = 2; depth < rings.length; depth += 1) {
      if ((crowd[depth] as number) / (rings[depth] as number) > (crowd[tight] as number) / (rings[tight] as number)) {
        tight = depth;
      }
    }
    rings[tight] = (rings[tight] as number) * 1.05;
    settle();
  }

  type Spot = { twig: Twig; angle: number; depth: number; parent: number };
  const spots: Spot[] = [{ twig: tree, angle: 0, depth: 0, parent: -1 }];
  const spread = (twig: Twig, at: number, from: number, size: number) => {
    const total = kidsNeed(twig);
    let angle = from;
    for (const next of twig.twigs) {
      const part = (size * next.need) / total;
      const middle = angle + part / 2;
      const index = spots.push({ twig: next, angle: middle, depth: next.depth, parent: at }) - 1;
      const fan = Math.max(Math.min(part, FAN), kidsNeed(next));
      spread(next, index, middle - fan / 2, fan);
      angle += part;
    }
  };
  spread(tree, 0, -Math.PI / 2 - 0.4, Math.PI * 2);

  const items: Placed[] = [];
  for (const spot of spots) {
    const ring = (rings[spot.depth] as number) + spot.twig.out;
    const parent = items[spot.parent];
    items.push({
      key: spot.twig.more > 0 ? `more-${spot.twig.id}` : `c-${spot.twig.id}`,
      id: spot.twig.id,
      more: spot.twig.more,
      x: Math.cos(spot.angle) * ring,
      y: Math.sin(spot.angle) * ring,
      r: spot.twig.r,
      angle: spot.angle,
      depth: spot.depth,
      from: parent ? { x: parent.x, y: parent.y } : null,
    });
  }
  return {
    items,
    rings: rings.slice(1),
    bounds: {
      left: Math.min(...items.map((item) => item.x - item.r)),
      top: Math.min(...items.map((item) => item.y - item.r)),
      right: Math.max(...items.map((item) => item.x + item.r)),
      bottom: Math.max(...items.map((item) => item.y + item.r)),
    },
  };
}

export type Label = { key: string; x: number; y: number; anchor: 'start' | 'middle' | 'end'; box: Box };

const CELL = 64;

class Crowd {
  private cells = new Map<string, Box[]>();

  private each(box: Box, visit: (key: string) => void) {
    for (let x = Math.floor(box.left / CELL); x <= Math.floor(box.right / CELL); x += 1) {
      for (let y = Math.floor(box.top / CELL); y <= Math.floor(box.bottom / CELL); y += 1) {
        visit(`${x}:${y}`);
      }
    }
  }

  add(box: Box) {
    this.each(box, (key) => {
      const cell = this.cells.get(key);
      if (cell) {
        cell.push(box);
      } else {
        this.cells.set(key, [box]);
      }
    });
  }

  hits(box: Box): number {
    const met = new Set<Box>();
    this.each(box, (key) => {
      for (const other of this.cells.get(key) ?? []) {
        if (other.left < box.right && other.right > box.left && other.top < box.bottom && other.bottom > box.top) {
          met.add(other);
        }
      }
    });
    return met.size;
  }
}

export const LABEL_H = 16;

export function labels(items: Placed[], scale: number, width: (item: Placed) => number, always: ReadonlySet<string>): Label[] {
  const crowd = new Crowd();
  for (const item of items) {
    const r = item.r * scale + 1;
    crowd.add({ left: item.x * scale - r, right: item.x * scale + r, top: item.y * scale - r, bottom: item.y * scale + r });
  }
  const queue = items
    .filter((item) => item.more === 0)
    .sort((a, b) => Number(always.has(b.key)) - Number(always.has(a.key)) || a.depth - b.depth || b.r - a.r);
  const done: Label[] = [];
  for (const item of queue) {
    const w = width(item);
    const gap = item.r * scale + 6;
    const x = item.x * scale;
    const y = item.y * scale;
    const side = (right: boolean): Label => {
      const from = right ? x + gap : x - gap;
      return {
        key: item.key,
        x: from,
        y,
        anchor: right ? 'start' : 'end',
        box: { left: right ? from : from - w, right: right ? from + w : from, top: y - LABEL_H / 2, bottom: y + LABEL_H / 2 },
      };
    };
    const level = (below: boolean): Label => {
      const at = below ? y + gap + LABEL_H / 2 : y - gap - LABEL_H / 2;
      return { key: item.key, x, y: at, anchor: 'middle', box: { left: x - w / 2, right: x + w / 2, top: at - LABEL_H / 2, bottom: at + LABEL_H / 2 } };
    };
    const out = Math.cos(item.angle) >= -0.15;
    const down = Math.sin(item.angle) >= 0;
    const tries = item.depth === 0 ? [level(true), level(false), side(true), side(false)] : [side(out), side(!out), level(down), level(!down)];
    let best: Label | null = null;
    let least = Infinity;
    for (const label of tries) {
      const hits = crowd.hits(label.box);
      if (hits < least) {
        best = label;
        least = hits;
      }
      if (hits === 0) {
        break;
      }
    }
    if (best && (least === 0 || always.has(item.key))) {
      crowd.add(best.box);
      done.push(best);
    }
  }
  return done;
}

export type View = { x: number; y: number; scale: number };
export type Size = { width: number; height: number };

export const SCALE_MIN = 0.04;
export const SCALE_MAX = 2.5;

export function clampScale(scale: number): number {
  return Math.min(SCALE_MAX, Math.max(SCALE_MIN, scale));
}

const PAD_Y = 34;

export function fit(bounds: Box, size: Size, readable = 0): View {
  const side = Math.min(84, size.width * 0.13);
  const width = Math.max(1, bounds.right - bounds.left);
  const height = Math.max(1, bounds.bottom - bounds.top);
  const whole = Math.min(1.15, Math.max(1, size.width - side * 2) / width, Math.max(1, size.height - PAD_Y * 2) / height);
  if (whole < readable) {
    return { x: size.width / 2, y: size.height / 2, scale: readable };
  }
  const scale = clampScale(whole);
  return { x: size.width / 2 - ((bounds.left + bounds.right) / 2) * scale, y: size.height / 2 - ((bounds.top + bounds.bottom) / 2) * scale, scale };
}

export function zoomAt(view: View, factor: number, x: number, y: number): View {
  const scale = clampScale(view.scale * factor);
  const k = scale / view.scale;
  return { scale, x: x - (x - view.x) * k, y: y - (y - view.y) * k };
}

export function keepPlace(view: View, marks: Placed[], items: Placed[]): View {
  const before = marks.find((mark) => items.some((item) => item.key === mark.key));
  const after = items.find((item) => item.key === before?.key);
  if (!before || !after) {
    return view;
  }
  return { ...view, x: view.x + (before.x - after.x) * view.scale, y: view.y + (before.y - after.y) * view.scale };
}

export function spread(plan: Plan, net: Net, id: number): { item: Box; branch: Box } | null {
  const own = plan.items.find((item) => item.key === `c-${id}`);
  if (!own) {
    return null;
  }
  const kids = new Set(shownKids(net, id).map((kid) => `c-${kid}`));
  const item = { left: own.x - own.r, top: own.y - own.r, right: own.x + own.r, bottom: own.y + own.r };
  const branch = { ...item };
  for (const next of plan.items) {
    if (kids.has(next.key)) {
      branch.left = Math.min(branch.left, next.x - next.r);
      branch.top = Math.min(branch.top, next.y - next.r);
      branch.right = Math.max(branch.right, next.x + next.r);
      branch.bottom = Math.max(branch.bottom, next.y + next.r);
    }
  }
  return { item, branch };
}

export function freeArea(size: Size, card: Box | null): Box {
  const all = { left: 0, top: 0, right: size.width, bottom: size.height };
  if (!card) {
    return all;
  }
  return card.top > size.width - card.right + card.left ? { ...all, bottom: card.top } : { ...all, right: card.left };
}

const EDGE = 26;

export function reveal(view: View, boxes: Box[], free: Box): View {
  for (const box of boxes) {
    const at = { left: box.left * view.scale + view.x - EDGE, top: box.top * view.scale + view.y - EDGE, right: box.right * view.scale + view.x + EDGE, bottom: box.bottom * view.scale + view.y + EDGE };
    if (at.right - at.left > free.right - free.left || at.bottom - at.top > free.bottom - free.top) {
      continue;
    }
    const x = Math.max(0, free.left - at.left) - Math.max(0, at.right - free.right);
    const y = Math.max(0, free.top - at.top) - Math.max(0, at.bottom - free.bottom);
    return x === 0 && y === 0 ? view : { ...view, x: view.x + x, y: view.y + y };
  }
  return view;
}

export function nearest(items: Placed[], view: View, x: number, y: number, slack: number): Placed | null {
  let best: Placed | null = null;
  let least = Infinity;
  for (const item of items) {
    const far = Math.hypot(item.x * view.scale + view.x - x, item.y * view.scale + view.y - y) - item.r * view.scale;
    if (far < least) {
      best = item;
      least = far;
    }
  }
  return least <= slack ? best : null;
}
