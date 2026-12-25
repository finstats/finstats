// The FinStats layout: the menu, and every page. main.ts loads this unless this browser chose Simple mode.

import { Motion } from '@/components/motion/motion';
import { ContextMenus } from '@/components/menus';
import { Shell } from '@/components/shell';
import { IconMotion } from '@/components/ui/animated-icon';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { PageHeader } from '@/components/ui/page-header';
import { boot } from '@/lib/boot';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { MOVES } from '@/lib/moves';
import { route } from '@/lib/router';
import { ActivityPage, prefetchActivity } from '@/pages/activity';
import { LoginPage, SetupPage } from '@/pages/auth';
import { ChangelogPage, prefetchChangelog } from '@/pages/changelog';
import { DashboardPage, prefetchDashboard } from '@/pages/dashboard';
import { EventsPage } from '@/pages/events';
import { ForYouPage } from '@/pages/foryou';
import { ItemPage, prefetchItem } from '@/pages/item';
import { LibrariesPage, LibraryPage, LibraryTitlesPage, prefetchLibraries, prefetchLibrary, prefetchLibraryTitles } from '@/pages/libraries';
import { LicensesPage, prefetchLicenses } from '@/pages/licenses';
import { PeoplePage, prefetchPeople } from '@/pages/people';
import { PersonPage, prefetchPerson } from '@/pages/person';
import { PipelinePage, prefetchPipeline } from '@/pages/pipeline';
import { PlaybackPage, prefetchPlayback } from '@/pages/playback';
import { prefetchRecap, RecapPage } from '@/pages/recap';
import { prefetchSecurity, SecurityPage } from '@/pages/security';
import { prefetchServer, ServerPage } from '@/pages/server';
import { SettingsPage } from '@/pages/settings';
import { prefetchTimeline, TimelinePage } from '@/pages/timeline';
import { prefetchTogether, TogetherPage } from '@/pages/together';
import { prefetchUser, prefetchUsers, UserPage, UsersPage } from '@/pages/users';
import { prefetchWatchlist, WatchlistPage } from '@/pages/watchlist';
import { WelcomePage } from '@/pages/welcome';

route('/setup', SetupPage, { bare: true });
route('/login', LoginPage, { bare: true });
route('/welcome', WelcomePage, { bare: true });
// `prefetch` hands the prefetcher the page's own loader, so what it fetches is found again by the page.
route('/', DashboardPage, { prefetch: prefetchDashboard });
route('/recap', RecapPage, { prefetch: prefetchRecap });
route('/activity', ActivityPage, { prefetch: prefetchActivity });
route('/together', TogetherPage, { prefetch: prefetchTogether });
route('/users', UsersPage, { perm: 'see_everyone', prefetch: prefetchUsers });
route('/users/:id', UserPage, { prefetch: prefetchUser });
route('/users/:id/timeline', TimelinePage, { prefetch: prefetchTimeline });
route('/users/:id/watchlist', WatchlistPage, { prefetch: prefetchWatchlist });
// A new draw on every visit: nothing to prefetch.
route('/for-you', ForYouPage);
route('/libraries', LibrariesPage, { prefetch: prefetchLibraries });
route('/libraries/:id', LibraryPage, { prefetch: prefetchLibrary });
route('/libraries/:id/titles', LibraryTitlesPage, { prefetch: prefetchLibraryTitles });
route('/items/:id', ItemPage, { prefetch: prefetchItem });
route('/people', PeoplePage, { prefetch: prefetchPeople });
route('/people/:id', PersonPage, { prefetch: prefetchPerson });
route('/playback', PlaybackPage, { prefetch: prefetchPlayback });
route('/pipeline', PipelinePage, { prefetch: prefetchPipeline });
route('/server', ServerPage, { perm: 'see_server', prefetch: prefetchServer });
route('/server/:section', ServerPage, { perm: 'see_server', prefetch: prefetchServer });
route('/events', EventsPage, { perm: 'see_server' });   // forwards to /server/log
route('/security', SecurityPage, { perm: 'see_network', prefetch: prefetchSecurity });
route('/settings', SettingsPage);   // every signed-in user has at least their own API keys here
route('/settings/:section', SettingsPage);
route('/settings/:section/:task', SettingsPage);   // a task's own schedule: /settings/tasks/backup
route('/changelog', ChangelogPage, { prefetch: prefetchChangelog });
// Anyone signed in may read the licences; the shortcut to them sits in Settings.
route('/licenses', LicensesPage, { prefetch: prefetchLicenses });
route('*', NotFoundPage);

function NotFoundPage() {
  useTitle(t('not_found.page_title'));
  return (
    <>
      <PageHeader title={t('not_found.title')} />
      <EmptyState
        title={t('not_found.nothing_here')}
        action={<Button href="/"><Icon name="home" size={14} />{t('not_found.go_dashboard')}</Button>}
      >
        {t('not_found.removed')}
      </EmptyState>
    </>
  );
}

/** For the whole document: every title, person and library has its menu; every icon in something pressable does its act
 *  once when pointed at or focused; and FinMotion moves every FinUI component, at the pace of the person's Motion choice
 *  and not at all with reduced motion. */
function Extras() {
  return (
    <>
      <ContextMenus />
      <IconMotion />
      <Motion parts={MOVES} />
    </>
  );
}

void boot({
  Layout: Shell,
  extras: Extras,
  top: (me) => [
    '/', `/users/${me.id}`, '/activity', '/together', '/libraries', '/users', '/playback', `/users/${me.id}/timeline`,
    '/changelog', '/server', '/server/log', '/recap', '/pipeline',
  ],
});
