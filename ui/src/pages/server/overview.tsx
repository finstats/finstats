// Server → Overview: the system Jellyfin runs on, and how full its disks are.

import { Status } from '@/components/ui/badge';
import { Card } from '@/components/ui/card';
import { Chip } from '@/components/ui/chip';
import { Fact, Facts } from '@/components/ui/facts';
import { Meter } from '@/components/ui/meter';
import { SkeletonCard } from '@/components/ui/skeleton';
import { bytes } from '@/lib/format';
import { t, tOr } from '@/lib/i18n';
import { ServerView, type SystemInfo, type Volume } from '@/pages/server/details';
import type { SectionProps } from '@/pages/server';

export function OverviewSection({ server }: SectionProps) {
  return (
    <ServerView server={server} skeleton={<><SkeletonCard height={251} /><SkeletonCard height={240} /></>}>
      {({ info, storage }) => (
        <>
          {info && <SystemCard info={info} />}
          <StorageCard volumes={storage ?? []} />
        </>
      )}
    </ServerView>
  );
}

function SystemCard({ info }: { info: SystemInfo }) {
  return (
    <Card id="system" title={t('pages.server.system.title')}>
      <Facts>
        <Fact mono label={t('pages.server.system.version')}>{info.version}</Fact>
        <Fact label={t('pages.server.system.os')}>{[info.operating_system, info.architecture].filter(Boolean).join(' · ')}</Fact>
        <Fact label={t('pages.server.system.transcoder')}>{info.encoder_location}</Fact>
        <Folder label={t('pages.server.system.transcode_folder')} path={info.transcoding_temp_path} />
        <Folder label={t('pages.server.system.cache_folder')} path={info.cache_path} />
        <Folder label={t('pages.server.system.data_folder')} path={info.program_data_path} />
        <Folder label={t('pages.server.system.log_folder')} path={info.log_path} />
      </Facts>
    </Card>
  );
}

function Folder({ label, path }: { label: string; path: string | null | undefined }) {
  return path ? <Fact wide label={label}><span className="mono path">{path}</span></Fact> : null;
}

// ---------------------------------------------------------------- the disks

/** Jellyfin answers -1 for a folder it could not measure. */
const measured = (volume: Volume | null): volume is Volume =>
  !!volume && volume.used_bytes >= 0 && volume.free_bytes >= 0 && volume.used_bytes + volume.free_bytes > 0;

const ORDER = { library: 0, system: 1 };
const placeOf = ({ kind }: Volume) => (kind ? ORDER[kind] ?? 2 : 2);

function StorageCard({ volumes }: { volumes: (Volume | null)[] }) {
  const known = volumes.filter(measured).sort((a, b) => placeOf(a) - placeOf(b));
  if (!known.length) {
    return (
      <Card id="storage" title={t('pages.server.storage.title')}>
        <p className="fui-field__help">{t('pages.server.storage.unreported')}</p>
      </Card>
    );
  }
  return (
    <Card id="storage" title={t('pages.server.storage.title')} sub={t('pages.server.storage.sub')}>
      <ul className="storage">
        {known.map((volume) => <StorageRow key={`${volume.label}|${volume.path}`} volume={volume} />)}
      </ul>
    </Card>
  );
}

function volumeName({ label, kind }: Volume): string {
  if (!label) return t('pages.server.storage.volume');
  return kind === 'system' ? tOr(`pages.server.storage.folder.${label.toLowerCase().replace(/\W+/g, '_')}`, label) : label;
}

/** How full is worth a warning: the fill says it in colour, and the words beside it. */
function fullness(share: number) {
  if (share >= 0.95) return { className: 'is-critical', tone: 'critical', label: t('pages.server.storage.almost_full') } as const;
  if (share >= 0.85) return { className: 'is-warning', tone: 'warning', label: t('pages.server.storage.getting_full') } as const;
  return null;
}

function StorageRow({ volume }: { volume: Volume }) {
  const { kind, path, used_bytes: used, free_bytes: free } = volume;
  const name = volumeName(volume);
  const total = used + free;
  const share = used / total;
  const warning = fullness(share);

  return (
    <li className="storage-row">
      <div className="storage-head">
        <span className="storage-label">
          {name}
          {kind === 'library' && <Chip>{t('pages.server.storage.library')}</Chip>}
        </span>
        <span className="mono storage-nums">{t('pages.server.storage.free_of', { free: bytes(free), total: bytes(total) })}</span>
      </div>
      <Meter
        block
        className={`storage-meter ${warning?.className ?? ''}`.trim()}
        label={t('pages.server.storage.usage_aria', { volume: name })}
        value={Math.max(0.01, share)}   // a sliver, however empty it is
        aria-valuenow={Math.round(share * 100)}
      />
      <div className="storage-foot">
        <span className={path ? 'mono path' : undefined}>{path}</span>
        {warning
          ? <Status tone={warning.tone}>{warning.label}</Status>
          : <span className="mono muted">{t('pages.server.storage.used', { pct: Math.round(share * 100) })}</span>}
      </div>
    </li>
  );
}
