// The last word on addresses. A value from the API may end up as a link or a picture, and React puts what it is given
// in the page as it is: here an address is let through only when it is http(s) or relative, so `javascript:` from a
// server is never a link, whatever else guards the page. The few attributes Preact writes otherwise than React are put
// right here too. Imported once, before anything is drawn.

import { options } from 'preact';

const ADDRESS = new Set(['href', 'src', 'action', 'formaction', 'poster', 'xlinkhref', 'xlink:href']);
// A picture may also be a data: image, which runs no script; a link, a form or a frame never is.
const PICTURE = new Set(['src', 'poster']);

/** Read as the browser reads it, which drops controls and spaces from a scheme first. */
export function safeAddress(value: unknown, name: string): boolean {
  const plain = String(value).replace(/[\u0000- \u007f]/g, '');
  const scheme = /^([a-z][a-z0-9+.-]*):/i.exec(plain);
  return !scheme || /^https?$/i.test(scheme[1]!) || (PICTURE.has(name) && /^data:image\//i.test(plain));
}

/** Where Preact writes another attribute than React does for the same JSX. */
function asReactWrites(props: Record<string, unknown>): void {
  // In SVG names are case-sensitive, and `tabIndex` is none: the chart or the map could not be reached by keyboard.
  if ('tabIndex' in props) { props.tabindex = props.tabIndex; delete props.tabIndex; }
  // Off has to be said: without the attribute a browser checks the spelling of an address.
  if (props.spellCheck === false) props.spellCheck = 'false';
}

const before = options.vnode;
options.vnode = (vnode) => {
  if (typeof vnode.type === 'string') {
    const props = vnode.props as Record<string, unknown>;
    asReactWrites(props);
    for (const key in props) {
      const name = key.toLowerCase();
      if (name === 'srcdoc' || (ADDRESS.has(name) && props[key] != null && !safeAddress(props[key], name))) props[key] = undefined;
    }
  }
  before?.(vnode);
};
