import { useCallback } from 'react';
import { ErrorState } from '@/components/ui/error';
import type { Chunks, Gap } from '@/lib/changelog-chunks';
import { t } from '@/lib/i18n';

/** The grey block where patch notes not yet told will be. Not FinUI's skeleton: that one says a view is still loading, and
 *  this stands in a page that has loaded. It is still until its own notes are on the way (`aria-busy`, app.css). */
export function ChangelogGap({ gap, chunks: { holdGap } }: { gap: Gap; chunks: Chunks }) {
  const hold = useCallback((el: HTMLElement | null) => holdGap(gap.key, el), [gap.key]);

  return (
    <div ref={hold} className="cl-gap" role="note" aria-label={t('changelog_text.more')} aria-busy={gap.busy || undefined}>
      {gap.error ? <ErrorState error={gap.error} onRetry={gap.retry} /> : (
        <>
          <span className="cl-gap-line" />
          <span className="cl-gap-block" />
        </>
      )}
    </div>
  );
}
