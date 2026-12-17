// Settings → Unlinked media: titles plays point at that the library does not have under that name, almost always from an
// import (a Plex history calls a film what Plex called it, a guide moves an episode into the specials), each with where
// it most likely is, and Locate to say where it is. The choice moves the plays (`POST /library/locate`) and is kept, so
// the same history imported again attaches by itself.

import type { ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Icon } from '@/components/ui/icon';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { openDialog } from '@/lib/dialogs';
import { episodeCode, TRACKERS } from '@/lib/format';
import { lang, t, tNode } from '@/lib/i18n';
import { can } from '@/lib/state';
import { type SettingsSection, useArrival } from './common';
import { LocateDialog, type MissingTitle, titleWords } from './locate';

function UnlinkedSection() {
  const missing = useData<{ missing: MissingTitle[] }>((signal) => api.get('/library/missing', null, { signal }));
  useArrival(missing.data !== undefined);

  return (
    <Card id="unlinked" title={t('settings.sections.unlinked.label')} sub={t('settings.unlinked.card_sub')}>
      <DataView view={missing}>
        {({ missing: titles }) =>
          titles.length ? <MissingTitles titles={titles} onLocated={missing.reload} /> : <AllLinked />
        }
      </DataView>
    </Card>
  );
}

const AllLinked = () => (
  <p className="locate-done">
    <Icon name="check" size={14} />
    {t('settings.unlinked.empty')}
  </p>
);

/** The films, then the episodes under their shows. */
function MissingTitles({ titles, onLocated }: { titles: MissingTitle[]; onLocated: () => void }) {
  const films = titles.filter((title) => title.item_type !== 'Episode');
  const shows = new Map<string, MissingTitle[]>();
  for (const title of titles) {
    if (title.item_type !== 'Episode') continue;
    const show = title.series_name || t('settings.missing.unknown_show');
    shows.set(show, [...(shows.get(show) ?? []), title]);
  }
  const row = (title: MissingTitle, name: string) => (
    <MissingRow key={title.id} title={title} name={name} onLocated={onLocated} />
  );

  return (
    <>
      <p className="fui-field__help">{t('settings.missing.intro', { count: titles.length })}</p>
      {films.length > 0 && <ul className="locate-list">{films.map((film) => row(film, film.name))}</ul>}
      {[...shows].map(([show, episodes]) => (
        <div key={show} className="locate-show">
          <h3 className="section-label">{show}</h3>
          <ul className="locate-list">
            {episodes.map((one) =>
              row(one, [episodeCode(one.season, one.episode), one.name].filter(Boolean).join(' · ')),
            )}
          </ul>
        </div>
      ))}
    </>
  );
}

function MissingRow({ title, name, onLocated }: { title: MissingTitle; name: string; onLocated: () => void }) {
  const { id, plays, sources = [], suggestions } = title;
  const likely = suggestions?.[0];
  const locate = () => openDialog((dialog) => <LocateDialog {...dialog} title={title} onLocated={onLocated} />);

  return (
    <li className="locate-row" data-missing={id}>
      <span className="locate-what">
        <span className="locate-name">{name}</span>
        <span className="locate-meta">
          {t('terms.play', { count: plays })}
          {sources.length > 0 && ` · ${t('settings.missing.from', { sources: trackers(sources) })}`}
          {' · '}
          {probably(likely && titleWords(likely))}
        </span>
      </span>
      <Button size="sm" className="locate-btn" onClick={locate}>
        <Icon name="search" size={13} />
        {t('settings.missing.locate')}
      </Button>
    </li>
  );
}

const probably = (title: string | undefined): ReactNode =>
  title ? tNode('settings.missing.probably', { title: <strong>{title}</strong> }) : t('settings.missing.nothing_like');

/** "Jellystat and Tautulli". */
const trackers = (sources: string[]) =>
  new Intl.ListFormat(lang(), { type: 'conjunction' }).format(sources.map((source) => TRACKERS[source] ?? source));

export const unlinked: SettingsSection = {
  key: 'unlinked',
  label: t('settings.sections.unlinked.label'),
  sub: t('settings.sections.unlinked.sub'),
  group: t('settings.groups.data'),
  icon: 'unlink',
  visible: () => can('manage') && can('see_everyone'),
  entries: [{ id: 'unlinked', label: t('settings.unlinked.entry'), hint: t('settings.unlinked.entry_hint') }],
  Section: UnlinkedSection,
};
