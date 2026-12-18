// Now playing as the FinStats layout draws it: a card for every stream, on the clock both layouts share
// (lib/now-playing.ts).

import { useState } from 'react';
import { Badge } from '@/components/ui/badge';
import { Chip, ChipSet } from '@/components/ui/chip';
import { Fact, Facts } from '@/components/ui/facts';
import { Icon } from '@/components/ui/icon';
import { Meter } from '@/components/ui/meter';
import { Skeleton, SkeletonLine } from '@/components/ui/skeleton';
import { Avatar, Poster, typed } from '@/components/media';
import { MethodBadge } from '@/components/plays-table';
import { cn } from '@/finui/cn';
import { bitrate, clock, episodeCode, pct } from '@/lib/format';
import { t } from '@/lib/i18n';
import { expectPlaying, type NowPlaying, notePlaying, useNowPlaying } from '@/lib/now-playing';
import { can } from '@/lib/state';
import { encoderOf, transcodeReason } from '@/lib/transcode';
import type { Session, Transcode } from '@/lib/types';

export { expectPlaying, type NowPlaying, notePlaying, useNowPlaying };

export interface NowPlayingSectionProps {
  title?: string;
  id?: string;
}

/** Now playing as a home opens with it: the heading with a count, and a card for every stream. */
export function NowPlayingSection({ title = t('terms.now_playing'), id }: NowPlayingSectionProps) {
  const { sessions, failed } = useNowPlaying();
  const [waiting] = useState(expectPlaying);
  return (
    <section className="np-section" id={id} aria-label={title}>
      <h2 className="section-title">
        {title}
        <Badge count className="mono" hidden={!sessions?.length}>{sessions?.length}</Badge>
      </h2>
      <div className="np-wrap">
        {sessions && <div className="np-live"><NowPlayingList sessions={sessions} /></div>}
        {!sessions && failed && <Unavailable reason={failed.message} />}
        {!sessions && !failed && <Waiting count={waiting} />}
      </div>
    </section>
  );
}

export function NowPlayingList({ sessions }: { sessions: Session[] }) {
  if (!sessions.length) return <p className="np-empty">{t('widgets.np.empty')}</p>;
  return (
    <div className="np-grid">
      {sessions.map((session) => <NowPlayingCard key={session.key} session={session} />)}
    </div>
  );
}

function Unavailable({ reason }: { reason: string }) {
  return (
    <p className="np-empty">
      <Icon name="alert" size={14} />
      {' '}
      {t('widgets.np.unavailable', { reason })}
    </p>
  );
}

/** The block opens at the size it will have: a placeholder for each stream there is, or the quiet box when there is none.
 *  One placeholder whatever was playing would look like somebody playing, and take the page up with it as it went. */
function Waiting({ count }: { count: number }) {
  if (!count) return <NowPlayingList sessions={[]} />;
  return (
    <div className="np-grid">
      {Array.from({ length: count }, (_, i) => <CardSkeleton key={i} />)}
    </div>
  );
}

/** The card below, with a bar where each of its texts will be. */
function CardSkeleton() {
  const badges = [34, 58, 96, 62, 52, ...(can('see_network') ? [74] : [])];
  return (
    <div className="np">
      <Skeleton className="fui-poster--np np-wait-poster" />
      <div className="np-main">
        <div className="np-title"><SkeletonLine width="50%" height={13} /></div>
        <div className="np-sub"><SkeletonLine width="35%" height={10} /></div>
        <div className="np-user"><SkeletonLine width="45%" height={20} /></div>
        <ChipSet className="np-badges">
          {badges.map((width) => <Chip key={width} mono><SkeletonLine width={`${width}px`} height={8} /></Chip>)}
        </ChipSet>
        <div className="np-progress">
          <div className="fui-meter fui-meter--wide" />
          <span className="mono np-time"><SkeletonLine width="70px" height={8} /></span>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- one stream

export function NowPlayingCard({ session }: { session: Session }) {
  const { item_id, item_name, item_type, series_id, series_name, position_s, runtime_s } = session;
  const title = series_name || item_name;
  const code = episodeCode(session.season_number, session.episode_number);

  return (
    <article className={cn('np', session.is_paused && 'is-paused')} data-np-key={session.key}>
      <Poster id={session.image_item_id} name={title} width={300} size="np" />
      <div className="np-main">
        <div className="np-title">
          <a href={`/items/${series_id || item_id}`} {...typed(series_id ? 'Series' : item_type)}>{title}</a>
        </div>
        {series_name && (
          <div className="np-sub">
            {code && <><span className="mono">{code}</span> · </>}
            {item_name}
          </div>
        )}
        <div className="np-user">
          <Avatar id={session.user_id} name={session.user_name} size={20} />
          <a href={`/users/${session.user_id}`}>{session.user_name}</a>
          <span className="muted"> · {playerOf(session)}</span>
        </div>
        <Badges session={session} />
        <div className="np-progress">
          <Meter
            wide
            live
            paused={session.is_paused}
            label={t('widgets.np.position_aria')}
            value={runtime_s ? (position_s || 0) / runtime_s : 0}
            {...(!runtime_s && { 'aria-valuenow': undefined })}   // how far along is not known, rather than nought
          />
          <span className="mono np-time">{runtime_s ? `${clock(position_s)} / ${clock(runtime_s)}` : clock(position_s)}</span>
        </div>
        {session.transcode && <TranscodeDetails session={session.key} transcode={session.transcode} />}
      </div>
    </article>
  );
}

const playerOf = ({ client, device_name: device }: Session) =>
  (client && device ? t('widgets.np.client_on_device', { client, device }) : client || device);

function Badges({ session }: { session: Session }) {
  const { video, audio, remote_ip } = session;
  return (
    <ChipSet className="np-badges">
      {session.is_paused ? (
        <span className="fui-badge fui-badge--paused">
          <Icon name="pause" size={11} />
          {t('widgets.np.paused')}
        </span>
      ) : <Badge live>{t('widgets.np.playing')}</Badge>}
      <MethodBadge method={session.play_method} />
      {video && <Chip mono>{video}</Chip>}
      {audio && <Chip mono>{audio}</Chip>}
      {!!session.bitrate && <Chip mono>{bitrate(session.bitrate)}</Chip>}
      <Company group={session.group} />
      {can('see_network') && remote_ip && <Chip mono title={t('plays_table.ip_address')}>{remote_ip}</Chip>}
    </ChipSet>
  );
}

/** Who else is watching the same thing. The server names a few of them; the size says how many there are in all. */
function Company({ group }: Pick<Session, 'group'>) {
  if (!group?.with?.length) return null;
  const names = group.with.map((other) => other.user_name).join(', ');
  const unnamed = group.size - 1 - group.with.length;
  return (
    <Chip group title={t('widgets.np.together_title', { count: group.size })}>
      <Icon name="together" size={12} />
      {unnamed > 0 ? t('widgets.np.with_more', { names, count: unnamed }) : t('widgets.np.with', { names })}
    </Chip>
  );
}

/** What a track is converted to, or that it is only copied. */
const codecOf = (direct: boolean | undefined, codec: string | null | undefined) =>
  (direct ? t('widgets.media.copied_direct') : (codec || '–').toUpperCase());

/** The streams whose details were opened, so they are still open when one comes back to the page. */
const openDetails = new Set<string>();

function TranscodeDetails({ session, transcode }: { session: string; transcode: Transcode }) {
  const { progress, reasons } = transcode;
  const keep = (open: boolean) => { if (open) openDetails.add(session); else openDetails.delete(session); };
  return (
    <details className="np-details" open={openDetails.has(session)} onToggle={(event) => keep(event.currentTarget.open)}>
      <summary>
        <Icon name="chevronRight" size={13} />
        {t('widgets.np.transcode_details')}
      </summary>
      <Facts>
        <Fact mono label={t('widgets.media.video')}>{codecOf(transcode.is_video_direct, transcode.video_codec)}</Fact>
        <Fact mono label={t('widgets.media.audio')}>{codecOf(transcode.is_audio_direct, transcode.audio_codec)}</Fact>
        <Fact mono label={t('widgets.media.container')}>{transcode.container}</Fact>
        <Fact mono label={t('widgets.media.hardware')}>{encoderOf(transcode)}</Fact>
        {progress != null && <Fact mono label={t('widgets.media.transcoded')}>{pct(Math.min(1, progress))}</Fact>}
        <Fact label={t('widgets.media.reasons')}>{reasons?.map(transcodeReason).join(', ')}</Fact>
      </Facts>
    </details>
  );
}
