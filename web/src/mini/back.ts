import { earlierSearch } from '../cabinet/buyAsk';

export function backTarget(pathname: string, search = ''): string | null {
  const path = pathname.replace(/\/+$/, '');
  if (path === '/app' || !path.startsWith('/app/')) {
    return null;
  }
  if (path.startsWith('/app/m/')) {
    return new URLSearchParams(search).get('from') === 'profile' ? '/app/profile' : '/app';
  }
  const earlier = path === '/app/plans' ? earlierSearch(search) : null;
  if (earlier !== null) {
    return `${path}${earlier}`;
  }
  const parent = path.slice(0, path.lastIndexOf('/'));
  return parent.length > '/app'.length ? parent : '/app';
}
