// The files behind a finding, where they say more than its sentence does: paths, sizes, libraries.

import { Fact, Facts } from '@/components/ui/facts';
import { bytes, episodeCode } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { Finding } from './finding';

interface File {
  path?: string | null;
  resolution?: string | null;
  codec?: string | null;
  size_bytes?: number | null;
  library_id?: string | null;
}
interface Example { season: number; episode: number; files: File[] }
interface SeasonLook { season: number; resolution?: string | null; codec?: string | null; range?: string | null }

/** Of the episodes kept more than once, this many are shown. */
const EXAMPLES = 3;

interface EvidenceProps {
  finding: Finding;
  /** A library's name by its id; null when nobody knows it. */
  libraryName: (id: string | null | undefined) => string | null;
}

export function Evidence({ finding, libraryName }: EvidenceProps) {
  const { files, examples, episodes, seasons, path } = finding.evidence ?? {};

  // A film's copies list their files; a thin season only counts them, and that count is not a list.
  if (Array.isArray(files)) {
    return <div className="health-files"><Files files={files} libraryName={libraryName} /></div>;
  }
  if (finding.kind === 'copies' && examples) {
    const shown: Example[] = examples.slice(0, EXAMPLES);
    return (
      <div className="health-files">
        {shown.map((example) => (
          <div key={`${example.season}/${example.episode}`}>
            <p className="health-sub">{episodeCode(example.season, example.episode)}</p>
            <Files files={example.files} libraryName={libraryName} />
          </div>
        ))}
        {episodes > shown.length && (
          <p className="fui-field__help">{t('pages.health.more_episodes', { count: episodes - shown.length })}</p>
        )}
      </div>
    );
  }
  if (finding.kind === 'season_drift') {
    return (
      <ul className="health-chips">
        {(seasons ?? []).map(({ season, resolution, codec, range }: SeasonLook) => (
          <li key={season} className="fui-chip">{[`S${season}`, resolution, codec, range].filter(Boolean).join(' · ')}</li>
        ))}
      </ul>
    );
  }
  if (finding.kind === 'unidentified' && path) return <Facts><PathFact path={path} /></Facts>;
  return null;
}

function Files({ files, libraryName }: { files: File[]; libraryName: EvidenceProps['libraryName'] }) {
  return files.map((file, i) => (
    <Facts key={file.path ?? i}>
      <Fact label={t('pages.health.facts.resolution')}>{[file.resolution, file.codec].filter(Boolean).join(' ')}</Fact>
      <Fact label={t('pages.health.facts.size')}>{file.size_bytes != null && bytes(file.size_bytes)}</Fact>
      <Fact label={t('pages.health.facts.library')}>{libraryName(file.library_id)}</Fact>
      {file.path && <PathFact path={file.path} />}
    </Facts>
  ));
}

const PathFact = ({ path }: { path: string }) => (
  <Fact wide label={t('pages.health.facts.path')}><span className="mono path">{path}</span></Fact>
);
