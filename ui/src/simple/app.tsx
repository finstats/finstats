// Simple mode: FinStats laid out the way a classic Plex stats server is, for people who come from one. main.ts loads this
// for a browser that chose it (Settings → Appearance), and nothing of the FinStats layout: no menu, no FinMotion, and
// none of the pages this layout leaves out (Recap, Together, Pipeline, Security, Server and the rest are no page here).
// Pages it shares with the other layout (signing in, Settings, licences), and its patch notes, are fetched when opened.

import { lazy, Suspense, useState } from 'react';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { PageHeader } from '@/components/ui/page-header';
import { boot } from '@/lib/boot';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { importOrReload } from '@/lib/reload-once';
import { type Page, route } from '@/lib/router';
import type { Me } from '@/lib/state';
import { GraphsPage, prefetchGraphs } from './pages/graphs';
import { HistoryPage } from './pages/history';
import { HomePage, prefetchHome } from './pages/home';
import { ItemPage, prefetchItem } from './pages/item';
import { LibrariesPage, LibraryPage, prefetchLibraries, prefetchLibrary } from './pages/libraries';
import { prefetchUser, prefetchUsers, UserPage, UsersPage } from './pages/users';
import { SimpleShell } from './shell';

/** A page fetched when it is first opened, with nothing shown meanwhile. One that cannot be had, even after the page was
 *  read again, fails as a page that cannot be drawn does, where the router says so; opened again, it is asked for again. */
function later(load: () => Promise<Page>): Page {
  const fetched = () => lazy(async () => {
    try { return { default: await importOrReload(load) }; } catch (e) { Fetched = fetched(); throw e; }
  });
  let Fetched = fetched();

  return function Later(props) {
    const [Shown] = useState(() => Fetched);
    return <Suspense fallback={null}><Shown {...props} /></Suspense>;
  };
}

const settings = later(() => import('@/pages/settings').then((m) => m.SettingsPage));

route('/setup', later(() => import('@/pages/auth').then((m) => m.SetupPage)), { bare: true });
route('/login', later(() => import('@/pages/auth').then((m) => m.LoginPage)), { bare: true });
route('/welcome', later(() => import('@/pages/welcome').then((m) => m.WelcomePage)), { bare: true });
route('/', HomePage, { prefetch: prefetchHome });
route('/history', HistoryPage);
route('/libraries', LibrariesPage, { prefetch: prefetchLibraries });
route('/libraries/:id', LibraryPage, { prefetch: prefetchLibrary });
route('/users', UsersPage, { perm: 'see_everyone', prefetch: prefetchUsers });
route('/users/:id', UserPage, { prefetch: prefetchUser });
route('/items/:id', ItemPage, { prefetch: prefetchItem });
route('/graphs', GraphsPage, { prefetch: prefetchGraphs });
route('/settings', settings);
route('/settings/:section', settings);
route('/settings/:section/:task', settings);
route('/changelog', later(() => import('./pages/changelog').then((m) => m.ChangelogPage)));
route('/licenses', later(() => import('@/pages/licenses').then((m) => m.LicensesPage)));
route('*', NotFoundPage);

function NotFoundPage() {
  useTitle(t('not_found.page_title'));
  return (
    <>
      <PageHeader title={t('not_found.title')} />
      <EmptyState
        title={t('not_found.nothing_here')}
        action={<Button href="/"><Icon name="home" size={14} />{t('not_found.go_home')}</Button>}
      >
        {t('not_found.simple')}
      </EmptyState>
    </>
  );
}

/** The pages the prefetcher warms, in order. */
function top(me: Me): string[] {
  const everyone = me.is_admin || me.permissions?.see_everyone;
  return ['/', '/libraries', '/history', '/graphs', `/users/${me.id}`, ...(everyone ? ['/users'] : [])];
}

void boot({ Layout: SimpleShell, top });
