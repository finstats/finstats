// A custom property in a style: `style={{ '--i': 3 }}`. app.css works staggers, sizes and turns out from them.

import 'react';

declare module 'react' {
  interface CSSProperties {
    [property: `--${string}`]: string | number | undefined;
  }
}
