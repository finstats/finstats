// Licences: FinStats' own, and every third-party licence the binary is built on, in full.
//
// One window, one licence: the one picked from the lists beside it. All 181 texts laid out at
// once made the page eighty thousand pixels tall, which is a wall rather than a document, and
// nobody reads a licence by scrolling past a hundred others. Nothing folds all the same: the
// window is always open, showing something, and a component that carries several files switches
// between them in place.

import { type Ref, useLayoutEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { type Column, DataTable, PlainTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { PageHeader } from '@/components/ui/page-header';
import { SkeletonCard } from '@/components/ui/skeleton';
import { cn } from '@/finui/cn';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import type { Prefetch } from '@/lib/router';
import { stillMotion } from '@/finui/use-overlay';

/** Something FinStats is built on, or FinStats itself. */
interface Component {
  kind: 'app' | 'bundled' | 'crate';
  name: string;
  version?: string | null;
  /** An SPDX expression: "MIT OR Apache-2.0". */
  license?: string | null;
  repository?: string | null;
  /** The licence files it carries, as places in the list of notices. */
  notices?: number[];
}
interface Notice { file: string; text: string }
interface Licenses { components: Component[]; notices: Notice[] }

// Shared with the prefetcher, so a prefetched view has exactly the address the page asks for.
const loadLicenses = (signal: AbortSignal): Promise<Licenses> => api.get('/licenses', null, { signal });
export const prefetchLicenses: Prefetch = ({ signal }) => [() => loadLicenses(signal)];


export function LicensesPage() {
  useTitle(t('pages.licenses.title'));
  const view = useData(loadLicenses);

  return (
    <>
      <PageHeader title={t('pages.licenses.title')} sub={t('pages.licenses.sub')} />
      <DataView view={view} skeleton={<><SkeletonCard height={140} /><SkeletonCard rows={5} /></>}>
        {({ components, notices }) => (
          components?.length
            ? <LicenseBrowser components={components} notices={notices || []} />
            : <EmptyState title={t('pages.licenses.empty')}>{t('pages.licenses.empty_sub')}</EmptyState>
        )}
      </DataView>
    </>
  );
}

function LicenseBrowser({ components, notices }: Licenses) {
  const app = components.find((c) => c.kind === 'app');
  const bundled = components.filter((c) => c.kind === 'bundled');
  const crates = components.filter((c) => c.kind === 'crate');
  const [reading, setReading] = useState((app ?? bundled[0] ?? crates[0])!);
  const reader = useRef<HTMLDivElement>(null);

  // Reading it is the point, so bring the window to the reader when it is out of sight. Beside
  // the lists on a wide screen it never is, and nothing moves.
  function read(component: Component) {
    setReading(component);
    const box = reader.current!.getBoundingClientRect();
    if (box.top > innerHeight - 120 || box.bottom < 120) {
      reader.current!.scrollIntoView({ behavior: stillMotion() ? 'auto' : 'smooth', block: 'start' });
    }
  }

  return (
    <div className="lic-wrap">
      <div className="stack lic-main">
        {app && (
          <Card
            id="lic-app"
            title={t('pages.licenses.app.title')}
            sub={`v${app.version} · ${app.license}`}
            actions={<Source url={app.repository} />}
          >
            <p className="fui-field__help">{t('pages.licenses.app.body')}</p>
            {!!app.notices?.length && (
              <Button size="sm" onClick={() => read(app)}><Icon name="log" size={14} />{t('pages.licenses.app.read')}</Button>
            )}
          </Card>
        )}
        {bundled.length > 0 && (
          <Card id="lic-bundled" title={t('pages.licenses.bundled.title')} sub={t('pages.licenses.bundled.sub')}>
            <PlainTable {...tableOf(bundled)} columns={[...columnsOf(read), SOURCE]} />
          </Card>
        )}
        {/* Without the source: 253 rows of "github.com" cost the width the licence expressions need, and the window gives
            the link for whichever one is being read. */}
        <Card id="lic-crates" title={t('pages.licenses.crates.title')} sub={t('pages.licenses.crates.sub', { count: crates.length })}>
          <DataTable {...tableOf(crates)} columns={columnsOf(read)} label={t('pages.licenses.crates.find')} />
        </Card>
      </div>
      <Reader key={keyOf(reading)} ref={reader} component={reading} components={components} notices={notices} />
    </div>
  );
}

// ---------------------------------------------------------------- the lists

const keyOf = (c: Component) => [c.kind, c.name, c.version].join(' ');

const tableOf = (rows: Component[]) => ({ rows, rowKey: keyOf, dense: true, className: 'lic-table' });
const headerProps = { scope: 'col' };

const SOURCE: Column<Component> = {
  key: 'source',
  header: t('pages.licenses.col.source'),
  cell: (c) => <Source url={c.repository} />,
  headerProps,
};

const columnsOf = (onRead: (component: Component) => void): Column<Component>[] => [
  { key: 'component', header: t('pages.licenses.col.component'), cell: (c) => c.name, rowHeader: true, className: 'lic-name', headerProps },
  { key: 'version', header: t('pages.licenses.col.version'), cell: (c) => c.version || '–', className: 'mono lic-ver', headerProps },
  { key: 'licence', header: t('pages.licenses.col.licence'), cell: (c) => <Expression component={c} onRead={onRead} />, headerProps },
];

/** The licence's expression, and the way into the window when there is a text to show. */
function Expression({ component: c, onRead }: { component: Component; onRead: (component: Component) => void }) {
  if (!c.notices?.length) return <span>{c.license || '–'}</span>;
  return (
    <button type="button" className="lic-jump" onClick={() => onRead(c)}>
      {c.license || t('pages.licenses.see_text')}
      <Icon name="chevronRight" size={12} />
    </button>
  );
}

/** The host of a repository address, which is all of it worth reading in a table. */
function hostOf(url: string): string {
  return URL.canParse(url) ? new URL(url).host.replace(/^www\./, '') : url;
}

function Source({ url }: { url?: string | null }) {
  if (!url) return <span className="muted">–</span>;
  return (
    <a className="lic-src" href={url} target="_blank" rel="noopener noreferrer">
      {hostOf(url)}
      <Icon name="external" size={11} />
      <span className="sr-only">{` ${t('pages.licenses.new_tab')}`}</span>
    </a>
  );
}

// ---------------------------------------------------------------- the window

interface ReaderProps extends Licenses { component: Component; ref: Ref<HTMLDivElement> }

function Reader({ component, components, notices, ref }: ReaderProps) {
  const carried = component.notices ?? [];
  const [picked, setPicked] = useState(carried[0]);
  const notice = picked === undefined ? undefined : notices[picked];
  const text = useRef<HTMLPreElement>(null);
  useLayoutEffect(() => { text.current!.scrollTop = 0; }, [picked]);

  // Hundreds of crates ship the same MIT wording, so say whose text this also is.
  const others = components.filter((c) => c !== component && picked !== undefined && c.notices?.includes(picked)).length;

  return (
    <Card
      ref={ref}
      id="lic-view"
      className="lic-view"
      title={(
        <>
          <span className="lic-view-name">{component.name}</span>
          <span className="mono lic-view-ver">{component.version || ''}</span>
        </>
      )}
      sub={(
        <span>
          {component.license || t('pages.licenses.none_stated')}
          {component.repository && <> · <Source url={component.repository} /></>}
        </span>
      )}
      actions={(
        <div className="lic-tabs">
          {/* A crate under "MIT OR Apache-2.0" ships both files; the window switches between them. */}
          {carried.length > 1 && carried.map((i) => (
            <button key={i} type="button" className={cn('lic-tab', i === picked && 'is-on')} aria-pressed={i === picked} onClick={() => setPicked(i)}>
              {notices[i]!.file}
            </button>
          ))}
        </div>
      )}
    >
      <p className="fui-field__help lic-shared">
        {notice?.file}
        {notice && others > 0 && ` · ${t('pages.licenses.shared', { count: others })}`}
      </p>
      <pre ref={text} className="lic-body" tabIndex={0} aria-label={t('pages.licenses.text_aria')}>
        {notice ? notice.text : t('pages.licenses.no_file', { name: component.name })}
      </pre>
    </Card>
  );
}
