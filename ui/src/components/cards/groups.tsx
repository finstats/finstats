// Who watches together, and what.

import type { ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Icon } from '@/components/ui/icon';
import { Avatar, Poster } from '@/components/media';
import { Duration } from '@/components/time';
import { duration, num, pct } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { Groups, TogetherTitle } from '@/lib/types';

interface RankedProps {
  rank: number;
  /** Pictures before the name. */
  thumb: ReactNode;
  name: ReactNode;
  sub: string;
  seconds: number;
}

function Ranked({ rank, thumb, name, sub, seconds }: RankedProps) {
  return (
    <li className="fui-rank-list__row">
      <span className="fui-rank-list__rank mono">{rank}</span>
      {thumb}
      <div className="fui-rank-list__main">
        {name}
        <div className="fui-rank-list__sub">{sub}</div>
      </div>
      <div className="fui-rank-list__nums">
        <Duration seconds={seconds} className="mono fui-rank-list__watch" />
      </div>
    </li>
  );
}

export interface TitlesListProps {
  titles: TogetherTitle[] | null | undefined;
  /** How many at the most. */
  count?: number;
}

/** The titles watched together most. */
export function TitlesList({ titles, count = 5 }: TitlesListProps) {
  return (
    <ol className="fui-rank-list">
      {(titles ?? []).slice(0, count).map((title, i) => (
        <Ranked
          key={title.id}
          rank={i + 1}
          thumb={<Poster id={title.image_item_id} name={title.name} size="sm" />}
          name={<a className="fui-rank-list__name" href={`/items/${title.id}`}>{title.name}</a>}
          sub={t('widgets.groups.evenings', { count: title.sessions })}
          seconds={title.together_s}
        />
      ))}
    </ol>
  );
}

export interface GroupsCardProps {
  groups: Groups | null | undefined;
  title?: string;
  /** Whose company it is about; without, everybody's. */
  forUser?: string | null;
}

/** Who watches together; nothing when nobody has. */
export function GroupsCard({ groups, title = t('terms.watched_together'), forUser }: GroupsCardProps) {
  const totals = groups?.totals;
  if (!totals?.sessions) return null;

  // The person's own share of watch time spent in company, when the answer carries them.
  const share = forUser ? groups?.people?.find((person) => person.user_id === forUser)?.share : null;
  const more = (
    <Button variant="ghost" size="sm" href={forUser ? `/together?user_id=${encodeURIComponent(forUser)}` : '/together'}>
      {t('nav.together')}
      <Icon name="chevronRight" size={14} />
    </Button>
  );

  return (
    <Card title={title} sub={t('widgets.groups.sub')} actions={more}>
      <div className="group-facts">
        <GroupFact value={duration(totals.together_s)} label={t('widgets.groups.time_together')} />
        <GroupFact value={num(totals.sessions)} label={t('widgets.groups.evenings_word', { count: totals.sessions })} />
        {!forUser && <GroupFact value={num(totals.people)} label={t('widgets.groups.people_word')} />}
        {share != null && <GroupFact value={pct(share)} label={t('widgets.groups.share')} />}
      </div>
      <div className="grid-2 group-lists">
        <div>
          <h3 className="group-head">{forUser ? t('widgets.groups.most_often_with') : t('widgets.groups.groups')}</h3>
          <Companions groups={groups!} forUser={forUser} />
        </div>
        <div>
          <h3 className="group-head">{t('widgets.groups.titles')}</h3>
          <TitlesList titles={groups!.titles} />
        </div>
      </div>
    </Card>
  );
}

function GroupFact({ value, label }: { value: string; label: string }) {
  return (
    <div>
      <span className="group-num">{value}</span>
      <span className="group-label">{label}</span>
    </div>
  );
}

function Companions({ groups, forUser }: { groups: Groups; forUser?: string | null }) {
  return (
    <ol className="fui-rank-list">
      {(groups.companions ?? []).slice(0, 5).map(({ members, sessions, together_s }, i) => {
        const others = members.filter((member) => member.user_id !== forUser);
        const names = others.map((member) => member.user_name).join(forUser ? ', ' : ' + ');
        return (
          <Ranked
            key={members.map((member) => member.user_id).join()}
            rank={i + 1}
            thumb={(
              <span className="faces">
                {others.map((member) => (
                  <Avatar key={member.user_id} id={member.user_id} name={member.user_name} size={22} hasImage={member.has_image} />
                ))}
              </span>
            )}
            name={<span className="fui-rank-list__name">{names}</span>}
            sub={t('widgets.groups.sessions', { count: sessions })}
            seconds={together_s}
          />
        );
      })}
    </ol>
  );
}
