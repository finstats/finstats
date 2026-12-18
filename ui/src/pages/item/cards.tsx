// The cards of a title's page that say one thing each. One with nothing to say is not there.

import { Card } from '@/components/ui/card';
import { PlainTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Fact, Facts } from '@/components/ui/facts';
import { Icon } from '@/components/ui/icon';
import { Poster } from '@/components/media';
import { Nothing } from '@/components/nothing';
import { UserCell, type Watcher, WatchersTable } from '@/components/people';
import { RelTime } from '@/components/time';
import { Agenda } from '@/components/upcoming';
import { bitrate, bytes } from '@/lib/format';
import { t } from '@/lib/i18n';
import { can } from '@/lib/state';
import type { Credit, Item, MarkedPlayed } from './item';

/** Directors first, then the cast as billed. Each opens that person's page. */
export function CastCard({ people }: { people: Credit[] | null | undefined }) {
  const credited = (people ?? []).filter((person) => person.id && person.name);
  if (!credited.length) return null;
  return (
    <Card title={t('pages.item.cast')}>
      <ul className="cast-row">
        {credited.map((person) => (
          <li key={`${person.id}:${person.kind}`}>
            <a className="cast-person" href={`/people/${person.id}`}>
              <Poster id={person.has_image ? person.id : null} name={person.name} width={160} className="cast-photo" ring />
              <span className="cast-name">{person.name}</span>
              <span className="cast-role">
                {person.kind === 'Director' ? t('credit.director') : person.role || t('credit.actor')}
              </span>
            </a>
          </li>
        ))}
      </ul>
    </Card>
  );
}

/** What Sonarr or Radarr expect of it next. */
export function ComingCard({ item: { type, upcoming } }: { item: Item }) {
  if (!upcoming?.length) return null;
  return (
    <Card
      className="card-agenda"
      title={type === 'Series' ? t('pages.item.next_episodes') : t('pages.item.coming_releases')}
      sub={t('pages.item.from_arr')}
    >
      <Agenda entries={upcoming} />
    </Card>
  );
}

export function WatchedByCard({ watchers }: { watchers: Watcher[] | null | undefined }) {
  return (
    <Card flush title={t('pages.item.watched_by')}>
      {watchers?.length ? <WatchersTable watchers={watchers} /> : <EmptyState title={t('pages.item.nobody_played')} />}
    </Card>
  );
}

/** Jellyfin's own flags: they cover people who watched it before FinStats was there. */
export function MarkedPlayedCard({ people }: { people: MarkedPlayed[] | null | undefined }) {
  if (!people?.length) return null;
  return (
    <Card flush title={t('pages.item.marked_played')} sub={t('pages.item.marked_played_sub')}>
      <PlainTable
        rows={people}
        rowKey={(person) => person.user_id}
        columns={[
          {
            key: 'user',
            header: t('plays_table.user'),
            cell: (person) => <UserCell id={person.user_id} name={person.user_name || t('pages.item.unknown_user')} />,
          },
          {
            key: 'last',
            header: t('pages.item.last_played'),
            cell: (person) => (person.last_played_at ? <RelTime at={person.last_played_at} /> : <Nothing />),
          },
          {
            key: 'favourite',
            header: <span className="sr-only">{t('pages.item.favourite')}</span>,
            cell: (person) => person.is_favorite && <Favourite />,
          },
        ]}
      />
    </Card>
  );
}

const Favourite = () => (
  <span className="fui-badge--status fav">
    <Icon name="heart" size={13} />
    {t('pages.item.favourite')}
  </span>
);

export function FileCard({ item }: { item: Item }) {
  const { container, size_bytes, bitrate: rate, bit_depth, framerate } = item;
  const path = can('see_server') && item.path;
  if (!container && !size_bytes && !rate && !bit_depth && !framerate && !path) return null;
  return (
    <Card title={t('pages.item.file')}>
      <Facts>
        {container && <Fact mono label={t('pages.item.container')}>{container}</Fact>}
        {!!size_bytes && <Fact mono label={t('pages.item.size')}>{bytes(size_bytes)}</Fact>}
        {!!rate && <Fact mono label={t('pages.item.bitrate')}>{bitrate(rate)}</Fact>}
        {!!bit_depth && <Fact mono label={t('pages.item.bit_depth')}>{t('pages.item.bits', { bits: bit_depth })}</Fact>}
        {!!framerate && (
          <Fact mono label={t('pages.item.frame_rate')}>
            {t('pages.item.fps', { fps: Math.round(Number(framerate) * 1000) / 1000 })}
          </Fact>
        )}
        {path && <Fact wide label={t('pages.item.path')}><span className="mono path">{path}</span></Fact>}
      </Facts>
    </Card>
  );
}
