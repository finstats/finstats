import { useEffect, useState } from 'react';
import { t } from '@/lib/i18n';
import type { World } from '@/components/world-map/geometry';

let asked: Promise<World> | null = null;

/** Once for as long as the tab is open; a failure is not kept. */
function loadWorld(): Promise<World> {
  asked ??= fetch('/assets/geo/world.json')
    .then((answer) => {
      if (!answer.ok) throw new Error(t('worldmap.load_failed'));
      return answer.json();
    })
    .catch((error) => {
      asked = null;
      throw error;
    });
  return asked;
}

/** The outlines of the world, once they are here. */
export function useWorld(): { world: World | null; error: string } {
  const [world, setWorld] = useState<World | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    let gone = false;
    loadWorld().then(
      (loaded) => { if (!gone) setWorld(loaded); },
      (e: Error) => { if (!gone) setError(e.message || t('worldmap.load_failed')); },
    );
    return () => { gone = true; };
  }, []);
  return { world, error };
}
