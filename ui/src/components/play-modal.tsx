// One play with everything known about it, over the page it was opened from.

import { Fragment, type ReactNode, useEffect, useRef, useState } from 'react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Chip } from '@/components/ui/chip';
import { CopyButton } from '@/components/ui/copy';
import { Fact, Facts } from '@/components/ui/facts';
import { InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { Modal } from '@/components/ui/modal';
import { SkeletonRows } from '@/components/ui/skeleton';
import { toast } from '@/components/ui/toast';
import { Poster } from '@/components/media';
import { MethodBadge } from '@/components/plays-table';
import { Duration } from '@/components/time';
import type { IconName } from '@/finui/icons';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { type DialogProps, openDialog } from '@/lib/dialogs';
import { bitrate, clock, dateTime, duration, episodeCode, humanize, methodLabel, num, pct, timeOfDay, TRACKERS } from '@/lib/format';
import { t } from '@/lib/i18n';
import { can } from '@/lib/state';
import { encoderOf, transcodeReason } from '@/lib/transcode';
import type { Play, PlayDetails, PlayEvent, Transcode } from '@/lib/types';

export interface PlayModalOptions {
  /** It went to the trash: the list it was in is out of date. */
  onDeleted?: (play: PlayDetails) => void;
  /** It was taken back out; `onDeleted` unless told otherwise. */
  onRestored?: (play: PlayDetails) => void;
}

export function openPlayModal(play: Pick<Play, 'id'>, options: PlayModalOptions = {}): void {
  openDialog((dialog) => <PlayModal {...dialog} id={play.id} {...options} />);
}

function PlayModal({ open, onClose, id, onDeleted, onRestored = onDeleted }: DialogProps & PlayModalOptions & { id: number }) {
  const view = useData<PlayDetails>((signal) => api.get(`/activity/${id}`, null, { signal }), [id]);
  const deleted = (play: PlayDetails) => {
    onClose();
    onDeleted?.(play);
    offerUndo(play, onRestored);
  };
  return (
    <Modal open={open} onClose={onClose} title={t('playmodal.title')} wide>
      <DataView view={view} skeleton={<SkeletonRows count={3} />} className="play-modal">
        {(play) => (
          <>
            <Head play={play} onLeave={onClose} />
            <Label>{t('playmodal.section.session')}</Label>
            <SessionFacts play={play} onLeave={onClose} />
            <Label>{t('playmodal.device')}</Label>
            <DeviceFacts play={play} />
            <Label>{t('playmodal.section.media')}</Label>
            <MediaFacts play={play} />
            {play.transcode && <Label>{t('playmodal.event.transcode')}</Label>}
            {play.transcode && <TranscodeFacts transcode={play.transcode} />}
            <Label>{t('playmodal.section.timeline')}</Label>
            <Timeline play={play} />
            {can('manage') && !play.active && <DeleteRow play={play} onDeleted={() => deleted(play)} />}
          </>
        )}
      </DataView>
    </Modal>
  );
}

const Label = ({ children }: { children: ReactNode }) => <h3 className="section-label">{children}</h3>;

// Anything but `live` is history somebody brought with them: one row per play, so there is no timeline behind it and no
// count of its pauses and skips.
const imported = ({ source }: PlayDetails) => !!source && source !== 'live';
function sourceName(play: PlayDetails): string {
  if (!imported(play)) return t('playmodal.source.live');
  const tracker = TRACKERS[play.source!];
  return tracker ? t('playmodal.source.imported_from', { tracker }) : t('playmodal.source.imported');
}

// ---------------------------------------------------------------- what was played

/** `onLeave` closes the dialog on the way to another page. */
function Head({ play, onLeave }: { play: PlayDetails; onLeave: () => void }) {
  const { item_id, item_name, series_id, series_name } = play;
  const inLibrary = play.item_exists !== false;
  const title = series_name || item_name || t('common.unknown_item');
  const code = episodeCode(play.season_number, play.episode_number);
  const link = (id: string, name: string) => (inLibrary && id ? <a href={`/items/${id}`} onClick={onLeave}>{name}</a> : name);

  return (
    <div className="play-head">
      <Poster id={play.image_item_id} name={title} width={300} size="md" />
      <div className="play-head-text">
        <div className="play-head-title">{link(series_id || item_id, title)}</div>
        {series_name && (
          <div className="play-head-sub">
            {code && <><span className="mono">{code}</span> · </>}
            {link(item_id, item_name)}
          </div>
        )}
        <div className="play-head-meta">
          <MethodBadge method={play.play_method} />
          {play.active && <Badge live>{t('plays_table.playing_now')}</Badge>}
          <Chip>{sourceName(play)}</Chip>
          {!inLibrary && <Chip>{t('playmodal.not_in_library')}</Chip>}
        </div>
      </div>
    </div>
  );
}

/** "41:07 / 1:32:10 (45%)" */
function stoppedAt({ position_s, runtime_s, completion }: PlayDetails): string | null {
  if (position_s == null) return null;
  const place = runtime_s ? `${clock(position_s)} / ${clock(runtime_s)}` : clock(position_s);
  return completion == null ? place : `${place} (${pct(Math.min(1, completion))})`;
}

function SessionFacts({ play, onLeave }: { play: PlayDetails; onLeave: () => void }) {
  return (
    <Facts>
      <Fact label={t('plays_table.user')}><a href={`/users/${play.user_id}`} onClick={onLeave}>{play.user_name}</a></Fact>
      <Fact mono label={t('playmodal.started')}>{dateTime(play.started_at)}</Fact>
      <Fact mono label={t('playmodal.ended')}>{play.active ? t('playmodal.still_playing') : dateTime(play.ended_at)}</Fact>
      <Fact mono label={t('plays_table.watched')}><Duration seconds={play.duration_s} className="" /></Fact>
      <Fact mono label={t('playmodal.paused_for')}>{play.paused_s ? duration(play.paused_s) : null}</Fact>
      {(play.start_position_s ?? 0) > 30 && <Fact mono label={t('playmodal.resumed_from')}>{clock(play.start_position_s)}</Fact>}
      {!imported(play) && play.pause_count != null && <Fact mono label={t('playmodal.pauses')}>{num(play.pause_count)}</Fact>}
      {!imported(play) && play.seek_count != null && <Fact mono label={t('playmodal.skips')}>{num(play.seek_count)}</Fact>}
      <Fact mono label={t('playmodal.stopped_at')}>{stoppedAt(play)}</Fact>
    </Facts>
  );
}

// ---------------------------------------------------------------- on what, and from where

/** At home or away, as an icon and a word, never a colour alone. Nothing when it is not known. */
export function NetworkChip({ isLocal }: { isLocal: boolean | null | undefined }) {
  if (isLocal == null) return null;
  return (
    <Chip title={isLocal ? t('playmodal.network.local_title') : t('playmodal.network.remote_title')}>
      <Icon name={isLocal ? 'lan' : 'globe'} size={12} />
      {isLocal ? t('playmodal.network.local') : t('playmodal.network.remote')}
    </Chip>
  );
}

function DeviceFacts({ play }: { play: PlayDetails }) {
  const { device_id, remote_ip, watched_with } = play;
  return (
    <Facts>
      <Fact label={t('plays_table.client')}>{[play.client, play.app_version].filter(Boolean).join(' ')}</Fact>
      <Fact label={t('playmodal.device')}>{play.device_name}</Fact>
      {device_id && (
        <Fact label={t('playmodal.device_id')}>
          <span className="fui-copy__row">
            <span className="mono trunc">{device_id}</span>
            <CopyButton text={device_id} label={t('playmodal.copy_device_id')} />
          </span>
        </Fact>
      )}
      {!!watched_with?.length && (
        <Fact label={t('playmodal.watched_with')}>
          <span>
            {watched_with.map((other, i) => (
              <Fragment key={other.user_id}>
                {i > 0 && ', '}
                <a href={`/users/${other.user_id}`}>{other.user_name}</a>
              </Fragment>
            ))}
          </span>
        </Fact>
      )}
      {can('see_network') && (
        <Fact label={t('plays_table.ip_address')}>
          {remote_ip && (
            <span className="fui-copy__row">
              <span className="mono">{remote_ip}</span>
              <CopyButton text={remote_ip} label={t('playmodal.copy_ip')} />
              <NetworkChip isLocal={play.is_local} />
            </span>
          )}
        </Fact>
      )}
    </Facts>
  );
}

// ---------------------------------------------------------------- the file, and what it was converted to

const joined = (...parts: (string | null | undefined | false)[]) => parts.filter(Boolean).join(' · ');
const size = ({ width, height }: Pick<Transcode, 'width' | 'height'>) => (width && height ? `${width}×${height}` : null);

const CHANNELS: Record<number, string> = { 1: t('playmodal.channels.mono'), 2: t('playmodal.channels.stereo'), 6: '5.1', 8: '7.1' };
const channels = (count: number | null | undefined) =>
  (count == null ? null : CHANNELS[count] ?? t('playmodal.channels.count', { count }));

function MediaFacts({ play }: { play: PlayDetails }) {
  const depth = !!play.bit_depth && t('playmodal.bit_depth', { bits: play.bit_depth });
  const video = joined(play.video_codec?.toUpperCase(), size(play), play.video_range, depth);
  const audio = joined(play.audio_codec?.toUpperCase(), channels(play.audio_channels), play.audio_language);
  const subtitles = joined(play.subtitle_language, play.subtitle_codec);
  return (
    <Facts>
      <Fact mono label={t('widgets.media.container')}>{play.container}</Fact>
      <Fact mono label={t('widgets.media.bitrate')}>{bitrate(play.bitrate)}</Fact>
      <Fact mono label={t('widgets.media.video')}>{video || play.video}</Fact>
      <Fact mono label={t('widgets.media.audio')}>{audio || play.audio}</Fact>
      <Fact mono label={t('widgets.media.subtitles')}>{subtitles || play.subtitle || t('playmodal.off')}</Fact>
    </Facts>
  );
}

function TranscodeFacts({ transcode }: { transcode: Transcode }) {
  const { reasons } = transcode;
  const copied = t('widgets.media.copied_direct');
  return (
    <Facts>
      <Fact mono label={t('widgets.media.video')}>
        {transcode.is_video_direct ? copied : joined(transcode.video_codec?.toUpperCase(), size(transcode))}
      </Fact>
      <Fact mono label={t('widgets.media.audio')}>
        {transcode.is_audio_direct ? copied : joined(transcode.audio_codec?.toUpperCase(), channels(transcode.audio_channels))}
      </Fact>
      <Fact mono label={t('widgets.media.container')}>{transcode.container}</Fact>
      <Fact mono label={t('widgets.media.bitrate')}>{bitrate(transcode.bitrate)}</Fact>
      <Fact mono label={t('widgets.media.hardware')}>{encoderOf(transcode)}</Fact>
      <Fact label={t('widgets.media.reasons')}>
        {!!reasons?.length && (
          <span className="fui-chip__set">
            {reasons.map((reason) => <Chip key={reason}>{transcodeReason(reason)}</Chip>)}
          </span>
        )}
      </Fact>
    </Facts>
  );
}

// ---------------------------------------------------------------- what happened along the way

const EVENTS: Record<string, [label: string, icon: IconName]> = {
  start: [t('playmodal.event.start'), 'play'],
  pause: [t('playmodal.event.pause'), 'pause'],
  resume: [t('playmodal.event.resume'), 'play'],
  seek: [t('playmodal.event.seek'), 'skip'],
  audio: [t('playmodal.event.audio'), 'volume'],
  subtitle: [t('playmodal.event.subtitle'), 'captions'],
  transcode: [t('playmodal.event.transcode'), 'cpu'],
  stop: [t('playmodal.event.stop'), 'stop'],
};

function Timeline({ play }: { play: PlayDetails }) {
  if (!play.events?.length) return <p className="fui-field__help">{noEvents(play)}</p>;
  return (
    <ol className="timeline">
      {play.events.map((event, i) => <TimelineRow key={i} event={event} />)}
    </ol>
  );
}

function noEvents(play: PlayDetails): string {
  if (!imported(play)) return t('playmodal.no_events.live');
  const tracker = TRACKERS[play.source!];
  return tracker ? t('playmodal.no_events.imported_from', { tracker }) : t('playmodal.no_events.imported');
}

function TimelineRow({ event }: { event: PlayEvent }) {
  const { kind, at, position_s } = event;
  const [label, icon] = EVENTS[kind ?? ''] ?? [kind ? humanize(kind) : t('playmodal.event.other'), 'info'];
  const detail = detailOf(event);
  return (
    <li className="tl-row">
      <time className="mono tl-time" title={dateTime(at)}>{timeOfDay(at)}</time>
      <span className="tl-mark" aria-hidden="true"><Icon name={icon} size={12} /></span>
      <div className="tl-body">
        <span className="tl-kind">{label}</span>
        {position_s != null && (
          <span className="mono tl-pos" title={t('playmodal.position_title')}>{t('playmodal.at', { time: clock(position_s) })}</span>
        )}
        {detail && <span className="tl-detail">{detail}</span>}
      </div>
    </li>
  );
}

function detailOf({ kind, detail }: PlayEvent): string | null | undefined {
  if (detail && kind === 'transcode') return transcodeDetail(detail);
  return kind === 'subtitle' && detail === 'Off' ? t('playmodal.off') : detail;
}

/** "Transcode: ContainerNotSupported, AudioCodecNotSupported", as the collector writes it, in the language in use. */
function transcodeDetail(detail: string): string {
  const [method, reasons] = detail.split(': ');
  if (reasons == null) return methodLabel(method);
  return t('playmodal.event.transcode_detail', {
    method: methodLabel(method),
    reasons: reasons.split(', ').map(transcodeReason).join(', '),
  });
}

// ---------------------------------------------------------------- taking it away

/** To the trash, in two steps inside the dialog. */
function DeleteRow({ play, onDeleted }: { play: PlayDetails; onDeleted: () => void }) {
  const [asking, setAsking] = useState(false);
  const start = useRef<HTMLButtonElement>(null);
  const cancelled = useRef(false);

  // The focus goes on from where the question was asked.
  useEffect(() => { if (!asking && cancelled.current) start.current?.focus(); }, [asking]);
  const cancel = () => {
    cancelled.current = true;
    setAsking(false);
  };

  return (
    <div className="danger-row">
      {asking ? <ConfirmDelete id={play.id} onCancel={cancel} onDeleted={onDeleted} /> : (
        <Button ref={start} variant="ghost" size="sm" tone="danger" onClick={() => setAsking(true)}>
          <Icon name="trash" size={14} />
          {t('playmodal.delete.start')}
        </Button>
      )}
    </div>
  );
}

function ConfirmDelete({ id, onCancel, onDeleted }: { id: number; onCancel: () => void; onDeleted: () => void }) {
  const confirm = useRef<HTMLButtonElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => confirm.current?.focus(), []);

  async function remove() {
    setBusy(true);
    try {
      await api.put(`/activity/${id}`, { deleted: true });
      onDeleted();
    } catch (e) {
      setBusy(false);
      setError((e as Error).message);
    }
  }

  return (
    <>
      <div className="confirm" role="group" aria-label={t('playmodal.delete.aria')}>
        <p>{t('playmodal.delete.question')}</p>
        <div className="confirm-btns">
          <Button size="sm" disabled={busy} onClick={onCancel}>{t('common.cancel')}</Button>
          <Button ref={confirm} size="sm" variant="danger" busy={busy && t('playmodal.delete.deleting')} onClick={remove}>
            {t('playmodal.delete.confirm')}
          </Button>
        </div>
      </div>
      <div>{error && <InlineError id="del-err">{error}</InlineError>}</div>
    </>
  );
}

/** Said the moment a play goes to the trash, with the one button that takes it back out. */
function offerUndo(play: PlayDetails, onRestored?: (play: PlayDetails) => void): void {
  async function undo() {
    try {
      await api.put(`/activity/${play.id}`, { deleted: false });
      onRestored?.(play);
    } catch (e) {
      toast({ text: t('playmodal.undo.failed', { reason: (e as Error).message }), tone: 'critical' });
    }
  }
  toast({
    text: play.item_name ? t('playmodal.undo.deleted_named', { title: play.item_name }) : t('playmodal.undo.deleted'),
    tone: 'info',
    action: t('playmodal.undo.undo'),
    onAction: undo,
  });
}
