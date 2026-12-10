import { useMemo } from 'react';
import { encode } from 'uqr';

const WIDE_QR = 77;
const QR_BYTES = 2953;

export function qrFits(text: string): boolean {
  return new TextEncoder().encode(text).length <= QR_BYTES;
}

export function QrCode({ url, label }: { url: string; label: string }) {
  const code = useMemo(() => encode(url, { border: 2 }), [url]);
  const path = useMemo(() => {
    const parts: string[] = [];
    code.data.forEach((row, y) => {
      row.forEach((dark, x) => {
        if (dark) {
          parts.push(`M${x} ${y}h1v1h-1z`);
        }
      });
    });
    return parts.join('');
  }, [code]);
  const side = code.size > WIDE_QR ? 320 : 240;
  return (
    <svg viewBox={`0 0 ${code.size} ${code.size}`} width={side} height={side} role="img" aria-label={label} className="qr">
      <rect width={code.size} height={code.size} fill="#ffffff" />
      <path d={path} fill="#000000" shapeRendering="crispEdges" />
    </svg>
  );
}
