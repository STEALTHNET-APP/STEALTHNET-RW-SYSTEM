import { useMemo } from 'react';
import { encode } from 'uqr';
import { qrPath, type QrEcc } from './qrFiles';

export function QrCode({ text, size, label, ecc }: { text: string; size: number; label: string; ecc?: QrEcc }) {
  const code = useMemo(() => encode(text, ecc ? { border: 2, ecc } : { border: 2 }), [text, ecc]);
  const path = useMemo(() => qrPath(code), [code]);
  return (
    <svg viewBox={`0 0 ${code.size} ${code.size}`} width={size} height={size} role="img" aria-label={label} className="qr">
      <rect width={code.size} height={code.size} fill="#ffffff" />
      <path d={path} fill="#000000" shapeRendering="crispEdges" />
    </svg>
  );
}
