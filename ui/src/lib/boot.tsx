// What both layouts do once their routes are in place: ask who is signed in, then draw the app and start the prefetcher.

import { type ComponentType, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { Toaster } from '@/components/ui/toast';
import { Tooltip } from '@/components/ui/tooltip';
import { api, ApiError, setUnauthorizedHandler } from './api';
import { Dialogs } from './dialogs';
import { t } from './i18n';
import { startPrefetching } from './prefetch';
import { type LayoutProps, navigate, Router, start } from './router';
import { applyTheme, followDevice, type Me, resetCaches, running, state } from './state';

interface Boot {
  /** The menus and whatever else stands around a page. */
  Layout: ComponentType<LayoutProps>;
  /** What the app draws beside the page: document-wide menus, FinMotion. */
  extras?: ComponentType;
  /** The pages this layout's prefetcher warms, in order. */
  top: (me: Me) => string[];
}

export async function boot({ Layout, extras: Extras, top }: Boot): Promise<void> {
  // Session expired (or never existed): drop the user and let the router's guard
  // send us to /login?next=<where we were>.
  setUnauthorizedHandler(() => {
    if (!state.user) return;
    state.user = null;
    resetCaches();
    navigate(location.pathname + location.search, { replace: true });
  });
  applyTheme();   // theme.ts already set the page's colours; this points the browser's own bar at the same choice
  followDevice();

  const app = document.getElementById('app')!;
  const draw = createRoot(app);
  try {
    await whoIsThere();
  } catch (e) {
    app.replaceChildren();
    draw.render(<NotResponding reason={(e as Error).message} />);
    return;
  }

  // finstatsWelcome() in the browser's console opens the welcome again, to choose afresh or to try it by hand.
  (window as { finstatsWelcome?: () => void }).finstatsWelcome = () => navigate('/welcome?next=' + encodeURIComponent(location.pathname + location.search));
  app.replaceChildren();
  draw.render(
    <>
      <Router Layout={Layout} />
      <Dialogs />
      <Toaster />
      <Tooltip />
      {Extras && <Extras />}
    </>,
  );
  startPrefetching({ top });
  start();
}

async function whoIsThere(): Promise<void> {
  const status = state.status = await api.get('/status', null, { quiet401: true });
  running.set(status.version);
  if (!status.configured) return;
  try {
    state.user = (await api.get('/auth/me', null, { quiet401: true })).user;
  } catch (e) {
    if (!(e instanceof ApiError && e.status === 401)) throw e;
  }
}

function NotResponding({ reason }: { reason: string }) {
  const [busy, setBusy] = useState(false);
  const again = () => { setBusy(true); location.reload(); };
  return (
    <main className="bare">
      <div className="auth-card">
        <h1 className="auth-title">{t('boot.not_responding')}</h1>
        <p className="auth-sub">{reason}</p>
        <Button variant="primary" busy={busy && t('common.trying_again')} onClick={again}>
          <Icon name="refresh" size={14} />
          {t('common.try_again')}
        </Button>
      </div>
    </main>
  );
}
