import { useCallback, useEffect, useRef, useState } from 'react';
import { useSize } from '../useSize';
import { allFields, pagePath, sentFields, type SiteField } from './fields';
import { siteState } from './look';
import { sitePreviewUrl } from './model';
import type { SiteFieldsState } from './useSiteFields';

const SITE_SANDBOX = 'allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox';

export type SiteFocus = { field?: SiteField; block?: string; n: number };

type Props = {
  version: string;
  device: 'desktop' | 'phone';
  height: number;
  fields: SiteFieldsState | null;
  page: string;
  focus: SiteFocus | null;
  onPick: (id: string) => void;
};

export function SitePreview({ version, device, height, fields, page, focus, onPick }: Props) {
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const { width } = useSize(box);
  const frame = useRef<HTMLIFrameElement>(null);
  const [ready, setReady] = useState(0);
  const pick = useRef(onPick);
  pick.current = onPick;
  const virtual = device === 'desktop' ? 1280 : 390;
  const scale = width > 0 ? Math.min(1, width / virtual) : 0;
  const src = fields ? `${sitePreviewUrl(version)}${pagePath(page)}?edit=1` : sitePreviewUrl(version);

  const send = useCallback((message: Record<string, unknown>) => {
    frame.current?.contentWindow?.postMessage({ type: 'sn-site-fields', ...message }, '*');
  }, []);

  useEffect(() => {
    if (!fields) {
      return;
    }
    const onMessage = (event: MessageEvent) => {
      if (!frame.current || event.source !== frame.current.contentWindow) {
        return;
      }
      const data = event.data as { type?: unknown; id?: unknown } | null;
      if (data?.type === 'sn-site-ready') {
        setReady((n) => n + 1);
      } else if (data?.type === 'sn-site-pick' && typeof data.id === 'string') {
        pick.current(data.id);
      }
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, [fields]);

  const view = fields?.view;
  const draft = fields?.draft;
  const touched = fields?.touched;
  const look = fields?.look;
  const shelf = fields?.shelf;
  useEffect(() => {
    if (ready && view && draft && touched && look) {
      send({ look: siteState(view, look, shelf ?? null), fields: sentFields(allFields(view.blocks), touched, draft, view.images) });
    }
  }, [ready, view, draft, touched, look, shelf, send]);

  useEffect(() => {
    if (ready && focus) {
      send({ focus: focus.field ? { kind: focus.field.kind, key: focus.field.key } : { block: focus.block } });
    }
  }, [ready, focus, send]);

  return (
    <div ref={setBox} className={`lde-frame ${device}`} style={{ height }}>
      {scale > 0 ? (
        <div className="lde-frame-in" style={{ width: Math.floor(virtual * scale), height }}>
          <iframe
            key={src}
            ref={frame}
            src={src}
            sandbox={SITE_SANDBOX}
            referrerPolicy="no-referrer"
            title="Превью своего сайта"
            style={{ width: virtual, height: Math.ceil(height / scale), transform: `scale(${scale})` }}
          />
        </div>
      ) : null}
    </div>
  );
}
