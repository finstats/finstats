// What is playing now, as Simple mode's home opens with it: a card per stream, on the clock both layouts share, and a
// line that sums them up.

import { useState } from 'react';
import { Skeleton, SkeletonLine } from '@/components/ui/skeleton';
import { StreamCard, StreamCards, type StreamFact } from '@/components/ui/stream-card';
import { Avatar, Poster } from '@/components/media';
import type { IconName } from '@/finui/icons';
import { imgItem } from '@/lib/api';
import { bitrate, clock, clockTime, episodeCode, methodLabel } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import { expectPlaying, useNowPlaying } from '@/lib/now-playing';
import type { Session } from '@/lib/types';
import { ClientTile } from './platform';
import { Section } from './section';

export function Activity() {
  const { sessions, failed } = useNowPlaying();
  // It opens at the size it will have: how many streams there are is known before the answer that tells of them.
  const [expected] = useState(expectPlaying);
  const waiting = !sessions && !failed && expected > 0;
  return (
    <Section
      id="simple-activity"
      title={t('nav.activity')}
      note={waiting ? <SkeletonLine width="min(380px, 100%)" height={9} /> : summary(sessions ?? [])}
    >
      <div>
        {waiting && <StreamsWaiting count={expected} />}
        {!waiting && !failed && <div className="simple-activity"><Streams sessions={sessions ?? []} /></div>}
        {failed && <p className="simple-empty">{t('simple.home.live_unavailable', { reason: failed.message })}</p>}
      </div>
    </Section>
  );
}

function Streams({ sessions }: { sessions: Session[] }) {
  if (!sessions.length) return <p className="simple-empty">{t('simple.home.nothing_playing')}</p>;
  return <StreamCards>{sessions.map((session) => <Stream key={session.key} session={session} />)}</StreamCards>;
}

/** A card for each stream there will be, its words still on their way. */
function StreamsWaiting({ count }: { count: number }) {
  const line = <SkeletonLine width="70%" height={8} />;
  return (
    <StreamCards role="status" aria-label={t('simple.home.looking')}>
      {Array.from({ length: count }, (_, i) => (
        <StreamCard
          key={i}
          title={<SkeletonLine width={180} height={10} />}
          sub={<SkeletonLine width={90} height={8} />}
          who={<Skeleton className="fui-avatar" style={{ width: 34, height: 34 }} />}
          poster={<Skeleton className="fui-poster" />}
          facts={[
            [[t('simple.home.fact.product'), line], [t('simple.home.fact.player'), line], [t('simple.home.fact.quality'), line]],
            [
              [t('simple.home.fact.stream'), line],
              [t('simple.home.fact.container'), line],
              [t('simple.home.fact.video'), line],
              [t('simple.home.fact.audio'), line],
              [t('simple.home.fact.subtitle'), line],
            ],
            [[t('simple.home.fact.location'), line], [t('simple.home.fact.bandwidth'), line]],
          ]}
        />
      ))}
    </StreamCards>
  );
}

// ---------------------------------------------------------------- the line that sums them up

const bandwidthOf = (sessions: Session[]) => bitrate(sessions.reduce((sum, session) => sum + (session.bitrate || 0), 0));

/** "Streams: 3 streams (1 direct play, 2 transcodes) | Bandwidth: 37.3 Mbps (LAN: 36.7 Mbps, WAN: 680 kbps)" */
function summary(sessions: Session[]): string {
  if (!sessions.length) return '';
  const streams = t('simple.home.summary.streams', { count: sessions.length });
  const bandwidth = bandwidthSummary(sessions);
  const kinds = methodsSummary(sessions);
  if (!kinds) return t('simple.home.summary.line', { streams, bandwidth });
  return t('simple.home.summary.line_kinds', { streams, kinds, bandwidth });
}

function methodsSummary(sessions: Session[]): string {
  const count = (method: string) => sessions.filter((session) => session.play_method === method).length;
  const plays = count('DirectPlay'), streams = count('DirectStream'), transcodes = count('Transcode');
  return [
    plays && t('simple.home.summary.direct_plays', { count: plays }),
    streams && t('simple.home.summary.direct_streams', { count: streams }),
    transcodes && t('simple.home.summary.transcodes', { count: transcodes }),
  ].filter(Boolean).join(', ');
}

/** Split into LAN and WAN where it is known which is which: only for who may see the network. */
function bandwidthSummary(sessions: Session[]): string {
  const total = bandwidthOf(sessions);
  if (sessions.every((session) => session.is_local == null)) return total;
  return t('simple.home.summary.bandwidth_split', {
    total,
    lan: bandwidthOf(sessions.filter((session) => session.is_local === true)),
    wan: bandwidthOf(sessions.filter((session) => session.is_local === false)),
  });
}

// ---------------------------------------------------------------- one stream

function Stream({ session }: { session: Session }) {
  const position = session.position_s || 0, runtime = session.runtime_s;
  const { icon, name } = kindOf(session);
  const isEpisode = session.item_type === 'Episode';
  return (
    <StreamCard
      data-np-key={session.key}
      title={isEpisode && session.series_name ? `${session.series_name} - ${session.item_name}` : session.item_name}
      href={`/items/${session.item_id}`}
      sub={name}
      subIcon={icon}
      who={
        <span className="simple-who">
          <span className="simple-who__name">{session.user_name}</span>
          <Avatar id={session.user_id} name={session.user_name} size={34} hasImage={session.user_has_image} />
        </span>
      }
      paused={session.is_paused}
      poster={<Poster id={session.image_item_id} name={session.series_name || session.item_name} width={320} />}
      art={imgItem(session.series_id || session.item_id, 960, 'backdrop')}
      tile={<ClientTile client={session.client} size={46} />}
      facts={[playerFacts(session), streamFacts(session), networkFacts(session)]}
      eta={etaOf(session, position)}
      time={runtime ? `${clock(position)} / ${clock(runtime)}` : clock(position)}
      progress={runtime ? position / runtime : 0}
      buffer={session.transcode?.progress}
    />
  );
}

const etaFormat = new Intl.DateTimeFormat(lang(), { hour: '2-digit', minute: '2-digit' });
/** "ETA: 21:40" from where a playing stream is; nothing for one that is paused or has no length. */
function etaOf({ runtime_s: runtime, is_paused: paused }: Session, position: number): string | null {
  if (!runtime || paused) return null;
  const left = Math.max(0, runtime - position);
  return t('simple.home.eta', { time: clockTime(new Date(Date.now() + left * 1000), etaFormat) });
}

/** A name for every kind Jellyfin plays but an episode, which says its code. */
const KINDS: Record<string, { icon: IconName; name: string }> = {
  Audio: { icon: 'music', name: t('item_type.Audio') },
  TvChannel: { icon: 'tv', name: t('item_type.TvChannel') },
  MusicVideo: { icon: 'music', name: t('simple.home.kind.music_video') },
  AudioBook: { icon: 'music', name: t('simple.home.kind.audiobook') },
  Video: { icon: 'film', name: t('simple.home.kind.video') },
  Movie: { icon: 'film', name: t('simple.home.kind.movie') },
};
/** What a stream is, under its title. */
function kindOf({ item_type: type, season_number, episode_number }: Session): { icon: IconName; name: string } {
  if (type === 'Episode') return { icon: 'tv', name: episodeCode(season_number, episode_number) || t('item_type.Episode') };
  return KINDS[type ?? ''] ?? { icon: 'film', name: type || t('simple.home.kind.video') };
}

// ---------------------------------------------------------------- its facts

const upper = (name: string | null | undefined) => name?.toUpperCase() || '?';
const converted = (from: string, to: string) => t('simple.home.transcode_from_to', { from, to });

function playerFacts({ client, device_name, transcode, bitrate: bps }: Session): StreamFact[] {
  const rate = bitrate(bps);
  const quality = transcode ? t('simple.home.quality_converted', { rate }) : t('simple.home.quality_original', { rate });
  return [
    [t('simple.home.fact.product'), client || t('common.unknown')],
    [t('simple.home.fact.player'), device_name || t('common.unknown')],
    [t('simple.home.fact.quality'), quality],
  ];
}

function streamFacts({ play_method, container, video, audio, subtitle, transcode }: Session): StreamFact[] {
  const videoTo = transcode && !transcode.is_video_direct ? upper(transcode.video_codec) : null;
  const audioTo = transcode && !transcode.is_audio_direct ? upper(transcode.audio_codec) : null;
  const held = upper(container);
  return [
    [t('simple.home.fact.stream'), methodLabel(play_method)],
    [
      t('simple.home.fact.container'),
      transcode ? converted(held, upper(transcode.container)) : t('simple.home.direct_play_of', { from: held }),
    ],
    !!video && [t('simple.home.fact.video'), trackText(video, videoTo)],
    [t('simple.home.fact.audio'), trackText(audio, audioTo)],
    [t('simple.home.fact.subtitle'), subtitle || t('common.none')],
  ];
}

/** What a track is, and what it is converted `to`, if it is. */
function trackText(from: string | null | undefined, to: string | null | undefined): string {
  if (to) return converted(from || '?', to);
  return from ? t('simple.home.direct_play_of', { from }) : t('play_method.DirectPlay');
}

function networkFacts({ is_local: local, remote_ip: address, bitrate: rate }: Session): StreamFact[] {
  const where = networkName(local);
  return [
    [t('simple.home.fact.location'), address ? `${where}: ${address}` : where],
    [t('simple.home.fact.bandwidth'), bitrate(rate)],
  ];
}

/** LAN or WAN. */
export function networkName(local: boolean | null | undefined): string {
  if (local == null) return t('common.unknown');
  return local ? t('simple.home.lan') : t('simple.home.wan');
}
