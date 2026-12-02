const BODY = /^[0-9ABCDEFGHJKMNPQRSTVWXYZ]{20}$/;

export function accessCode(raw: string): string | null {
  const flat = raw.replace(/[\s-]/g, '').toUpperCase();
  if (!flat.startsWith('SN')) {
    return null;
  }
  const body = flat.slice(2);
  if (!BODY.test(body)) {
    return null;
  }
  return ['SN', body.slice(0, 4), body.slice(4, 8), body.slice(8, 12), body.slice(12, 16), body.slice(16)].join('-');
}
