# FinStats demo

This branch is the demo site for [FinStats](https://github.com/finstats/finstats), served by GitHub Pages from the
branch itself (Settings → Pages → *Deploy from a branch*, `demo`, `/ (root)`) at <https://demo.finstats.no/>. There is
no server: it is plain HTML, CSS and JavaScript.

Everything in it is invented: the people (alex, maria, jonas, priya, sam, leo), the titles, the devices and the
addresses (`192.0.2.0/24`, `198.51.100.0/24` and `203.0.113.0/24` are reserved for documentation). It is the same
generated library FinStats' own test suite runs against.

## How it is made

Nothing here is edited by hand. `tools/demo/update.sh` in FinStats' repository writes the whole branch from a version
of FinStats (this one is {{VERSION}}, from commit `{{COMMIT}}`): it builds that version, starts it on the test suite's
invented library, walks every page of both layouts in a headless browser while it records every answer the API gives,
and commits the result here. Run it again to bring the demo up to a newer version.

## How it works

- `index.html` and `assets/` are FinStats' web app exactly as it ships. The demo adds three scripts to `<head>`
  (`data/meta.js`, `data/img.js` and `assets/js/demo.js`) and one stylesheet (`assets/demo.css`, the word "Demo"
  beside the name).
- `data/api/<path>/` holds the answers the running FinStats gave for that API path, one file per query string, and
  `_.json` lists them (a segment is written as a URL writes it, with `~` for `%`). `assets/js/demo.js` answers the
  app's requests from there: the very same query, or else the nearest one asked for the same ids. Anything that would
  change something is refused with a short message, and the live channel (`/api/live`) is refused at once, so the
  pages ask every few seconds instead, as they do behind a proxy that does not pass WebSockets on.
- The Activity list is answered in the browser from every play (`data/activity.json`), so its filters, sorting and
  pages all work. Search looks through `data/search.json`.
- The clock starts at the moment the answers were taken (`data/meta.js`) and runs on from there, so "last 30 days",
  "2 minutes ago" and what is playing now read as they did.
- `data/img/` holds the posters and portraits, and `data/img.js` says which address each one answers.
- `404.html` is a copy of `index.html`: GitHub Pages serves it for every address that is not a file, which is how
  `/items/…` opens straight onto a title.

This branch shares no history with `main` and is never merged into it.

## Licence

FinStats is GPL-3.0-only; see `LICENSE`. The fonts in `assets/fonts` are OFL-1.1, with their licences beside them.
