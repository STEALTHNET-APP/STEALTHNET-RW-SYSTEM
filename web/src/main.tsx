import '@fontsource-variable/onest';
import './styles/tokens.css';
import './styles/base.css';
import { lazy, StrictMode, Suspense, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { BrowserRouter, Route, Routes, useLocation } from 'react-router';
import { servedAdmin } from './lib/adminPage';
import { reloadOnStaleChunks } from './lib/chunks';
import { guessLang, useApplied } from './lib/i18n';
import { captureReferral } from './lib/referral';
import { useSiteData } from './lib/site';
import { servedApp, telegramEntry } from './lib/telegramEntry';
import type { Site } from './lib/types';
import { captureUtm } from './lib/utm';
import { readCookie, UTM_COOKIE } from './lib/siteCookies';
import { cleanReferrer, cleanTags } from './lib/visits/address';
import { VISITS } from './lib/visits/consent';
import { rememberedLaunch } from './mini/bridge';

const AdminApp = lazy(() => import('./admin/AdminApp').then((m) => ({ default: m.AdminApp })));
const PageMissing = lazy(() => import('./site/Soon').then((m) => ({ default: m.PageMissing })));
const PageFailed = lazy(() => import('./site/Soon').then((m) => ({ default: m.PageFailed })));
const CabinetApp = lazy(() => import('./cabinet/CabinetApp').then((m) => ({ default: m.CabinetApp })));
const MiniApp = lazy(() => import('./mini/MiniApp').then((m) => ({ default: m.MiniApp })));
const CabinetPreview = lazy(() => import('./cabinet/preview/CabinetPreview').then((m) => ({ default: m.CabinetPreview })));
const MiniPreview = lazy(() => import('./mini/MiniPreview').then((m) => ({ default: m.MiniPreview })));
const ThemePreview = lazy(() => import('./admin/themes/ScreenPreview').then((m) => ({ default: m.ScreenPreview })));
const Landing = lazy(() => import('./site/Landing').then((m) => ({ default: m.Landing })));
const LandingPreview = lazy(() => import('./site/Landing').then((m) => ({ default: m.LandingPreview })));
const Visits = lazy(() => import('./lib/visits/Visits').then((m) => ({ default: m.Visits })));
const PayPage = lazy(() => import('./pay/PayPage').then((m) => ({ default: m.PayPage })));
const VerifyPage = lazy(() => import('./verify/VerifyPage').then((m) => ({ default: m.VerifyPage })));
const OpenPage = lazy(() => import('./open/OpenPage').then((m) => ({ default: m.OpenPage })));
const BuyPage = lazy(() => import('./buy/BuyPage').then((m) => ({ default: m.BuyPage })));
const OrderPage = lazy(() => import('./buy/BuyPage').then((m) => ({ default: m.OrderPage })));
const ResendPage = lazy(() => import('./buy/BuyPage').then((m) => ({ default: m.ResendPage })));
const EnterPage = lazy(() => import('./buy/BuyPage').then((m) => ({ default: m.EnterPage })));
const DocumentPage = lazy(() => import('./site/DocumentPage').then((m) => ({ default: m.DocumentPage })));
const DocumentPreview = lazy(() => import('./site/DocumentPage').then((m) => ({ default: m.DocumentPreview })));

function Blank() {
  return <div style={{ minHeight: '100vh', background: 'var(--bg)' }} aria-busy="true" />;
}

function SitePage({ other }: { other?: ReactNode }) {
  const { site, failed, loading, retry } = useSiteData();
  const { pathname } = useLocation();
  const path = pathname.length > 1 ? pathname.replace(/\/+$/, '') : pathname;
  const doc = site?.documents?.find((d) => d.page && d.url === path);
  if (site && doc) {
    return <DocumentPage key={doc.url} site={site} path={doc.url} />;
  }
  if (other && (site || failed)) {
    return other;
  }
  return <SiteNote site={site} failed={failed} loading={loading} onRetry={retry} />;
}

function SiteNote({ site, failed, loading, onRetry }: { site: Site | null; failed: boolean; loading: boolean; onRetry: () => void }) {
  const ready = useApplied(site ? guessLang(site) : null);
  if (!site || !ready) {
    return <Blank />;
  }
  return failed ? <PageFailed site={site} busy={loading} onRetry={onRetry} /> : <PageMissing site={site} />;
}

const CABINET_PREVIEW_PATH = '/admin/cabinet-preview';
const THEME_PREVIEW_PATH = '/admin/theme-preview';

const ADMIN = servedAdmin(document, import.meta.env.DEV);

const ENTRY = VISITS
  ? {
      tags: cleanTags(window.location.search, readCookie(UTM_COOKIE)),
      referrer: cleanReferrer(document.referrer, window.location),
    }
  : null;

function App() {
  if (ADMIN && window.location.pathname === CABINET_PREVIEW_PATH) {
    return (
      <Suspense fallback={<Blank />}>
        <CabinetPreview />
      </Suspense>
    );
  }
  if (ADMIN && window.location.pathname === THEME_PREVIEW_PATH) {
    return (
      <Suspense fallback={<Blank />}>
        <ThemePreview />
      </Suspense>
    );
  }
  return (
    <BrowserRouter>
      {VISITS && ENTRY ? (
        <Suspense fallback={null}>
          <Visits config={VISITS} entry={ENTRY} />
        </Suspense>
      ) : null}
      <Suspense fallback={<Blank />}>
        <Routes>
          {ADMIN ? (
            <>
              <Route path="/admin/landing-preview" element={<LandingPreview />} />
              <Route path="/admin/document-preview" element={<DocumentPreview />} />
              <Route path="/admin/mini-preview" element={<MiniPreview />} />
              <Route path="/admin/*" element={<AdminApp />} />
            </>
          ) : null}
          <Route path="/cabinet/*" element={<CabinetApp />} />
          <Route path="/app/*" element={<MiniApp />} />
          <Route path="/pay/:id" element={<PayPage />} />
          <Route path="/verify/:token" element={<VerifyPage />} />
          <Route path="/open-app" element={<OpenPage />} />
          <Route path="/buy" element={<SitePage other={<BuyPage />} />} />
          <Route path="/buy/order/:id" element={<OrderPage />} />
          <Route path="/buy/resend" element={<ResendPage />} />
          <Route path="/buy/enter" element={<EnterPage />} />
          <Route path="/" element={<Landing />} />
          <Route path="*" element={<SitePage />} />
        </Routes>
      </Suspense>
    </BrowserRouter>
  );
}

reloadOnStaleChunks();
captureReferral();
captureUtm();

const root = document.getElementById('root');
const app = telegramEntry(window.location, servedApp(document), rememberedLaunch(window));
if (app) {
  window.location.replace(app);
} else if (root) {
  document.querySelectorAll('.sn-static').forEach((node) => node.remove());
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
