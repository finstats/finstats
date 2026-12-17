// Titles and people as every page shows them: their picture at the address FinStats serves it, their name as a link,
// and what a right-click on them is told (components/menus.tsx reads it from the link itself).

import type { ReactNode } from 'react';
import { Avatar as FinAvatar, type AvatarProps as FinAvatarProps } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { Skeleton, SkeletonLine } from '@/components/ui/skeleton';
import { Poster as FinPoster, type PosterProps as FinPosterProps } from '@/components/ui/poster';
import { imgItem, imgUser } from '@/lib/api';
import { episodeCode } from '@/lib/format';
import { t } from '@/lib/i18n';
import { state } from '@/lib/state';
import type { Play } from '@/lib/types';

export interface PosterProps extends Omit<FinPosterProps, 'src' | 'name' | 'id'> {
  /** The title's; without one, its initials. */
  id: string | null | undefined;
  name: string | null | undefined;
  /** The width of the picture asked for, in px: twice what it is drawn at. */
  width?: number;
  /** Which of its pictures: `primary`, `backdrop`, `thumb`. */
  kind?: string;
}

/** A title's poster. */
export function Poster({ id, name, width = 120, kind = 'primary', ...props }: PosterProps) {
  return <FinPoster {...props} src={id ? imgItem(id, width, kind) : null} name={name ?? ''} />;
}

export interface AvatarProps extends Omit<FinAvatarProps, 'src' | 'name' | 'id'> {
  id: string | null | undefined;
  name: string | null | undefined;
  /** `false` when Jellyfin has no picture of them, so none is asked for. */
  hasImage?: boolean | null;
}

/** A person's picture. */
export function Avatar({ id, name, size = 28, hasImage, ...props }: AvatarProps) {
  const src = id && hasImage !== false ? imgUser(id, size * 2 > 96 ? 192 : 96) : null;
  return <FinAvatar {...props} src={src} name={name ?? ''} size={size} />;
}

export interface PersonHeaderProps {
  /** Who it is. Without a name the header waits for one, in the same shape. */
  person: { id: string; name?: string | null; has_image?: boolean | null };
  /** The line under the name. */
  sub?: ReactNode;
  action?: ReactNode;
}

/** The header of a person's pages: profile, timeline, watchlist. */
export function PersonHeader({ person, sub, action }: PersonHeaderProps) {
  // One's own name is known before any answer, so it is never waited for.
  const { name, has_image } = !person.name && state.user?.id === person.id ? state.user : person;
  return (
    <header className="fui-page-header entity-header">
      {name
        ? <Avatar id={person.id} name={name} size={56} hasImage={has_image} />
        : <Skeleton className="entity-header__avatar" />}
      <div>
        <h1 className="fui-page-header__title">{name || <SkeletonLine width="180px" height={22} />}</h1>
        {action}
        <p className="fui-page-header__sub">{sub || <SkeletonLine width="220px" height={10} />}</p>
      </div>
    </header>
  );
}

/** To spread on a link to a title: tells the context menu what kind of title it opens. Nothing when that is not known. */
export const typed = (type: string | null | undefined) => (type ? { 'data-type': type } : {});

/** A title as a watchlist knows it, whether the library has it or not. */
export interface AbsentTitle {
  kind?: string | null;
  title?: string | null;
  tmdb_id?: string | number | null;
  tvdb_id?: string | number | null;
  year?: string | number | null;
}

/** To spread on the card of a title the library does not have yet (Coming up): there is no link for the context menu to
 *  read, so the card names the title itself. */
export function notHere({ kind, title, tmdb_id, tvdb_id, year }: AbsentTitle) {
  const given = (value: string | number | null | undefined) => (value == null || value === '' ? undefined : String(value));
  return {
    'data-not-here': '1',
    'data-kind': given(kind),
    'data-name': given(title),
    'data-tmdb': given(tmdb_id),
    'data-tvdb': given(tvdb_id),
    'data-year': given(year),
  };
}

type Titled = Pick<Play, 'item_name'> & Partial<Play>;

export interface PlayTitleProps {
  play: Titled;
  /** `false` where the title should not be a link. One that left the library never is. */
  link?: boolean;
}

/** What was played: a film's name, or a show's with the episode under it. */
export function PlayTitle({ play, link = true }: PlayTitleProps) {
  const links = link && play.item_exists !== false;
  const name = <TitleLink id={links ? play.item_id : null} type={play.item_type} name={play.item_name || t('common.unknown_item')} />;
  if (!play.series_name) return <div className="play-title"><div className="play-title-main">{name}</div></div>;

  const code = episodeCode(play.season_number, play.episode_number);
  return (
    <div className="play-title">
      <div className="play-title-main">
        <TitleLink id={links ? play.series_id : null} type="Series" name={play.series_name} />
      </div>
      <div className="play-title-sub">
        {code && <><span className="mono">{code}</span> · </>}
        {name}
      </div>
    </div>
  );
}

/** A title's name, and the way to its page when it has an id. */
function TitleLink({ id, type, name }: { id: string | null | undefined; type: string | null | undefined; name: string }) {
  return id ? <a href={`/items/${id}`} {...typed(type)}>{name}</a> : <span>{name}</span>;
}

export interface OpenInJellyfinProps {
  /** The title's own page there; nothing is drawn without one (a title Jellyfin no longer has). */
  link: string | null | undefined;
  /** The icon alone, for a row of a list, named for screen readers and on hover. */
  compact?: boolean;
}

export function OpenInJellyfin({ link, compact }: OpenInJellyfinProps) {
  if (!link) return null;
  const words = t('common.open_in_jellyfin');
  const there = { href: link, target: '_blank', rel: 'noopener noreferrer', className: 'open-in-jellyfin' };
  if (compact) {
    return (
      <Button variant="icon" {...there} aria-label={words} title={words}>
        <Icon name="external" size={15} />
      </Button>
    );
  }
  return (
    <Button variant="primary" {...there}>
      <Icon name="play" size={14} />
      {words}
    </Button>
  );
}
