// The head of a title's page: its artwork, its name and what it is.

import { Fragment, type MouseEvent, useState } from 'react';
import { Chip, ChipSet } from '@/components/ui/chip';
import { Icon } from '@/components/ui/icon';
import { OpenInJellyfin, Poster, typed } from '@/components/media';
import { RelTime } from '@/components/time';
import { watchable, WatchToggle } from '@/components/watchlist';
import { cn } from '@/finui/cn';
import { imgItem } from '@/lib/api';
import { dateTime, duration, episodeCode, languageName, oneDecimal, safeHttps } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';
import { firstOf, isPartial, type Item, type Language, type Languages, languagesOf, needsCard } from './item';

export function Hero({ item }: { item: Item }) {
  return (
    <div className={cn('item-hero', item.has_backdrop && 'has-backdrop')}>
      {item.has_backdrop && <Backdrop id={item.id} />}
      <Artwork item={item} />
      <div className="item-hero-text">
        <SeriesLink item={item} />
        <h1 className="fui-page-header__title">{item.name}</h1>
        <Facts item={item} />
        {!!item.genres?.length && <p className="item-genres">{item.genres.join(' · ')}</p>}
        {!!item.studios?.length && <p className="item-studios">{item.studios.slice(0, 4).join(' · ')}</p>}
        <LanguageLines item={item} />
        <ExternalLinks links={item.external} />
        <Actions item={item} />
        {item.overview && <p className="item-overview">{item.overview}</p>}
        <InLibrary item={item} />
      </div>
    </div>
  );
}

function Backdrop({ id }: { id: string }) {
  const [missing, setMissing] = useState(false);
  if (missing) return null;
  return (
    <div className="item-backdrop" aria-hidden="true">
      <img src={imgItem(id, 1280, 'backdrop')} alt="" decoding="async" onError={() => setMissing(true)} />
    </div>
  );
}

/** An episode shows its own still, which is 16:9; without one it borrows the show's poster. */
function Artwork({ item: { id, name, type, series_id, has_image } }: { item: Item }) {
  const isEpisode = type === 'Episode';
  if (isEpisode && has_image) return <Poster id={id} name={name} width={480} size="lg" still />;
  return <Poster id={(isEpisode && series_id) || id} name={name} width={300} size="lg" />;
}

function SeriesLink({ item: { series_id, series_name, season_number, episode_number } }: { item: Item }) {
  if (!series_id || !series_name) return null;
  const code = episodeCode(season_number, episode_number);
  return (
    <a className="item-series" href={`/items/${series_id}`} {...typed('Series')}>
      {series_name}
      {code && <span className="mono">{` · ${code}`}</span>}
    </a>
  );
}

const TYPES = ['Movie', 'Series', 'Episode', 'Season', 'Audio', 'MusicAlbum'];

function Facts({ item }: { item: Item }) {
  const { type, year, official_rating, community_rating, runtime_s, video, audio, removed } = item;
  return (
    <ChipSet>
      <Chip>{TYPES.includes(type) ? t(`item_type.${type}`) : type}</Chip>
      {!!year && <Chip>{year}</Chip>}
      {official_rating && <Chip>{official_rating}</Chip>}
      {!!community_rating && (
        <Chip title={t('pages.item.community_rating')}>
          {`★ ${oneDecimal.format(Number(community_rating))}`}
        </Chip>
      )}
      {!!runtime_s && <Chip title={t('pages.item.runtime')}>{duration(runtime_s)}</Chip>}
      {video && <Chip mono>{video}</Chip>}
      {audio && <Chip mono>{audio}</Chip>}
      {removed && <Chip>{t('pages.item.not_in_library')}</Chip>}
    </ChipSet>
  );
}

function ExternalLinks({ links }: { links: Item['external'] }) {
  const safe = (links ?? []).flatMap(({ label, url }) => {
    const href = safeHttps(url);
    return label && href ? [{ label, href }] : [];
  });
  if (!safe.length) return null;
  return (
    <ChipSet>
      {safe.map(({ label, href }) => (
        <a key={href} className="fui-chip chip-link" href={href} target="_blank" rel="noopener noreferrer">
          {label}
          <Icon name="external" size={11} />
          <span className="sr-only">{` ${t('pages.item.new_tab')}`}</span>
        </a>
      ))}
    </ChipSet>
  );
}

/** Open it in Jellyfin, and put it on the watchlist. A list holds films and shows, so for an episode or a season it is the
 *  show that goes on it. */
function Actions({ item: { id, type, series_id, jellyfin_link } }: { item: Item }) {
  const ofShow = (type === 'Episode' || type === 'Season') && !!series_id;
  const listed = watchable(type) ? id : ofShow && series_id;
  if (!jellyfin_link && !listed) return null;
  return (
    <p className="item-open">
      <OpenInJellyfin link={jellyfin_link} />
      {listed && <WatchToggle title={{ item_id: listed }} ofShow={ofShow} />}
    </p>
  );
}

function InLibrary({ item: { library_id, library_name, date_created } }: { item: Item }) {
  if (!library_id) return null;
  const library = <a href={`/libraries/${library_id}`}>{library_name || t('pages.item.library_fallback')}</a>;
  if (!date_created) return <p className="item-lib">{tNode('pages.item.in_library', { library })}</p>;
  const when = <span title={dateTime(date_created)}><RelTime at={date_created} className="" /></span>;
  return <p className="item-lib">{tNode('pages.item.in_library_added', { library, when })}</p>;
}

// ---------------------------------------------------------------- languages

function LanguageLines({ item }: { item: Item }) {
  const languages = languagesOf(item);
  const original = item.original_language ? [{ code: item.original_language, episodes: languages.total }] : [];
  if (!original.length && !languages.audio.length && !languages.subtitles.length) return null;
  return (
    <div className="item-langs-box">
      <LanguageLine of={languages} label={t('pages.item.original_language')} list={original} />
      <LanguageLine of={languages} label={t('pages.item.audio')} list={languages.audio} />
      <LanguageLine of={languages} label={t('pages.item.subtitles')} list={languages.subtitles} />
    </div>
  );
}

function LanguageLine({ of, label, list }: { of: Languages; label: string; list: Language[] }) {
  if (!list.length) return null;
  const shown = firstOf(list), rest = list.length - shown.length;
  const unevenly = needsCard(of) && list.some((language) => isPartial(of, language));
  return (
    <p className="item-langs">
      <span className="item-langs-label">{label}</span>
      <span className="item-langs-names">
        {shown.map((language, i) => (
          <Fragment key={language.code}>
            {i > 0 && ' · '}
            <LanguageName of={of} language={language} />
          </Fragment>
        ))}
      </span>
      {rest > 0 && <JumpToLanguages>{t('pages.item.n_more', { count: rest })}</JumpToLanguages>}
      {!rest && unevenly && <JumpToLanguages>{t('pages.item.by_episode')}</JumpToLanguages>}
    </p>
  );
}

function LanguageName({ of, language }: { of: Languages; language: Language }) {
  const name = languageName(language.code);
  if (!isPartial(of, language)) return name;
  return (
    <span className="lang-partial" title={t('pages.item.of_episodes', { seen: language.episodes, count: of.total })}>
      {name}
    </span>
  );
}

function JumpToLanguages({ children }: { children: string }) {
  return <a className="item-langs-more" href="#languages" onClick={jump}>{children}</a>;
}

/** Scrolls to the card the link names and moves the focus there. Left to the browser it is a step in the history, and the
 *  router opens the page afresh when somebody goes back over it. */
function jump(event: MouseEvent<HTMLAnchorElement>): void {
  const card = document.getElementById(event.currentTarget.hash.slice(1));
  if (!card) return;
  event.preventDefault();
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  card.scrollIntoView({ behavior: still ? 'auto' : 'smooth', block: 'start' });
  card.focus({ preventScroll: true });
}
