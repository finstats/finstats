// FinMotion: drawer. A bottom sheet is held by its head: down it follows the finger and, let go past half its height or
// flicked, it goes; up it gives like a band. Let go, a spring takes it home from exactly where it was left.

import { play, ended } from '../../core/motion.js';
import { band, unband, letGo, speed } from './plan.js';

/** How far a sheet pulled up past its rest gives, at most. */
const GIVE = 120;

export const part = {
  name: 'drawer',
  selector: '.fui-drawer--bottom:not(.fui-drawer--held)',
  enhance(sheet) {
    const head = sheet.querySelector('.fui-modal__head');
    if (!head) return;
    head.classList.add('fm-drawer__grip');
    let y0 = null, dy = 0, moves = [];
    const where = (d) => (d > 0 ? d : band(d, GIVE));
    const hold = () => { sheet.style.translate = `0 ${where(dy)}px`; };
    const down = (e) => {
      if (e.button || e.target.closest('button, a, input')) return;
      const at = parseFloat(getComputedStyle(sheet).translate.split(' ')[1]) || 0;   // caught mid-spring: on from there
      sheet.getAnimations().forEach((a) => a.cancel());   // its entrance or a spring home: the finger has it now
      dy = at > 0 ? at : unband(at, GIVE); y0 = e.clientY - dy; moves = [{ y: e.clientY, t: e.timeStamp }];
      hold();
      try { head.setPointerCapture(e.pointerId); } catch {}
    };
    const move = (e) => {
      if (y0 == null) return;
      dy = e.clientY - y0;
      moves.push({ y: e.clientY, t: e.timeStamp });
      hold();
    };
    const up = (e) => {
      if (y0 == null) return;
      y0 = null;
      const from = where(dy); sheet.style.translate = '';
      if (!from) return;   // only pressed
      // A touch the browser took (pointercancel) is nobody letting go: home.
      const away = e.type !== 'pointercancel' && letGo(dy, sheet.offsetHeight, speed(moves, e.timeStamp)) === 'close';
      // Away is FinUI's own close (its ×), once the sheet has gone; home is a spring from where it was let go.
      if (away) ended(play(sheet, [{ translate: `0 ${from}px` }, { translate: '0 100%' }], 'glide', { leaving: true })).then(() => { const x = sheet.querySelector('.fui-modal__close'); if (x) x.click(); });
      else play(sheet, [{ translate: `0 ${from}px` }, { translate: '0 0' }], 'drift', { fill: 'none' });
    };
    head.addEventListener('pointerdown', down); head.addEventListener('pointermove', move);
    head.addEventListener('pointerup', up); head.addEventListener('pointercancel', up);
    return () => { head.removeEventListener('pointerdown', down); head.removeEventListener('pointermove', move); head.removeEventListener('pointerup', up); head.removeEventListener('pointercancel', up); };
  },
};
