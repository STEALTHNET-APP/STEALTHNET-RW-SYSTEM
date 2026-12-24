import type { Visit } from './address';

const PATH = '/api/public/visits';
const COOKIE = /^_(ga|gid|gat|ym)/;

let frame: HTMLIFrameElement | null = null;
let ready = false;
let queue: Visit[] = [];

function post(visit: Visit): void {
  frame?.contentWindow?.postMessage(visit, window.location.origin);
}

export function sendVisit(visit: Visit): void {
  if (ready) {
    post(visit);
    return;
  }
  queue.push(visit);
  if (frame) {
    return;
  }
  const made = document.createElement('iframe');
  made.src = PATH;
  made.hidden = true;
  made.tabIndex = -1;
  made.title = '';
  made.setAttribute('aria-hidden', 'true');
  made.referrerPolicy = 'no-referrer';
  made.addEventListener('load', () => {
    if (frame === made) {
      ready = true;
      queue.forEach(post);
      queue = [];
    }
  });
  frame = made;
  document.body.append(made);
}

export function stopVisits(): void {
  frame?.remove();
  frame = null;
  ready = false;
  queue = [];
}

export function forgetVisitor(): void {
  try {
    const parts = window.location.hostname.split('.');
    const domains = ['', ...parts.map((_, i) => `; Domain=${parts.slice(i).join('.')}`)];
    for (const pair of document.cookie.split(';')) {
      const name = pair.split('=')[0]?.trim() ?? '';
      if (COOKIE.test(name)) {
        domains.forEach((domain) => {
          document.cookie = `${name}=; Path=/; Max-Age=0${domain}`;
        });
      }
    }
    Object.keys(window.localStorage)
      .filter((name) => COOKIE.test(name))
      .forEach((name) => window.localStorage.removeItem(name));
  } catch {
    return;
  }
}

export function afterLoad(run: () => void): () => void {
  let timer = 0;
  const start = () => {
    timer = window.setTimeout(run, 0);
  };
  if (document.readyState === 'complete') {
    start();
  } else {
    window.addEventListener('load', start, { once: true });
  }
  return () => {
    window.clearTimeout(timer);
    window.removeEventListener('load', start);
  };
}
