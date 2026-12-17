// Every FinMotion part FinStats wears. Apart from lib/morph.ts, so that a chart on a page without FinMotion does not bring them.

import { PARTS } from '@/components/motion/motion';
import { figures } from './figures';

/** What moves in FinStats: FinMotion's parts, with the figures of the tiles done our own way (figures.ts). */
export const MOVES = PARTS.map((part) => (part.name === figures.name ? figures : part));
