// What the libraries are made of: their files, not their plays, so the page's range says nothing about it. It has a
// picker of its own, whose choice is in the address (`?libraries=a,b`). A library's own page starts on that library;
// there, every library at once is spelt `all`, and the page's own library is no `libraries` at all.

import { useEffect, useState } from 'react';
import { Combobox, type ComboboxOption } from '@/components/ui/combobox';
import { SkeletonCard, SkeletonTiles } from '@/components/ui/skeleton';
import { LibraryInsights, libraryInsightsTitle } from '@/components/cards';
import { api, soft } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { useSignal } from '@/lib/hooks';
import { lang, t } from '@/lib/i18n';
import { changeQuery } from '@/lib/scope';
import { type Library, removedLast } from './library';

/** The libraries picked, separated by commas; '' is every library. */
export function pickedLibraries(query: URLSearchParams, own = ''): string {
  const asked = query.get('libraries') ?? own;
  return asked === 'all' ? '' : asked;
}

function inAddress(picked: string, own: string): string | null {
  if (picked === own) return null;
  return picked || 'all';
}

export const loadMakeUp = (libraries: string, signal: AbortSignal) =>
  soft(api.get('/library/insights', libraries ? { library_id: libraries } : null, { signal }));

export function MakeUp({ query, own = '' }: { query: URLSearchParams; own?: string }) {
  const [picked, setPicked] = useState(() => pickedLibraries(query, own));
  const view = useData((signal) => loadMakeUp(picked, signal), [picked]);
  const onPick = (libraries: string) => {
    changeQuery({ libraries: inAddress(libraries, own) });
    setPicked(libraries);
  };

  // The heading and the picker stay while the cards under them change, so ticking several keeps the list open. An older
  // server, or an answer that failed, has nothing to say: then the whole section goes.
  return (
    <section className="subsection stack" hidden={view.data === null}>
      <div className="makeup-head">
        <div>
          <h2 className="subsection-title">{libraryInsightsTitle(picked.split(',').filter(Boolean).length)}</h2>
          <p className="subsection-sub">{t('widgets.library.about_files')}</p>
        </div>
        <LibraryPicker value={picked} onChange={onPick} />
      </div>
      <DataView view={view} className="makeup" skeleton={<MakeUpSkeleton />}>
        {(insights) => <LibraryInsights insights={insights} />}
      </DataView>
    </section>
  );
}

function LibraryPicker({ value, onChange }: { value: string; onChange: (libraries: string) => void }) {
  const signal = useSignal();
  const [libraries, setLibraries] = useState<ComboboxOption[]>();
  useEffect(() => {
    api.get('/libraries', { days: 0 }, { signal }).then(
      (answer) => setLibraries(options(answer.libraries || [])),
      () => {},   // without the list there is still "All libraries"
    );
  }, []);
  return (
    <Combobox
      multiple
      iconName="library"
      label={t('widgets.library.pick_label')}
      allLabel={t('widgets.library.all_libraries')}
      placeholder={t('widgets.library.all_libraries')}
      options={libraries}
      value={value}
      onChange={onChange}
    />
  );
}

/** A library Jellyfin no longer lists still has a page of its own, so it is here too, last, and said to be removed. */
const options = (libraries: Library[]): ComboboxOption[] =>
  libraries
    .toSorted((a, b) => removedLast(a, b) || a.name.localeCompare(b.name, lang()))
    .map(({ id, name, removed }) => ({
      value: id,
      label: removed ? `${name} · ${t('pages.libraries.removed')}` : name,
    }));

function MakeUpSkeleton() {
  return (
    <>
      <SkeletonTiles three count={3} />
      <div className="grid-3">
        <SkeletonCard rows={4} />
        <SkeletonCard rows={4} />
        <SkeletonCard rows={4} />
      </div>
    </>
  );
}
