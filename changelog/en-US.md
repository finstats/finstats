# Patch notes

Everything that changed in FinStats, newest first. This file is compiled into the
binary and is what the **Patch notes** tab in the app shows.

Format: `## [version] - date`, or `## [version] - first day to release day` for a release made
over several days, then `### Added`, `### Changed`, `### Security`, `### Performance`, `### Stability`,
`### Fixed` or `### Removed` with one bullet per change. Security is something somebody could have
misused, Performance something that got quicker or lighter, Stability something that can no longer
crash, halt, leak or lose data, Fixed something that gave a wrong answer. An `x.y.0` release carries a short title line under its heading: that title is what
the app uses as the headline of the whole series.

## [2.5.0] - 2026-12-14

FinUI in TypeScript, improved API + MCP server

### Added
- **FinUI is TypeScript now**: the components FinStats is built from were rewritten as React components in strict TypeScript, and so were FinMotion, which moves them, and every page of FinStats. It looks as it did, and the preset you chose keeps its code. Building something of your own? They are yours to copy at `finui.finstats.no`, and the documentation has an example of every one.
- **Permissions for API keys**: a key opens only what you choose for it, one line at a time: Activity, Library, Tasks, Backups and twenty more, each to read or, where there is something to change, to edit. Choose whether it reads your own data or everybody's, which addresses it may be used from, and when it starts and ends. Begin with a template (a calendar, a dashboard, an AI assistant, a backup script) or with nothing, and see it all in plain words before the key is made. A key never does more than you may yourself.
- **Change or roll a key**: a key can be changed after it is made. Rolling it gives the same key a new secret, and the old one stops at once.
- **MCP server**: an AI assistant can answer questions about what is watched here, at `/mcp`, with one of your API keys. It is given only the tools that key opens. Settings → API and MCP has the address and what to paste into the assistant. What the assistant reads goes to the company behind it.
- **Sign in with Quick Connect**: the sign-in page shows a code, you approve it in Jellyfin where you are signed in already, and no password is typed. It is offered where Jellyfin has Quick Connect switched on.
- **The API describes itself**: `/api/openapi.json` lists every endpoint with the permission it takes, and `/api/keys/verify` tells a key what it may do.
- **Templates of your own for API keys**: *Save as template…* keeps a key's permissions and whose data under a name, and it stands under *Your templates* when you make a key, beside the ones FinStats comes with.
- **Export and import a key's permissions**: what a key may do as a few lines of JSON to copy or download, never the key itself. *Import permissions* fills in the form from one, and nothing is made until you have looked it over.
- **A screen while the database updates**: when an update changes the structure of the database, every page shows how far it is, step by step, with the time left, and FinStats opens by itself when it is done. Until now nothing answered while that ran.
- **Any days you like**: beside 7d, 30d, 90d, 1y and All, *Custom* opens a calendar with a slider over your whole history. Type the first and the last day, press them or drag to them, and *Apply*; the ranges you used last are kept there. It is compared with as many days right before, and the address holds it, so a link shows the same days.

### Changed
- Settings → API keys is now API and MCP. The keys you have keep working as before, with two exceptions: taking down somebody's public profile and bringing a backup back from the trash now take a signed-in browser.
- For scripts that read `/api/keys`: `scope` is gone, and `permissions` and `people` say what a key opens.
- **A new, future-proof structure for the database**: the first start of 2.5.0 moves every play, title and account to it, once. A copy of the database is taken first, as before every update, and the update is all or nothing: stopped half way, the database is as it was. Four million plays took about a minute on a fast disk. It needs free room of about the size of the database and a tenth more, and says so before it touches anything when there is less.
- For scripts that read the API: the ids of people, titles, libraries and cast now begin with `1:` (`1:c41d77aa…`). An id without it is still accepted wherever one is asked for, so saved links and scripts keep working.
- A backup made by 2.5.0 cannot be restored by an older FinStats. A backup from an older FinStats restores as before.
- **Another range moves the page into it**: the columns of a chart slide to their new places, numbers roll while their letters stay steady, and the page no longer dims while it loads.

### Performance
- Pages open with less to load: the dashboard fetches about half the JavaScript it did, in a seventh of the files, and the *Tautulli-style* layout less than half.
- Recap cards and the ZIP of them are drawn sooner: they no longer read the data of the full-screen story, which no card shows.
- A library read, an import and a restore no longer rewrite every play whose title is not in the library, so the database is locked for a shorter time on a large history.
- *Streams at once* needs an eighth of the memory on a large history.
- FinUI's and FinMotion's files, a preset's stylesheet and the Patch notes cost far less to answer.
- Patch notes no longer load and draw every release at once, which had grown to 150 KB and 8,000 elements on the page: it opens on the newest releases and fetches older ones as you scroll to them or pick one from the list of versions. The address names the version you are reading (`/changelog#v2.3.0`), so a link, a reload and Back return to it. `GET /api/changelog` answers the two newest releases with a list of every version, and takes `from` and `limit` for the rest.
- The copy taken before an update is quicker, most of all on a hard disk: the database's file is copied as it stands, and where the disk can share the data between two files (Btrfs, XFS) it takes no time and no room.
- The other ranges of a page are fetched while you look at the first, so pressing one shows it at once.

### Stability
- FinStats no longer keeps one processor core busy for up to an hour after a connection went down, came back and went down again.
- A restore that was interrupted and run again now brings the pause and seek timelines of the plays the first run had written.
- A backup with an impossible season or episode number is restored without that number and no longer stops at its last step, and a timeline no longer fails on such numbers.
- A settings save whose connection dropped is no longer half applied: the page showed the old values until a restart.
- A background loop that crashes is logged and started again, where it stayed down until a restart.
- After a paused play was abandoned, FinStats could ask Jellyfin for sessions about once a second for several minutes with nothing playing. It stays idle now.
- A slow Jellyfin is no longer asked for its jobs by every open Server page at once, and a Sonarr or Radarr that hangs no longer holds up *ready to watch*.
- Picking up a new geolocation database no longer stalls the server on a single-core machine, and a finished download is no longer discarded when the scheduler looks at the same moment.
- Cards are drawn two at a time, one for published links, also when the request for one is abandoned, and a card drawn is kept for the next request.
- While something plays, Jellyfin is asked once a second again. After hours with nothing playing it could be asked twice, until a limit left gaps in which a pause or a skip was noticed late.
- A play that has ended is no longer said to start and stop again several times in a row, which an old list from Jellyfin could cause.

### Fixed
- A service that came back twice in quick succession could be left with *not answering* as its last notification.
- *Jellyfin is answering again* is sent when FinStats was restarted during the outage, and no notice is sent about a connection that has been removed.
- The notification history shows as many events as asked for when there are more than four destinations.
- An email is no longer sent twice when the mail server is slow to close the connection.
- Now playing follows the streams during a long import or restore, where it stood still until the database could be written again.
- An import, a restore or a deleted play is no longer reported as failed when only working out who watched together afterwards failed, and a deleted play is always in the audit log.
- A Streamystats import that runs out of room says so, not that the file is no Streamystats backup, and a session with an impossible date no longer adds its person.
- The download history is read again after a mass rename in Sonarr or a long stop, and no longer fails on impossible sizes.
- The download queue empties when the last Sonarr or Radarr is removed, and a title asked for again after it was deleted is looked at again within a quarter of an hour.
- The *Recently added* shelf no longer fails for everyone when one file carries a date in the far future.
- An imported episode play keeps its season when the library has no numbers for it.
- *Fetch missing portraits* says *not answered* for people Jellyfin could not be read for, where it said *none to find*.
- A new API key's first use is written to the audit log once, also when its first requests arrive together.
- A manager whose save or job was refused no longer has to wait a minute to try again.
- In Settings, *Try again* works after the settings failed to load, *Unlinked media* says when its list could not be read instead of that everything is linked, and a page whose files did not arrive offers to load again.
- A published profile no longer lists a title with no name as an empty line.
- A page no longer shifts when its numbers arrive: what stands in for tiles, headers and *Now playing* while they load has the size of what comes, and *Now playing* no longer looks as if somebody were playing when nobody is.
- *Downloading now* on the dashboard no longer blinks when the range is changed.
- The recap's story says *so far* while the year is not over, and the results on *Jobs* and *Audit* are green, yellow or red, as both were meant to.

## [2.4.1] - 2026-12-14

### Changed
- Patch notes on a phone: a bar stays at the top with the version you are reading, arrows to the next one, and the list of them all when you tap it. Each kind of change is named once, over its notes.
- Settings → Appearance says what a FinUI preset is for: design your own look on the FinUI website, copy its code and paste it.
- Settings: API keys and Public profile have icons of their own, a key and a globe, and Unlinked media a broken link. All three had the same one.

### Fixed
- The phone menu stays when you drag it down a little and let go. It closes when you flick it down, or drag it past half its height.
- On a phone, dragging the menu up no longer shows the page underneath it: the menu's own color fills the space.
- On a phone, the list of a filter (users, play methods, trackers) opens inside the screen. It could run off the right edge and make the whole page scroll sideways.
- On a small phone, the buttons under an opened show, beside a backup and of a new connection go on a second line instead of off the screen.
- On a phone, the line under the tab you are on is as wide as the tab.
- Signing in no longer interrupts the recording: Jellyfin closed the connection FinStats listens on at every sign-in, and what is playing was asked for on a timer for up to half a minute.
- Busiest moments: a play left paused, or never ended, from one evening into the next no longer makes the two one.

### Removed
- The date library `chrono` 0.4.45: its developers have stopped maintaining it (RUSTSEC-2026-0543). FinStats now works out dates and time zones with `jiff` 1.1.1, which they recommend instead. The dates and statistics you see stay the same.

## [2.4.0] - 2026-12-05 to 2026-12-14

Your year, played

### Added
- **Play your year**: the recap is now also a story you watch full screen, one idea at a time, over a moving backdrop: the first thing you watched, the hours counting up, your biggest month, how old your titles are, your viewing personality on a spinning cube, a countdown of your top shows that dives into a wall of your posters, a stack of films to flip through, your top actors as trading cards out of a foil pack you slide to tear open (tilt the cards, turn them over), the shows you discovered, your records, a time machine through the years before, and a card to save at the end. Your show, film and actor of the year stay dark until they are told. Nothing moves on by itself: tap or swipe when you are ready; on a computer, the arrows, a click or the keyboard.
- **Theme songs under it**: each slide plays its title's own theme song where Jellyfin has one, through FinStats from your own server, and a quiet score of its own where it has none. The volume is in the corner, and your browser remembers it.
- **On a phone and on a computer alike**: a phone stacks each slide like a story; a wider screen lays the same scenes out side by side, larger. Every slide fits the screen, and with the phone on its side the picture stands beside the words.
- **Save the card**: the last slide's summary as a picture, shared from a phone or downloaded from a computer. Like every card FinStats draws, it names nobody.
- **Fetch missing portraits**: a job under Settings → Tasks that asks Jellyfin to download a picture for every actor and director in your libraries who has none, for servers that never attached one to people saved long ago. Only an administrator can run it, and it is the only thing FinStats ever changes in Jellyfin.
- **Everybody in one place**: a new People page lists every actor and director in your libraries, with their portraits, searched by name, sorted by name or by how many titles they are in, and narrowed to actors or directors. Each one leads to their own page, as before. Like everything else, it shows only the people in titles Jellyfin lets you see.
- **The language a title was made in**: a title's page names its original language beside its audio and subtitles, and the Playback page shows how much was watched in the original language and how much in another. Jellyfin says it from version 12; the first library read after the update brings it. A play whose title or audio track names no language is left out rather than guessed.

### Security
- A line break or another control character in a name or an error from Jellyfin or a service could still write a line of its own in FinStats' log. Every line of the log is now escaped as it is written.
- Behind a reverse proxy that does not say whose request it passes on (nginx without `X-Forwarded-For`), everybody counted as being at home. People Jellyfin keeps to the home network are refused there now, and the log says what the proxy leaves out.
- Behind a proxy that calls the live connection `wss` (Traefik does), FinStats counts it as https: a plain session cookie, which a neighboring name can set, is no longer taken there.
- Nobody can find out which names exist by trying to sign in: how quickly a sign-in was refused told it, and so did being told to wait after many tries. A name that exists and one that does not now get the same words at the same pace.
- An API key could put every schedule back to the standard one, and remove the connection to Sonarr, Radarr or Seerr. Both need a signed-in browser now.
- Somebody disabled in Jellyfin while they were signing in got back in until the users were read again.
- One account with an enormous play queue could stop everybody's plays from being recorded, and one message from a faulty or hostile Jellyfin could fill the memory.
- Two dependencies with advisories published in December are updated: lettre 0.11.24 → 0.11.26 (mail) and serde_json 1.0.154 → 1.0.157.
- A Tautulli backup made for it could keep the import busy for hours, or take gigabytes of memory on the upload alone. It is read a viewing at a time, for ten minutes at most, and one that names more people than any server has is refused.
- A title in an imported file with a vast list of track languages could keep every play from being recorded for minutes, and one with a vast list of genres could make a page take gigabytes. A title keeps at most 64 languages and, from an import, 32 genres.
- What an import keeps aside on disk while it reads a file stops at 4 GB.
- A destination that answered slowly could hold up everybody's notifications for minutes, security alerts included. No destination waits for another now, and an alert goes before the rest of its own queue.
- An impossible-travel or new-country alert could wait up to five minutes before it was sent. It goes out at once.
- An alert whose message could not be queued was never sent. It is found again at the next check.
- A faulty or hostile Seerr, Sonarr or Radarr could fill the memory and the disk with very long names. What they send is cut where it is read.
- A download's error could show an address on your network to people who may only see the queue. Addresses that are not written as links are hidden as well.
- A watchlist entry could say that a title hidden from its owner in Jellyfin was in the library, with its name and year. Entries now learn only what their owner may see.
- A show's page listed episodes Jellyfin hides from you, and marking one as seen could open a hidden show. Both now follow Jellyfin, and so do a show's episode count and size.

### Stability
- **A long play queue no longer stops the recording**: Jellyfin 10.10 and 10.11 send everything a player has queued with every reading, and one long queue was more than FinStats would read, for everybody.
- A read of Jellyfin's activity log that failed part way left a gap that was never filled, sign-ins included. It begins again where it began. After Jellyfin is installed anew, its new entries are kept too.
- One library or one person Jellyfin cannot answer for no longer stops the read for all the others.
- A clock set back during a library read no longer marks the whole library as removed.
- **Two titles with the same Plex number keep their own plays**: a Plex library that was built again reuses its numbers, and a Tautulli import then put both titles' plays on one of them. Each play now goes to its own title, and Unlinked media lists and links them apart. Plays that were already put on the wrong title stay there.
- A second Tautulli's plays, or those of one installed again, were skipped as already present when their numbers matched the first one's. They are imported now.
- A title with an enormous list of genres can no longer fill the memory when the Graphs page is opened.

### Fixed
- The live connection to Jellyfin 12 could not fall back when something between the two refused its usual way of signing in: the second way used a form of the key that Jellyfin 12 no longer takes.
- A stream converted because the app cannot rotate the picture, a reason new in Jellyfin 12, is named in your language like every other reason.
- A player that loses power no longer counts the five to ten minutes Jellyfin goes on reporting it.
- A paused play that was left alone no longer starts and stops over and over, and a transcoded play continued after a break is still a transcode.
- Signing in and saving work behind two proxies where the outer one has the certificate, and behind one that passes the port on.
- Live updates work over https behind Traefik: they were refused there, and pages asked again on a timer instead.
- Importing again with a Plex user wired to the right person brings that person the plays. The import then offers to move those the wrong wire brought to the trash.
- Part of an evening FinStats had recorded as one play could be imported beside it and counted twice.
- An import says how many plays really came in. Plays found to be here already, once matched to their title, were counted as imported, and rows nobody could read as already present.
- The wiring board counts the viewings an import brings.
- A Streamystats play without an end was dated too early, by its own length.
- An old episode from a Jellystat backup no longer shows beside the real one until the next library read.
- A request for some of a show's seasons now becomes available, and is announced, when those seasons are there. It used to wait for every season there is.
- A later season of a show you already had counted as arrived the moment it was asked for, and was never announced.
- A request whose title was deleted later no longer comes back as open. It is shown as gone and keeps the day it arrived.
- One trip is one alert, also when the sign-in before it is read later.
- Failed sign-ins on your own account reach your own notification destination.
- A country FinStats knows without a place in it can be reported as new.
- A removed destination could stay in memory and keep others from being told, until a restart.
- With a full disk the same message could be sent again and again.
- One download or request dated in the future stopped newer ones from being read.
- Pointing a connection at another server while it was being read kept the old server's history.
- Saving a connection or destination no longer undoes a change made meanwhile.
- A mail server given as an IPv6 address can be reached.
- An outage is told once an hour at most instead of once a day, and the last message about a service is always true: one that stops again within the hour is told when the hour is over, if it still does not answer.
- A Tautulli viewing that was continued after you imported it gets the time since when you import again.
- A season that comes week by week is announced when the whole request is there.
- The Pipeline page counts a title that was deleted later as arrived, as the recap does.
- On the server's year, two people watching the same film counted as a rewatch. Only a person coming back to a title does now.
- Searching Activity for somebody who was renamed finds them by the name shown.
- "Marked played in Jellyfin" no longer lists people who only made the title a favorite.
- The busiest-streams chart counts a stream on every day it runs through, and leaves out plays from Tautulli, which can span weeks.
- The comparison with the period before, and the oldest month of "Added per month", begin at local midnight.
- Sorting by "Last played" or "Last run" works when somebody has never played or a job has never run.
- Emptying the last page of a list goes to the page before it instead of saying nothing is left.
- The watchlist page follows changes made in the search; History in the Tautulli-style layout keeps its filters after Back.
- Filters and sorting used with the keyboard keep the focus, and Esc leads to the right page after Back.
- Removing two triggers quickly removes both.

## [2.3.3] - 2026-12-01

### Security
- A notification destination whose mail server answered in a way the mail library could not take stopped every notification, for everybody, until FinStats was restarted. Each send now runs on its own, and what goes wrong in it is that delivery's failure alone.
- Dependencies with advisories published since 2.3.2 are updated: lettre 0.11.23 → 0.11.24 (mail), rustls 0.23.45 → 0.23.46, rustls-webpki 0.103.15 → 0.103.17, webpki-roots 1.0.9 → 1.0.12, url 2.5.8 → 2.5.9, tokio 1.53.1 → 1.54.1, libsqlite3-sys 0.38.2 → 0.40.0, and SQLite 3.54.1.
- A carriage return in a title or a device name could end a notification e-mail early on some mail servers. Every line of a letter now ends the same way.
- A few addresses, or one IPv6 network, could hold every connection open and keep everybody else out. The /64s of one IPv6 /48 hold at most 128 together, and when no connection is left the oldest one of the address holding the most closes once it is between requests.
- An answer from Jellyfin is read within a budget of values as well as bytes, so a compressed answer that unpacks into millions of values is an error rather than gigabytes of memory.
- A poster that claims more than 4,096 pixels a side is left off a shareable card instead of being drawn.
- The live channel holds each connection to 20 messages a second, and answers what a page asks for at most once a second.
- An imported file could make a page of History take gigabytes of memory. A play keeps only short values of its transcode, and a page of plays no longer reads it.
- A Tautulli import reads only the wired people's films and episodes from the backup, so its memory follows what is imported, not the size of the file.
- Imported titles FinStats could not place could make every start and every library read take minutes. Relinking reads each type's titles once.
- A Tautulli backup whose board could not be drawn stayed in the data folder, Plex tokens and all. It is deleted at once, and a user row with no id is left off the board.
- A restore with its settings no longer takes the file's triggers for backups, the location download or the user and activity reads, holds only each person's grants, each once, and finds an audit row's double through an index on a second restore.
- After a failed users read, or in the first minute after setup, a name nobody holds could be put to Jellyfin. Once the users have been read, it never is.
- While Jellyfin cannot be reached, every name gets the same answer to a sign-in, at the same time. A known name was answered at once and an invented one later.
- `X-Forwarded-Proto: https` is believed from any proxy when FinStats chooses which session cookie to take, since it only makes that rule stricter: behind a proxy not named in `FINSTATS_TRUST_PROXY`, a plain cookie set from a neighboring name was still taken.
- An API key can no longer resolve a single security alert: like resolving them all, it needs a signed-in browser.
- A name from Jellyfin with a line break in it could write a line of its own into the log. Control characters are written as escapes.

### Changed
- Every dependency is at its newest version, among them reqwest 0.13, rusqlite 0.43, tower-http 0.7, rand 0.10, sha2 0.11, maxminddb 0.33 and resvg 0.50. The image runs on Alpine 3.24 and trusts the system's certificate authorities, so one added to the container is trusted too.

### Stability
- An image built on a warm build cache could ship an empty program. The build now always compiles FinStats itself and checks the version it reports.

### Removed
- The QUIC libraries `quinn`, `quinn-proto` and `quinn-udp`, which FinStats never used, are no longer among its dependencies.

## [2.3.2] - 2026-11-20

### Security
- **zlib 1.4 in the image**, against CVE-2026-4738. The image now takes every Alpine security fix when it is built, even when the Alpine it is built on is older than the fix.

## [2.3.1] - 2026-10-26 to 2026-10-30

### Security
- **Setup asks for a one-time code**: until it is set up, FinStats writes a code to its log when it starts (`docker logs finstats`), and the wizard asks for it before it tests an address or sets anything up. Whoever reached the port first could otherwise point FinStats at a Jellyfin of their own and be its administrator, or use the test to look around the network.
- **Library access follows Jellyfin**: each person sees only the libraries Jellyfin opens to them, and in them only the titles Jellyfin lists for them under their rating limit, tags and unrated rules, in library pages, search, cast, pictures, Recently added, the watchlist, Coming up, the calendar feed and notifications of new titles. Every signed-in person could browse every library.
- A link could send somebody from the welcome to another site straight after they signed in. Only FinStats' own pages are followed now.
- The server log and the failed sign-ins in the insights gave everybody's sign-in addresses and activity to anybody with *see the server*. Somebody else's lines need *see everyone's activity* and an address *see network details*, as everywhere else.
- A personal notification destination could reach the local network through a name that answered differently the second time it was looked up. It is connected to at the address that was checked, more ranges that never reach the internet count as local, the household's own public address is refused too, and a name that cannot be looked up is refused in the same words as a local one.
- Behind a proxy that adds an `X-Forwarded-For` line of its own, or from an IPv6 network, every sign-in attempt could come from a new address and the limit never applied. An IPv6 /48 now gets 50 tries in five minutes, a full limit refuses a new address rather than forgetting an old one, the whole server stops at 60 failures a minute, and a failed sign-in is audited once per address and window.
- `FINSTATS_TRUST_PROXY` names the proxies (addresses or ranges) whose `X-Forwarded-For`, `X-Forwarded-Host` and `X-Forwarded-Proto` are believed, and `1` or `true` now believes only a peer on loopback or a private network. Turned on, any peer could choose its own address; left off behind a proxy, ten wrong guesses locked everyone out.
- Once the users have been read, a sign-in for a name that is unknown, disabled, removed or not let into FinStats is answered as a wrong password without asking Jellyfin, and no sooner than Jellyfin would have answered. Such names could lock Jellyfin accounts, get around Jellyfin's rule on remote access, or hide behind FinStats' address.
- Somebody Jellyfin keeps to the home network (*Allow remote connections* off) signs in to FinStats only from there, since Jellyfin judged the switch on FinStats' own address, and a users read that does not say whether somebody is disabled keeps them out.
- A session cookie is marked Secure whenever the page signing in is on https, also behind a proxy that does not say so.
- A sign-in that works no longer forgives the guesses before it. On https the session cookie is a `__Host-` cookie that a site on a neighboring name cannot replace and is taken under no other name, and a sign-out ends every session the browser sent.
- Only a calendar key opens the calendar feed from its address; any other key goes in the header.
- An API key can no longer grant permissions, change who gets in or what is public, restore a backup, or add, change or test a service or a notification destination: each outlasts the key, so it needs a signed-in browser.
- Every answer carries `Cross-Origin-Opener-Policy: same-origin` and a `Permissions-Policy`, API answers carry `Cross-Origin-Resource-Policy: same-origin` and are `no-store` unless they say otherwise, and the CSP no longer allows `blob:` pictures. A page that opened FinStats could later turn its tab into a sign-in page of its own.
- Where FinStats knows the scheme it is reached by (a trusted proxy's `X-Forwarded-Proto`, or the public address), a write from another scheme is refused as cross-site.
- `/auth/me`, a title's page and Library health link into Jellyfin at its public address; the address FinStats itself reads Jellyfin at goes to administrators only.
- A picture is fetched from Jellyfin only for something FinStats has, a published profile's posters and cards included, so no other library's pictures can be asked for by id.
- A private tracker's keys are blanked from the download queue's errors too, by their shape as well as their name, and somebody with only *see what is downloading* is told which service failed and how, never its internal address or where it redirects.
- The Server page names a device's last user only with *see everyone's activity*, and Unlinked media needs it as well as *manage FinStats*. Without it, the Tasks section counts only one's own plays and streams, a removed library is listed by one's own plays, and a waiting Tautulli board cannot be cancelled.
- The settings show the public-address service by its host alone and Jellyfin's address and the data folder to administrators only, and a title the library lost is described only from plays the reader may see.
- A Tautulli backup whose tables were not plain tables could keep every other write waiting until FinStats was restarted. Such a file is refused, and SQLite reads the backup defensively.
- An upload past 4 GB is refused, and a zipped Tautulli backup is unpacked no further than the size it claims; either could fill the disk FinStats' own database is on.
- An answer from Jellyfin, Sonarr, Radarr, Seerr, the public-address lookup or the GeoIP download is read no further than the most it may be, counted after unpacking.
- Any Jellyfin user could stop FinStats recording plays for everybody by reporting thousands of short plays of one title. Working out who watched together now takes one pass and holds no lock while it works.
- Plays kept back to back, or one title played in rotation from device after device, no longer join strangers into one group, and somebody who may see only themselves is told only of the people their own play ran beside, for the time it did.
- A link could still send somebody from the welcome to another site after signing in, through a path such as `/.//`.
- A manager can no longer change how many backups are kept or how often they are written, the merge window (now an hour at most) or when users, the activity log and backups are read, and a manager's backups never push an administrator's out; home addresses and the travel rules need what the alerts need, and importing history needs *see everyone's activity* too.
- A saved key, token or password goes only to the server it was saved for, and a notification destination is made or changed only when signed in, never with an API key. An administrator may switch off or remove somebody else's personal destination, but not move it, switch its certificate checks off or read its ntfy topic or Pushover user key.
- Discord and Slack webhooks must be `https`, since their address is their token.
- A flood of failed sign-ins can no longer hide a real one or bury the alerts: names that are no account make one notice a quarter of an hour that names nobody, alerts go out first, and Slack and Discord show what a message says as text and ping nobody.
- The recap's rank, Capacity, a notification and a published profile tell no more than the pages do: no rank or share of everybody's time to somebody who may see only themselves, busy moments only as days of three streams or more without *see everyone's activity*, no failed job or connection to somebody who may not manage FinStats, and a public profile changes once a day.
- A Tautulli backup with a generated column is refused, and a picture is fetched for an imported play only once the library has its title.
- A restore never opens FinStats wider than it is: settings come back only when asked, sign-in, permissions and public profiles become what both this install and the backup allow, and the public addresses stay this install's. `finstats restore <file>` brings back the history only, as the page does, and the settings too with `--with-settings`.
- A restore of the history alone no longer brings back home addresses, muted alerts, audit entries that pass for this install's own or located titles the library lacks, and no restore brings back plays, log rows or devices dated before 1990 or past tomorrow. A restored play counts as imported whatever source it claims, so a restart never continues it.
- The data folder is FinStats' own user's alone (0700, its files 0600, `umask 077` in the image). FinStats refuses to run as root over a data folder another user owns and names the `docker exec -u` to use, and the entrypoint changes the owner only of the folder and FinStats' own entries.
- A destination's name may hold no control characters, and the name of a device, a person or a title can no longer forge a line in the log.
- A link's route parameter can no longer reach another API path than its page's own, and FinUI's element builder sets an address only when it is http(s) or relative, never `srcdoc`.
- Search, published profiles and work started by hand can no longer keep FinStats busy: a search stops at 200 characters, a profile is kept per language, cards wait in a short queue, and a job, the address lookup, the location database download and a test message start only so often however they are asked for, test messages counted per sender. Fetching the location database also needs what reading the Security page needs.
- A request's body must keep coming once its first 15 seconds are over, an answer nobody reads is given up after 30 seconds, and one public address holds at most 64 connections, while trusted proxies, even at public addresses, and addresses on this machine or a private network are exempt. A few hundred requests that never sent their body could keep FinStats from answering anybody.
- A mail server is read no further than any reply could be (1 MB over a whole letter), and a test message stops after as long as a queued one may take. A server that never ended a line could make FinStats hold more and more memory until it was stopped.
- A library read is judged against the titles reads have stored, not those an import brought, and a Jellystat title in a library already read comes in as gone. An import of invented titles could make every library read halt FinStats, at every start.
- The server-wide limit of 60 failed sign-ins a minute counts only attempts put to Jellyfin, those still waiting on its answer included. Names FinStats turned down itself let anybody with a few addresses stop everybody signing in, and many guesses sent at once all reached Jellyfin.
- Somebody Jellyfin keeps to the home network is kept there on every request, their session and keys included, not only when they sign in; home is a private network or the household's looked-up public address, never an address typed in as home, and behind a proxy `FINSTATS_TRUST_PROXY` does not name they are kept out. A cookie or key taken out of the house opened everything from anywhere, and a manager could open the house to an address of their choosing.
- An API key can no longer switch off what would notice it being misused, or the backups that would undo what it did: how many backups are kept and how often, the merge window, home addresses and travel rules, the users, activity-log and backup schedules, muting or resolving every alert, a backup into the trash, or removing a notification destination. Each outlasted the key once it was revoked.
- Sonarr's and Radarr's posters, and a watchlist's next episode, follow library access too: a show Jellyfin hides from somebody has neither poster nor date for them. Counting the services' ids told which hidden shows were coming, and a list named a hidden show's next episode.
- The recap's Together chapter names only the people whose play ran beside your own, as the Together page does. A group joined through somebody else named people your play never met.
- A Jellystat or Streamystats import reads its whole file before it takes the database's write lock, and then writes only the rows it keeps. Read under the lock, a file of a few real rows and gigabytes of anything else kept every other write waiting, plays and sign-ins included.
- A restore holds one grant per person, for no more people than a household many times over, and checks an audit entry for a double without reading every entry it has just written. A crafted backup could hold memory and the database's write lock longer and longer as it was restored.
- A restore with its settings switches on the public-address lookup and the location database download only where this install has them on too, and never keeps fewer backups or writes them less often than this install does. A backup that kept one could have the next run remove every other.
- A file size no disk could hold is read as no size, and sizes are added up so that no total can overflow. One imported size made the library pages answer an error for good.
- Once FinStats knows it is reached by https (asked for at its https public address, or a trusted proxy says so), a session is taken only from its `__Host-` cookie, and every new session there is an https one. A sign-in sent without an `Origin` through a proxy that said nothing made a plain session that a neighboring site could plant in somebody's browser.
- The image is built with every GitHub action pinned to a commit and both base images to a digest, moved only by Dependabot, and a release builds without the shared build cache. A moved tag of somebody else's action could have published any image as FinStats.
- FinUI's stylesheet, drawn in the visitor's own look, may be loaded by FinStats' own pages only. A page on another port of the same host could read from it whether the visitor was signed in, and which preset they chose.
- Every refused sign-in is answered at one moment counted from when it was sent, whether FinStats or Jellyfin turned it down, and a name is matched whatever the case of its letters, also past A to Z. How quickly a refusal came told which names were somebody, and "Åse" typing `åse` was turned away without Jellyfin being asked.
- Download errors hide client addresses from non-administrators. Queue viewers could previously see internal hosts, ports and paths.
- Enforced key and notification destination limits atomically. Concurrent requests could previously exceed them.

### Performance
- A published profile is worked out once a minute at most, not again for every picture and card on it.
- A person's history is scanned for security alerts once at a time, however many plays begin.
- Signing in or out, revoking a key or changing one person's grants asks only the live connections it concerns to look again.
- The Tautulli wiring board reads the history once, not once per Plex user.
- A picture missing from the cache is fetched by one request while the others wait, and one the source failed to give is not asked for again for 30 seconds.
- The web UI's files are gzipped once and kept, and fonts are not compressed again.

### Stability
- A backup retries an occupied filename without replacing a completed backup or removing another export's fresh partial file. Undoing a backup deletion preserves a file that took its name, including during a concurrent export. Backup placement requires hard-link support and fails safely without it.
- A backup in Jellystat's older format is read a row at a time instead of whole, and a line longer than any backup's is refused.
- Two Tautulli uploads at once no longer write into one file.
- A page number far past the end of a library's titles or of Library health is an empty page, not an error.
- An import or a restore whose upload was cut off no longer refuses every other one until a restart, and neither it nor an import abandoned before it began leaves a file behind.
- One row of a backup is read no further than 8 MB, and one Tautulli backup arrives at a time.
- A play keeps at most 2,000 events, and an import skips a play that does not start and then end between 1990 and tomorrow.
- One episode number far below zero no longer hangs every library read: Library health (its summary too), Capacity, re-linking and locating add up and compare numbers without wrapping, and a release build checks for overflow, so anything missed stops one task instead of looping.
- A season, episode or end number is kept only where Jellyfin could hold it (0 to 2,147,483,647), from Jellyfin, Jellystat and Tautulli alike.
- A Tautulli backup whose ids repeat is refused, since a few MB of rows under one id ran the process out of memory, and a backup is opened immutable, leaving no `-wal` or `-shm` behind.
- A connection must send its request within 15 seconds and at most 512 are served at once: a few hundred half-open sockets took FinStats offline. A frame on the live channel is held to 4 KB.
- A few kilobytes from Sonarr, Radarr or Seerr can no longer become gigabytes of memory: a list keeps no more than FinStats reads of it.
- A notification destination that never answers holds up only itself: destinations are sent to side by side, and one that keeps timing out is left alone for ten minutes.
- A queue's time left and total speed, a restored play's numbers and the day a play leaves the trash can no longer overflow.
- A restore reads the whole file before it takes the write lock, refuses one that unpacks to far more than its size, and writes in batches, so the collector keeps recording meanwhile.
- Backups are named in UTC and never written over an existing file, and only FinStats' own pre-update copies are pruned.
- A server log row dated in the future no longer stops the activity log from being read: it is read from its newest row that is not in the future.
- Requests arriving together on a published link work out its answer once, and its cards are drawn in a lane of their own, so a link holder can no longer make the owner's recap cards answer 503.
- The plays of a library missing from Jellyfin's list of libraries wait two days before they are moved onto another library's copy of the same title. One list that left a library out moved them at once, and they stayed moved when the library came back.
- A disk Jellyfin reports as bigger than any number can hold no longer makes every read of the server's details fail.
- Jellyfin reads stop when a page repeats without new IDs.

### Fixed
- Failed sign-ins on an account are one warning a window that grows into an alert at twenty, and a name counts against an account only when typed whole ("x alice" no longer counts against alice).
- Discord and Slack messages are escaped first and cut after: a device name full of Markdown made Discord refuse every alert that named it.
- A public IPv6 address is accepted for a personal destination.
- Behind a proxy that signs people in itself (nginx `auth_basic`), FinStats' cookie is no longer refused.
- A display name holding `{{url}}` is shown as written in a published page's preview.
- A recap requested for the year 9999 shows the default year, not an error.
- A page that lost a permission and got it back while it was open is kept current over the live channel again, without a reload.

### Removed
- **Synnmørsk** is no longer one of FinStats' languages: a browser that chose it reads Nynorsk, the written language it was made from.

## [2.3.0] - 2026-10-07 to 2026-10-26

Capacity, a live channel, a Tautulli-style layout and languages

### Added
- **Languages**: FinStats speaks 24 languages. British and American English and Norwegian Bokmål and Nynorsk are written and checked by the maintainer, who also checks Synnmørsk, the maintainer's own dialect from Søre Sunnmøre; Danish, German, Spanish, Finnish, French, Hindi, Icelandic, Italian, Japanese, Korean, Dutch, Polish, Portuguese (Brazil), Russian, Swedish, Turkish, Ukrainian and Chinese (Simplified and Traditional) are translations nobody here has checked, and say in English what they do not have yet. Every page of both layouts, the public profile, the Patch notes and what the server answers in words (an error, the Recap's cards, what a Jellyfin job does) are in the language chosen under Settings → Appearance → Language, per browser; until one is chosen, the browser's own language decides, and a browser FinStats does not speak gets American English. Numbers, dates, units and lists are written the way that language writes them. A script may ask for one with `Accept-Language`.
- **A Tautulli-style layout**: a second layout for people who come from Plex, laid out the way a classic Plex stats server is. A bar across the top instead of the menu, and the stats pages alone: Home, Libraries, Users, History, Graphs and Settings, with a gear for your profile, Settings, Patch notes, the theme and signing out. Chosen per browser under Settings → Appearance → Layout. It loads only its own half of FinStats, so it starts quicker; Recap, Together, Pipeline, Security and the server pages stay in the FinStats layout. It wears FinStats' own colors, light and dark, and nothing on it moves. Not affiliated with Tautulli.
- **The Tautulli-style layout's Home**: what is playing, a card per stream (how it plays, from home or away, when it ends), the watch statistics as ranked cards by play count or duration over the last N days, what each library holds and what arrived lately.
- **The Tautulli-style layout's Graphs**: plays by kind of media (day by day, by weekday and hour, the top ten apps and people), by how they played (day by day, the most streams at once each day, the file's and the sent resolution, apps and people) and month by month, by play count or duration, for everybody or the people chosen.
- **The Tautulli-style layout's Libraries, Users and titles**: tables of every library and person with what was played last, on what and from where (the address only with *see network*), and a page for each library, person and title with its figures and its own history.
- For scripts: `/api/stats/split` (plays by app, person, resolution, day or month, split by kind of media or by how they played); top lists by distinct viewers (`sort=users`); activity narrowed to watched plays (`watched=1`); insights for the parts asked (`parts=`); the peak split into transcodes, direct streams and direct plays, each day too; what each library holds and played last; recently added by kind (`kind=`); the heatmap by kind of media; a person's last play; whether a stream plays from home.
- **A live channel**: the dashboard, Pipeline's downloads and the status bar keep themselves current over one WebSocket per tab (`/api/live`), so what is playing and what is downloading change on screen as they change rather than at the next look. Behind a reverse proxy that does not pass WebSocket upgrades on, or on a connection that dropped without a word, the pages ask every few seconds as before. `/api/now-playing`, `/api/downloads` and `/api/summary` stay as they are, for scripts.
- **Server → Capacity**: will this server cope, from what FinStats has seen. The busiest moments on record and of the last 90 days: streams at once, and how many had their picture transcoded with hardware, without it, or with nothing said (a history imported from Tautulli is Plex's, and is left out). Each disk the libraries are on and how fast what Jellyfin added over six months fills it (a disk filled more recently is measured from a month after its first file, since its first month is its filling), and, where Jellyfin 10.11 or newer reports free space, how long that lasts at that pace. FinStats never says how many streams the server could take.
- **Export .ics** on Pipeline → Upcoming: the list as you filtered it, downloaded as a calendar file to import once. It does not update itself; a calendar key from Settings → API keys still gives a calendar that does.
- **Worth a look**: Capacity notes when every transcode Jellyfin reported on in 90 days ran without hardware acceleration while transcoding is common, when Jellyfin's library scan runs a quarter of the time or more, and when a disk has under six months of space left. Each comes with its numbers, and can be set aside like Library health's findings.
- **What your library is made of** narrows to one library or several, on Libraries and on each library's own page (`library_id=a,b`).
- **Date and time formats** in Settings → Appearance: a date as 31.01.2026, 31/01/2026, 31-01-2026, 01/31/2026, 2026-01-31, 2026.01.31 or 2026/01/31, and a time in 24 or 12 hours, with or without a leading zero, or each the language's own way. Kept by this browser.
- **A welcome**: the first time somebody signs in, on whichever browser, and at the end of setup, FinStats asks for the language, the date and time formats, light or dark, and the layout, with a picture of each layout. Skip keeps British English, 31/01/2026, 13:05, the device's colors and FinStats.

### Changed
- The logo inside a page is the bare mark beside its name, set in Inter whatever font a preset chooses; where it stands alone (the favicon) it keeps its rounded tile.
- A play transcoded in software is recorded as such where Jellyfin says so; before, it looked the same as one from a server that does not say. Pages still call both Software.
- An update now runs, once and oldest version first, what a version needs done to a database an older FinStats wrote, beside its migrations. 2.3.0's reads the server's details at the first start, so Capacity is there at once.

### Performance
- **A page left open asks for nothing**: the dashboard made 30 requests a minute to stay current and Pipeline's downloads 18; with the live channel both make none. However many tabs are open, FinStats asks Jellyfin, Sonarr and Radarr for nothing more than before, and a hidden tab still lets the download queue slow down.
- A person's page reads only that person's plays: their totals and last play were worked out over every play on the server and then narrowed to them, about four seconds on a million plays.
- A library's page reads only that library's titles and plays, where it counted every library's and kept one: a third of the time on a million plays.
- With Jellyfin's clock ahead of FinStats', *After Jellyfin's library scan* read the whole library again every minute until the difference had passed; each scan is followed once.
- A GeoIP file that could not be opened was copied again, a hundred megabytes and more, and every address placed again, every quarter of an hour; it is tried again only once it changes.
- Library health opens at once after a pointer has rested on its link: what was fetched ahead was kept where the page never looked.

### Stability
- An update that failed after a migration had run, and was restarted by Docker at once, took a new copy of the half-updated database at every start, and three starts pruned away the one copy the previous version could open. The copy from before the update is kept now.
- A title deleted in Jellyfin while the library was being read (a file replaced by Radarr) could make the read miss another title that was still there and mark it removed, and its plays could then be moved onto another copy of it. What a read did not see is now asked after by id first.
- Restoring a backup taken before a file was renamed or upgraded restored every play since moved onto the new file a second time, doubled for good.
- A request in Seerr's answer that FinStats could not read (a field renamed in a Seerr update) was marked removed by the daily full read.
- A job that hit a bug stayed "running" for good, and no trigger started it again until FinStats was restarted; it now ends as a failure.
- A damaged Tautulli zip stopped the upload short of removing the file, which holds every Plex user's tokens, until the six-hour sweep.
- An import or a restore killed while its file arrived left that file in the data folder for good, addresses and all; it is removed at the next start.
- A picture could be served half written while it was being cached, and the browser then kept it so.
- Revoked API keys were kept for good, however many were made and revoked.
- A read of somebody's played and favorite flags that came back empty or unreadable cleared every one of them until the next read; it is refused, as an empty library read is.
- An episode with an end number no episode could have (a date written there) could keep Library health busy without end after a library read.

### Fixed
- A patch note with code inside bold (2.0.2's and 2.0.3's) showed its backticks instead of drawing the code.
- A chart of counts could number its axis 0, 3, 5, 8, 10, or even 0, 0, 1, 1, 1: steps of 2.5 printed rounded. Counts climb in whole steps now.
- A calendar key made by somebody who is not a manager came with a link on the browser's own address instead of FinStats' public one, so it worked only from inside; the page also asked for settings it was refused.
- A person's last play could be a few seconds too short to count as a play anywhere else, naming a title their History does not show.
- A restore from Recently deleted that failed said nothing and kept its button turning; so did a failed *Bring back* in Library health and a failed *Reopen* or *Resolve all* in Security.
- The calendar feed is called FinStats in a calendar app, not finstats.
- The download queue named who had asked for each download to anybody allowed to see it; somebody else's request now takes *See everyone's activity*, as on Pipeline.
- Taking *Be sent notifications* away did not stop what that person's destinations were sent, and they could no longer switch them off.
- A play paused and resumed within the merge window was told as stopped once, and its resume and real end never.
- A track's plays could be moved onto another artist's track of the same name ("Intro") when its album left the library.
- A notification destination written as an IPv4 address inside IPv6 (NAT64, 6to4) passed as public while it reached the local network.
- A Sonarr or Radarr connection pointed at another server kept showing the old server's posters for a week.
- Security's alerts said nothing needed a look when two people or more were picked, and a page left empty by resolving its last alert had no way back.
- Every API key that had not run out said it expired "just now".
- A dialog stayed over the page after Back, and the page would not scroll until it was closed.
- The audit log showed eight kinds of entry (a play or a backup brought back, the trash emptied, public profiles, a look changed) by their ids, with nothing in Detail.
- Putting a title on the watchlist from its context menu failed without a word when the server refused.
- *Watched together* on the dashboard treated several people picked at once as one person.
- The recap wrote hours and days under ten with the browser's decimal comma beside its own thousands commas.
- Capacity said a disk would fill "at the pace of the last 0 months".
- On the Security page, the addresses without a place counted everybody's plays of all time, whatever person and range the page was narrowed to.
- Somebody with *Manage FinStats* but not *See everyone's activity* could put anybody's play in the trash.
- A Recap or public profile card could come back from the browser's cache in the language chosen before.
- The downloads the live channel pushed were in British English, whatever language the page was in.
- A sign-in that changed what somebody may see reached their other open tabs only at the next half-minute check.
- A tab that gave its live connection up to a newer one took one back at its next page, so one person's tabs kept closing each other's.
- Tables sorted sizes from 1,000 to 1,023 units as text in languages that group digits with a space, and Turkish percentages likewise.
- A title with a placeholder in its name, such as "Big {device} Bunny", was filled in by the server's messages.
- Tables sorted durations and counts out of a total (5 of 26) as text in every language but English and the Nordic ones.
- A tab still open in one language heard the server in another once a different tab had chosen it.
- A word beside a number took the wrong form in Polish, Russian and Ukrainian ("5 wieczory", "2 потоков").
- Capacity counted a library's first filling as growth, and divided what each library added by six months whatever it was measured over; a file that took another's place (an upgrade from Radarr or Sonarr, or a file Jellyfin gave a new ID) counted as all new, where only the difference was.
- People watching together with SyncPlay were not a group when one joined minutes after the other had pressed play; plays that end together at the same place are one now, and the history is grouped again once.
- Somebody without *See everyone's activity* could tell from a library's *Never watched* that another person had played a title; it counts their own viewing now.

## [2.2.0] - 2026-10-01 to 2026-10-07

Library health and FinUI

### Added
- **A menu of your own on a computer**: Settings → Appearance offers eight: the sidebar as it was, grouped by what the pages are for, a rail of icons that opens into the sidebar under the pointer, a sidebar that leads with search, a dock, a command bar, pages you pin on top, and colored tiles. The sidebars can sit on the right. The dock slides away while you scroll down and comes back when you scroll up or point at the bottom of the window; with it the status bar moves to the top.
- **A menu of your own on a phone**: a tab bar with More (the new default), a sheet that opens half way, the whole screen, the pages fanned around the thumb, or an address bar that grows into the menu. Each searches its pages and hands any other words to search.
- Both are kept by the browser they were chosen in, so a phone and a computer each keep their own; both are FinUI components, `desktop-nav` and `mobile-nav`.
- **A context menu**: right-click a title, a person or a library anywhere in FinStats (a poster on the dashboard, a row of a list, a name in a table, a movie in Coming up that is not in the library yet), or hold a finger on it, or press the menu key, and a menu grows out of the point you pressed: open it, open it in a new tab, put a movie or a show on your watchlist, open it in Jellyfin or on TMDB and TVDB, copy its link. Shift with a right-click is still the browser's own. FinUI's `context-menu`.
- **Search without a dialog**: search grows out of your menu (a sidebar widens into it, the dock rises into it, the command bar's name turns into it, a phone's menu holds it) or, chosen in Settings → Appearance, takes the page's place while the menu stays. Ctrl+Space opens it as before; the window over everything is gone. FinUI's `search`.
- **Everything in a library**: a library's Recently added card offers *Everything in it*, every movie, show or album it holds as posters, by name, year, date added or size, narrowed as you type. More arrive as you scroll.
- **Server → Library health**: FinStats compares every file with its neighbors and lists what stands out, each with the numbers behind it. It only reports; nothing is changed, deleted or rescanned in Jellyfin.
- **Gaps**: episodes missing between two files of a season ("Season 2: episodes 4 and 5 are missing between 3 and 6"). A file that holds two episodes counts as both; specials and the end of a season are left alone.
- **Seasons that differ** in resolution, HDR or codec from the rest of their show, and **odd episodes**: one file unlike its season, such as an SD episode in a 1080p season. Resolution goes by width or height, so a cropped 1920×800 movie is 1080p.
- **Copies and versions**: the same movie or episode twice, by the provider ids the watchlist and Pipeline already go by. Two copies in one resolution show the space kept twice; a 4K copy beside a 1080p one is listed as two versions and never counted as waste.
- **Thin files**: a bitrate far below what its resolution and codec usually take ("4K HEVC at 1.1 Mbps"); a season's thin episodes are one finding.
- **Dubs that stop**: an audio language some seasons have on every episode and others on none.
- **Never identified**: movies and shows Jellyfin matched with no TMDB, TVDB or IMDb id.
- **Dismiss** a finding that is fine on purpose, with a note. It comes back by itself when its files change. Those who may manage FinStats and see the server can dismiss; dismissals are in the audit log and part of a backup.
- A library's page says how many things there are to look at there, and leads to them.
- **FinUI**, the components FinStats is built from, is a project of its own (`github.com/finstats/finui`): every button, card and control in every state and both themes at `finui.finstats.no`, and **FinUI create** to change its colors, radius, density and more as you watch and take it home with one command. **Settings → System** leads there.
- **Settings → Appearance**: everyone chooses how FinStats looks to them, by the code of a FinUI preset: base color, accent, chart colors, contrast, radius, density, borders, cards, buttons, fields, tables, highlight, motion, icons, the menu, the page behind it all, the focus ring, how headings are set, and the fonts for text, headings and numbers. Your choice is yours alone; it shows what the code means and leads to FinUI create to change it.
- **Styles**: eleven whole looks to start from in one choice in FinUI create, whose code Settings → Appearance takes. They are Washi (FinStats as it ships), Studio, Noir, Matinee, Console, Pastille, Ledger, Gazette, Arcade, Canopy and Harbour. FinStats itself ships one look and offers no list of styles.
- **Icons that move**: every icon in a link, a button or a tab does its own move once when pointed at (refresh turns, download's arrow drops into its tray, the trash lifts its lid), and a refresh that was pressed keeps turning until its answer is in. Still with reduced motion, and with Motion: Off.
- **Motion, with FinMotion**: FinUI's components now move: a switch's knob is thrown across, a tab's underline inches to the next tab, a refused field shakes its head, a copy is checked in one stroke, notices pile like a hand of cards and fan open when pointed at, a phone's sheet gives like a band when pulled, a sorted table's rows move to their places, a figure that changes rolls like an odometer and charts draw themselves the first time they are seen. All of it follows Settings → Appearance's Motion choice and stays still with reduced motion. FinMotion is its own project (`github.com/finstats/finmotion`), put on top of FinUI.
- **More icons in FinUI**: 239 now, up from 71, each with a move of its own (volume up and down, a headset and a deafened one, a pencil that writes, a bell that rings, a phone that buzzes), and every one can be downloaded from FinUI's gallery as an SVG, still or animated.
- **Fonts**: thirty-four open-licensed families to choose from (Geist, Roboto, Manrope, IBM Plex Sans, Montserrat, Lora, Playfair Display, Fira Code and more), bundled like Inter, never fetched from elsewhere, and loaded only when chosen.
- **More bases and accents**: Nord, Solarized, Gruvbox, Catppuccin, Rosé Pine, Tokyo Night, Dracula, Everforest and Ocean; sixteen more accents, ten of them one color by day and another by night. Every base now has a paper of its own by day: the grays looked alike in the light theme.
- **Deleting can be undone for 30 days**: a deleted play or backup waits in the trash, and **Undo** on the notice that follows brings it back. Activity and Settings → Backups each list what was recently deleted, with when it goes for good, whenever there is any. A play in the trash is out of every total, chart, recap and profile, and an import or a restore does not bring it back as new; whoever watched it with somebody is counted as alone until it returns.

### Changed
- Dark Reader and extensions like it leave FinStats' pages alone (`darkreader-lock`): FinStats draws both themes itself, and a repainted page fought them.
- On a phone the menu no longer slides in from the left: the tab bar sits at the bottom unless another is chosen.
- FinStats reads your library once after this update, to learn where files that hold several episodes end.
- On a title's page, **Add to watchlist** is as tall as **Open in Jellyfin** beside it; it was a size smaller.
- The range and people filters stay at the top of the screen while a page scrolls, so 7d becomes All from the bottom of a long page; so do Pipeline's request and upcoming filters.
- The scroll-to-top button keeps clear of whichever menu holds the bottom of the window: low in the corner beside the dock, just above a phone's tab bar, thumb button or address bar, and above the status bar otherwise. It is FinUI's `to-top`.
- Deleting a play or a backup moves it to the trash instead of removing it at once (`PUT` with `{"deleted": true}`; `DELETE` is gone from the API). Backups past the number kept are still removed for good.
- **Patch notes** are one sheet instead of a stack of cards: every note is a line of its own with its kind (Added, Changed, Fixed and the rest) and that kind's icon in a column before it, under a heading for each series. The list of versions stays on the right.

### Performance
- Opening FinStats downloads only what changed: a stylesheet, script or font the browser already holds is confirmed in a few bytes instead of sent again. Every visit used to fetch all of FinStats' stylesheets and modules in full, though each carried a tag to tell them apart.

### Stability
- Restoring a backup reads the settings from the settings row alone: a file from a newer FinStats that keeps more there had its settings dropped without a word.
- An open tab no longer grows with every page visited: every page that was left stayed in memory behind the one on screen (about 2,600 elements a visit), held by FinMotion's list of what it moves and by the filters bar's scroll listener, until the tab was closed.
- A mistyped command (`finstats bakcup`), or `restore` without its file, no longer creates or upgrades a database before saying it does not know what to do.

### Fixed
- A tile's small chart no longer runs past the tile when the number beside it is wide ("56d 23h"), or when four tiles share a narrower row: the chart gives way and the number keeps its width.
- In the light theme a primary button turned violet under the pointer; it keeps the seal's color now.
- In Settings a switch sits level with its setting's name and help; it hung at the top of the row.
- In a ranked list with nothing under a name, such as the dashboard's Top users, the name sat at the top of its row beside a centered picture; it is centered now.
- A row of stat tiles at a width between phone and desktop (four tiles three across) left the last one alone on a row of its own; four tiles now go four, two or one across, and three go three or one.
- The server read counted a device nobody signed in on, which it does not keep: the task said three devices where the Server page listed two.
- One second, one minute, one hour: alerts said "1 seconds apart" and "in 1 minutes", and a Jellyfin task on a one-minute interval ran "every 1 minutes".
- `finstats --help` names every variable FinStats reads; `FINSTATS_PUBLIC_IP_URL`, `FINSTATS_ALLOW_LIBRARY_SHRINK` and `FINSTATS_SKIP_PREUPDATE_BACKUP` were missing.
- The setup wizard said an address that was not one "couldn’t connect", in a sentence that ran into the next; it now says the address is not one.
- In Settings → Backups, a question asked while a backup was being written vanished when the backup finished.
- With the menu as a rail that opens, closing search showed the open search and the closed rail at once and then left the rail open until the pointer came and went. Esc now gives the keyboard's focus back to where it was when search opened, and lets a click's go.
- On a phone, closing search kept the page dimmed until the search had gone and then cut to bright in one frame; the dimming fades with it.
- The Tautulli import's steps said the backup downloads after **Backup Database**. Tautulli saves it on its own machine: the steps now say where (its `backups` folder, `/config` with Docker), which file to take, and to copy it over.
- Search closed before it had finished opening left the rail that opens without its animation: from then on it opened and shut at once.
- The rail that opens stayed open after a page was chosen from it until a click somewhere else, and on some browsers, or zoomed in, drew a scrollbar under its icons. It now opens for the pointer and the keyboard only, and draws no scrollbar while closed.
- On the Security page, an address the database places in a country but not on the map counts toward that country, rather than among the addresses with no known place.

## [2.1.2] - 2026-10-01

### Added
- **Import from Tautulli**: bring your Plex history over. Upload Tautulli's database backup (the `.db`, or the `.zip` holding it) under **Settings → Import**; its plays have a place of their own in Activity's *Recorded by* filter.
- **A wiring board to say who is who**: Plex users on one side, Jellyfin users on the other. Drag a wire from each Plex user to who they are now, or click one and then the other, or use the keyboard. Anybody left unwired is not imported, and two Plex accounts can go into one person.
- Movies and episodes are matched to your library by name (a movie by its title and year, an episode by its show and number), and one not on your server yet is kept and attached when it arrives. A resumed viewing is one play; music is not imported.
- The backup holds Plex's access tokens: FinStats never reads them, and removes the file once you import or start over.
- **Unlinked media** under **Settings → Data**: every title from Tautulli, Jellystat or Streamystats that matches nothing in your library, with where it came from and where it most likely is already found. **Locate** links it from the best guesses or a search (a movie can be located as a show's special), and FinStats remembers the choice, so the same history imported again links itself. Choices are part of a backup.

### Performance
- **The recap opens three to five times faster**: the year's most watched actors and directors were worked out by rescanning the year once for every person in it. Measured on a real history, a year went from 0.29 s to 0.09 s and the last 12 months from 0.53 s to 0.12 s.

### Fixed
- **Imported history finds titles that go by another name**: a play matches a title's original-language name too, so a show Plex or Tautulli knew as 오징어 게임 attaches to Squid Game, and *Im Westen nichts Neues* to *All Quiet on the Western Front*. Your library's original titles are read at its next scan.
- Names are compared the way search compares them (case, accents, punctuation, a year written into the name, a leading "The"), and a release year may be one off, so "Star Wars: Episode I - The Phantom Menace" finds "… – The Phantom Menace" and a 2014 Kingsman finds the 2015 one. A title known by another name altogether is still never guessed at.
- A failed Streamystats import or restore was announced in notifications by its internal name.
- The recap's *Share the year as cards* button and the viewer rank beside it had no space between them.

## [2.1.1] - 2026-10-01

### Changed
- **The watchlist is offered wherever a title is**: on the dashboard's Coming up cards, as in Pipeline → Upcoming, and on an episode's or a season's page, which puts its show on the list.
- On a dashboard poster the watchlist button shows while you point at the card or reach it with the keyboard, instead of covering every poster's corner; on a touch screen it is always there.

### Stability
- Saving a Sonarr, Radarr or Seerr connection while somebody had **Settings → Outbound** open could leave both waiting on each other for good.
- **Settings that cannot be read stop FinStats at start-up**, naming the setting at fault, instead of quietly resetting every setting to its default.
- **Two changes to the settings at once** (the settings page and a task's schedule, say) no longer undo each other.
- A pause, seek or track change seen while the database was busy is written on the next pass instead of lost.
- A library read no longer fails on a watchlist holding several entries that turn out to be one title.

### Fixed
- **A replaced file is not "now on the server"**: upgrading the file of a movie on somebody's watchlist no longer tells them it has just arrived.
- One failed read of Jellyfin's plugins, scheduled tasks or storage no longer empties that list on the Server page until the next read.
- **A Streamystats play stops where it stopped on every page**: a title's drop-off curve and an episode's "finished" went by its length instead, and counted it as estimated.

## [2.1.0] - 2026-09-29 to 2026-09-30

Watchlist

### Added
- **A watchlist of your own**: put a movie or a show on it from its page, from Upcoming, from Recently added or from search (Ctrl+Enter), and find it under **Watchlist** on your own profile.
- **Every entry says where it stands now**: on the server, "5 of 26 episodes", requested, "Coming up Friday", not on the server, left the library, or watched. It is worked out each time you look, with the same reading of "seen" as your show progress. Watched titles stay, in a group of their own, until you take them off.
- **A title that is not on your server yet** can go on the list straight from what Sonarr or Radarr is waiting for. It is attached to the title by itself when it arrives, and a renamed file takes its entry along.
- **"On your watchlist: now available"**: a notification for your own destinations when something you were waiting for arrives. Off until you check it.
- **Nobody else sees your watchlist**, an administrator included, and its notification goes to your destinations only. Nothing is written to Jellyfin, Seerr, Sonarr or Radarr.
- Watchlists are part of a backup, and a restore merges them without doubling anything.

### Changed
- `/api/upcoming` entries carry the TVDB and TMDB ids of their title, and `/api/auth/me` says whether the server keeps watchlists.

## [2.0.4] - 2026-09-29

### Added
- **Task scheduling, the way Jellyfin does it**: every job FinStats does by itself has triggers (daily at a time, weekly on a day, on an interval, at start-up, or after Jellyfin's library scan), each with an optional time limit. Click a task to see and change its schedule; *Add trigger* opens the same dialog Jellyfin has.
- **Tasks is a section of its own** in Settings, with each job's last run in words ("Last ran 38 minutes ago, taking 6 minutes") and a Run button; it used to sit at the top of System.
- **Metadata changes**: every hour FinStats reads what Jellyfin saved since the last look (names, overviews, genres, ratings, cast and crew, file details and pictures), so an edit in Jellyfin shows up without waiting for a library scan.
- Backup and the geolocation database can be run from Tasks too; Esc steps back from a task's schedule to the list.

### Changed
- **The theme is a switch with three stops**, Light · Device · Dark, where the button that cycled through them was: click a third of it, drag the knob or use the arrow keys. The knob carries the choice's icon, which moves in when it changes.
- **Signing out is under Settings → Account**, which says who is signed in here; the sidebar keeps the theme switch.
- **The old schedule settings are now triggers**: *Follow Jellyfin's library scan* with its fallback interval, *Back up every N days* and the GeoIP *Keep the database up to date* switch became the matching triggers on their tasks, with the values you had. Collection, Backups and Security link to the schedule instead.
- A start no longer runs every job again: when each one last finished is kept.
- A Jellyfin job without an estimate yet reads "about … left", the dots cycling where the time will go, instead of "ETA…".

### Performance
- **The Security map no longer lags**: dragging and zooming move the map already drawn and draw it once when the gesture settles, and the playing-now pulse no longer makes the whole map repaint 120 times a second while nobody touches it. A drag went from 34 to 60 frames a second on a slow computer.

### Fixed
- **A poster or a portrait replaced in Jellyfin shows up in FinStats**: pictures were cached for a week on the server and another week in the browser, whatever Jellyfin had since. They are now cached under Jellyfin's image tag, so a new picture is a new file, and the browser checks that its copy is current each time it shows one. Replacing a portrait re-saves only the person, so Metadata changes reads the people too.
- **Server → Jobs shows an estimate as soon as the page opens**: the time left was measured only from readings the page itself made while open, so every visit started on "ETA…" until it had watched the percentage move. FinStats now times a running Jellyfin job by itself, every 10 seconds while one runs, and the page is served the estimate. A job Jellyfin reports at 0% the whole time (a library scan's first phase) keeps its dots until it moves: nothing is guessed.
- **Map tooltips appear on the dot**: in Firefox the playing-now dot's tooltip could land far away, and where dots overlap (somebody playing at home) which tooltip showed depended on a pixel. One tooltip now names everything under the pointer.
- **The status bar has one hover shape**: every link (the streams, Repo, the version) lights up as the same small box, and the dots between the items sit centered in the gaps. Hovering the version used to light up the dot and the gap before it too.
- **A file path takes the whole width of its card**: on a title's File card, and for Jellyfin's folders on the Server page, a path was squeezed into one narrow cell and ran down nine lines beside empty space.
- A dialog fading out no longer swallows a click on the page under it.

## [2.0.3] - 2026-09-28

### Security
- The Server page gave every device's id to anybody with *see server details*; ids need *see network details* as well, as everywhere else.
- Two permission switches flipped before the first had saved sent the same starting list twice, and the second undid the first: a permission taken away stayed granted, a public-profile section switched off stayed published, while both switches showed what was chosen.

### Stability
- **Only one import or restore at a time**: two uploads posted together both passed the check, and a restore never looked at imports; the second waited out the database and failed after minutes of upload.
- **An address with a broken `%`-escape opens the not-found page**, instead of leaving a spinner for good.
- **A large page number in a list is an empty page**: it overflowed, and came back as the first page again.

### Fixed
- **Tables sort numbers right in a German or Norwegian browser**: "1,204" was read as 1.204, and anything past a million as text.
- **A chart's Table view sorts dates, weekdays and positions by when**, not by their letters.
- **The download history names where imports came from**: Sonarr and Radarr name the indexer and protocol only on the grab, so those breakdowns were always empty. A failed season pack is one failure, not one an episode.
- **Deleting a play watched together** finds that title's groups again, instead of leaving a "group" of one.
- **Time together, for one person, is never more than they stayed**: the Together page credited them with the whole evening's.
- **An evening in company across midnight on New Year's Eve** (or the edge of "last N days") belongs whole to the window it started in, instead of two evenings alone.
- **Imported episode plays are called by the episode's name** where Jellystat kept only the series'.
- **Geolocation finds the city database beside the Country and ASN ones** `geoipupdate` writes, instead of switching itself off.
- **The most-rewound hot spot follows the page's filters**, like its counts.
- **"Your year is ready"** goes only to people whose recap has something in it.
- **Resolving a muted alert again keeps its pair muted**; only reopening undoes a mute.
- **An expired API key no longer counts toward the twenty.**
- **The session limit lets the oldest session go** even when many sign-ins land in the same second.
- **A home address found by the lookup stays** when the same one is taken off the typed list.
- **Pictures in the audit log and the keys list**, where there were only initials.
- **An administrator's notification list says whose a personal destination is**, instead of "Yours" on everybody's; **Recently sent** shows every destination of its last event.
- **Esc on a title or a person never leaves FinStats**, and closes only the dialog on top.
- **A page is drawn even when a save cancels the prefetch it was waiting on.**
- **Now playing shows a paused viewer who scrubs** where they are now, not when they press play.
- **Removing a connection updates which pages exist**, as saving one does.
- **The geolocation database's build date keeps its year** in US English.

## [2.0.2] - 2026-09-28

### Security
- Behind a proxy, the sign-in limit counted the first `X-Forwarded-For` address, which is the one the client sends: a new made-up address per attempt, and the limit never applied. It is the last one now, the one the proxy wrote.
- *Include IP addresses and places* sent addresses to a personal destination whose owner lacks *see network details*, which no page would show them. Somebody else's failed sign-ins now need *see server details* too, as on the Security page.

### Stability
- **A halt is never lost**: when a library read was refused in the first moments after start-up, before the server was listening for it, the refusal was noted and FinStats ran on instead of stopping.
- **A Jellyfin that answers in a shape FinStats cannot read is refused**, not believed: every user, or every title of a library, arriving under keys it does not know (`id` for `Id`) passed the guard with a full count and was then marked removed.
- **A play's end is never dropped**: when the database was busy past its wait (an import holding it), a play that ended in that moment stayed marked as playing until the next restart. It is written on the next pass now.
- **Settings a restore cannot read are left alone**: a backup whose settings no longer fitted this version reset every setting on restore: merge window, permissions, home addresses, schedule.
- **A control character in a name or a title no longer breaks the cards**: the profile card, every story card that showed that title and the ZIP of them answered with an error.

### Fixed
- **Notifications stop for somebody disabled or deleted in Jellyfin**: their personal destinations went on being sent everything their old permissions allowed.
- **A queued notification is asked again before it is sent**: a destination switched off, or an owner who had lost a permission, was still sent what was waiting to be retried.
- **A destination that always answers `Retry-After` is given up on** after five tries like any other, instead of being retried for thirty days.
- **Device ids on a person's page** are shown only with *see network details*, as everywhere else.
- **A published year waits a day for everything**: its finished and dropped shows followed every play, so pressing play on a dropped show changed the public page within seconds.
- **A requested show counts as watched** when one of its episodes is: every requested show read as never watched, in the Requests chapter and on the Asked card.
- **The recap's Together chapter leaves Live TV out**, like the rest of the year: a channel left on together could become the top title, and the share could pass 100%.
- **The Days card of "the last 12 months" ends on the newest day**: the grid dropped the most recent three or four weeks.
- **A show's new episodes are announced once per evening**: episodes either side of midnight UTC were announced twice on a server east or west of it.
- **Connecting Seerr does not announce old requests as ready to watch**: a request already available when first read, with no other record of when, read as arriving that moment.
- **The titles of a library deleted in Jellyfin go with it**: they stayed in search, on the Recently added shelf and in the totals.
- **A remux stays a direct stream** when a reading loses its transcoding details for a moment (a seek), instead of becoming a transcode for the rest of the play.
- **"Jellyfin is down" means reads failed in a row**: stray timeouts days apart on a server idle on the socket added up to it.
- **A Streamystats import shows its progress on its own card**, not over the Jellystat import's last result.
- **An address whose host starts with "web"** (`http://web:8096`) is read as a host, not cut short as Jellyfin's web client path.
- **A queue error blanks the whole login** of an address even when the password holds a slash.

## [2.0.1] - 2026-09-28

### Changed
- **A title's languages stay out of the way**: the header names the first three audio and subtitle languages, one line each, and a new **Languages** card lists every one: the complete ones together, the partial ones with how many episodes have them. A long show's two dozen subtitle languages used to push the artwork down a screen.

### Fixed
- **A title's poster stays beside its name**: when the text next to it ran longer than the poster (a long synopsis, many studios), the poster sank to the bottom of the header, under empty artwork.
- **A version FinStats cannot read is called that**: an `app_version` edited by hand into something unreadable made FinStats refuse to start as "the older FinStats 2.0.1", which it was not. It still refuses, and now says which value it could not read and how to write it.

## [2.0.0] - 2026-09-25 to 2026-09-28

Recap 2026, public profiles and watching together

### Added
- **Who you watched with**, in the recap: evenings in company, the time spent in it, the title that brought people together most, and up to three companions, named in the app and linked to their profiles.
- **Shows seen to the end**, in the recap: the last episode of each seen that year, by the same reading of "seen" as the profile's progress bars, and also the ones begun and left for later, under half seen with nothing played for two months.
- **What you asked for**, in the recap: Seerr requests made in the year, how many arrived and how many you then watched. Only where requests exist.
- **The year against the one before**: hours, plays and days, and how much more or less.
- **The year as a story**: every chapter as a 1080×1920 card, the shape phone stories use (the year, the numbers, top shows, movies and music, genres, the persona, hours and days, every day of the year, records, company, shows finished, requests and the year before). Save one, or all of them as a ZIP, from "Share the year as cards".
- **A card never names anybody else**: cards are drawn from a copy of the year with no field for another person, a rank or an app. In the app a card carries no name at all.
- **The server's year**, for Jellyfin administrators: every title and total and the persona of the house, with nobody ranked or named. A switch on the recap page, `scope=server` in the API.
- **"Your year in review is ready"**: a notification in December, once to each person who watched that year.
- **Public profiles**: a person can publish part of their profile at a link anyone can open without an account (totals and top titles, streaks and when they watch, the whole year as its story of cards, the last ten plays), each part off until its owner switches it on under Settings → Public profile. Devices, addresses, apps, play methods, file paths and other people are never published, whatever is switched on, and the name shown is one the owner types, never their Jellyfin login.
- **Nothing on a published page is newer than a day**, recent plays and every total alike, so a page someone keeps an eye on never says who is watching right now.
- **Shareable cards**: every published profile comes with a 1200×630 picture, of the profile and of the year, that Discord, Signal, Mastodon and the rest show when the link is pasted, and that can be downloaded to post. Drawn on the server from what the page shows and nothing more.
- **A link you can take back**: 22 random characters, reset with one click; the old link then answers exactly like one that never existed.
- **Public profiles are off until an administrator allows them**: one switch for the whole server, a list of who publishes what, and a way to take a profile down. Publishing, changes, resets and take-downs are in the audit log, and a key cannot make anything public.
- **Together**, a page of its own: who watches with whom, how much, and how that has changed. Time together, evenings and the share of watch time spent in company, each against the window before; hours in company against hours alone per day or week; every pair of people with their evenings, time together, when they last watched and what they watch most; the titles watched together most; the recent evenings; and, for anyone who may see everyone, each person's time alone against their time in company.
- Every pair counts: an evening of three counts for each of its three pairs, where the card used to count only the exact set of people. A pair's time together is the shorter of the two stays.
- The **Watched together** card on the dashboard and on a profile links to the page, and a profile's card says what share of that person's watch time was in company.
- `GET /api/stats/groups` gains `pairs`, `series`, `people`, `previous`, `bucket`, and `watch_s` and `share` in its totals; the keys it had are unchanged.
- **Where people stop**, on every movie and episode page: the share of plays still watching at each minute, from everyone at the start to whoever reached the end, with the rewinds and subtitle switch-ons of those plays marked on the same axis. The card says how many stops were measured (plays FinStats recorded) and how many estimated (imported plays, from how long they ran), and needs three plays before it draws anything.
- **Who keeps watching**, on a show page: how many people started each episode, in order, and a **Finished** column per episode. "Everyone quits episode three" is people who never press play on episode four.
- **Files that never play**, on Playback: a movie or episode started three times or more that never got past thirty seconds, with who tried and on which apps. Jellyfin's log carries no playback errors, so the plays are the witness; the minimum play length does not apply here, since it is exactly what those plays never reach.
- **Most rewound** and **Subtitles switched on**, on Playback: titles ranked by backwards skips per play with the minute they cluster in, and by the share of plays where subtitles went on within the first ten minutes. All three lists need *see everyone's activity*. Skips shorter than 20 seconds were never recorded, so a short replay of one line is invisible by design.
- A seek keeps where it came from as a number beside its label (`from_s` in a play's timeline). Every seek already recorded gets its number from the label, and so does a restored backup from before this.
- `GET /api/stats/files` for the three lists; `GET /api/items/{id}` gains `insights`, and a show's episodes gain `users` and `finished`.
- **API keys**: anyone signed in can make keys for themselves under Settings → API keys, for a script, a dashboard or a phone. A key is sent as `Authorization: Bearer fs_…`, is shown once, stored hashed, can carry an expiry, and is revoked with a click; an administrator sees and can revoke everyone's. It resolves to the same person with the same permissions as a sign-in, read live on every request, so losing the right to sign in stops every key at once. A key can neither make nor revoke keys.
- **A calendar feed**: `GET /api/calendar.ics?key=…` is what Sonarr and Radarr have coming, as an iCalendar a phone can subscribe to. A key with the *calendar* scope opens the feed and nothing else; the feed reads the key from the address because a subscribed calendar can send no header, never the cookie, and names nobody.
- **An audit log** under Server → Audit, for Jellyfin administrators: every sign-in and failed attempt with its address, every setting or permission changed and to what, every key made, used or revoked, every connection, destination, backup and import, every play deleted and alert resolved, with who, from where, through which key, and whether it worked. Kept a year, part of backups. `GET /api/audit` pages through it.
- **Import from Streamystats**, its own section under Settings beside Jellystat. Take its **Settings → Backup & Import → Download Backup** file and drop it in: years of history arrive in a couple of seconds, and nothing you already have is counted again. `finstats import-streamystats <file>` does it headless, `POST /api/import/streamystats` through the API; one import runs at a time, either kind.
- **Ran both trackers? Import both files.** A play is recognized as one FinStats already has by the tracker's own id for it and, failing that, by the same person watching the same item with either end of the play close to one in the history, so a Jellystat export and a Streamystats export of the same evenings can both be imported, in either order, and an evening FinStats watched itself is not imported over either. "Close" is the Merge window under Settings → Collection.
- Imported rows say what they cannot say. A play Streamystats watched itself keeps nothing about the file (no codec, resolution, bitrate or container), so those stay empty rather than being filled with a guess, and the cards that would show them hide themselves. A play it had taken from Jellystat carries the whole session, and that is read instead: dated by the moment it ended, the only moment either tracker kept, and described as a transcode only when the session really was one.
- Rows Streamystats wrote because Jellyfin reported an item watched, for a viewing it never saw, are counted and skipped: they are as long as the whole movie and would be watch time on an evening nobody watched. The result says how many there were.
- How Streamystats data is interpreted, field by field, learned from a real export rather than from documentation: `docs/streamystats-import.md`.
- **Which tracker each play came from**, as a filter on Activity: what FinStats recorded itself, what came from Jellystat, what came from Streamystats. Only the ones your history actually holds are offered, and it is scoped like every other list, so somebody who may only see their own plays is only told where their own history came from.
- **The filters on Activity are dropdowns you check**, so you can ask for movies *and* episodes without music, two play methods, or two people at once, rather than one of each or all of them. Media type gained **Other** now that it can be combined.
- Several people at once, anywhere the user filter appears (the dashboard, playback, libraries, security and the rest), with the map and every statistic following. A user filter still only ever narrows what somebody may see: without *see everyone's activity* a request is pinned to the caller, whoever the address names and however many.
- **A light theme**: washi paper, with ink text and a vermilion accent. FinStats follows the device's light or dark setting until you pick one.
- **A theme button beside Sign out** cycles Device, Light and Dark. The choice is kept in this browser and applied before the page is drawn, so it never flashes the other theme.
- **Open in Jellyfin**: every movie, show and episode page has a button that opens that title's page in Jellyfin, in a new tab.
- **Jellyfin's address for people** under Settings → Jellyfin: where those buttons point, for when the address FinStats connects to is not one a browser can reach. Empty keeps the address FinStats connects to; only a Jellyfin administrator can set it.

### Changed
- **FinStats has a new home**: `github.com/finstats/finstats`, and the image is `ghcr.io/finstats/finstats`. Change the image name in your `docker run` or compose file to keep getting updates; the data folder stays as it is.
- **Settings is one section on screen at a time.** The page was fourteen cards in one column and six hundred words of help. Now each section has its own address (`/settings/collection`), a list on the left moves between them, and on a phone the list wraps into chips. Links to the old anchors still land.
- **A setting is one row**: what it is, one line stating the rule, the control on the right. Numbers in a section save together with one button at the bottom; switches still save themselves. The status cards (Tasks, Outbound connections, Database) and the licenses link live under **System**, and the two importers have a section of their own.
- **Find a setting** from the box in the header (`/` focuses it) by any word in its name; it says which section the setting lives in, and Enter lands on the row.
- **Settings is for everyone signed in**: the sections that manage the server stay with those who may manage it, and a person who was only allowed notifications can finally reach their own destinations.
- **The Server page is one section on screen at a time**, the way Settings is: Overview (system and storage), Jobs, Devices, Plugins, Log and Audit, each at its own address. Links to `/server#jobs` still land.
- **The server log is a section of the Server page** (`/server/log`) rather than a page of its own in the menu; `/events` forwards there with its filters.
- A notification about a failed job, a failed backup or a connection that stopped answering links to the settings section that holds it, rather than to the top of the page.
- What your library can tell an imported play (the kind of thing it was, which episode, its runtime, which library it belongs to) is filled in after **every** library read, not only at the moment of an import. History is usually imported before FinStats has ever read the library, so those plays used to stay guessed or unknown for good.
- Restoring a FinStats backup no longer adds a play that arrived from a tracker under a different id, and still keeps two genuine viewings of the same thing minutes apart.
- A play's details name whichever tracker brought it in, rather than calling everything imported a Jellystat play.

### Performance
- **A restart is near-instant on any history.** Every start worked out who watched together over the whole history and re-decided which plays were local, both to change nothing: 24 s and 5.5 s on ten million plays. A start now does only what the last run left behind, and all of it again only after an update or when the setting behind it changed.
- **A crowd arriving at once is recorded in seconds.** Each new play, each progress save and each device was written on its own, and each ended play closed with its own look at the title's whole history; a pass now writes each kind at once. 100,000 plays starting together take 3 s, where 25,000 ending together used to take over four minutes.
- **Now playing stays quick with thousands watching.** Finding who watches together compared every stream with every other and listed every companion by name: forty seconds at 10,000 streams, and gigabytes of memory beyond. Streams are now compared within a title, and each shows a few names and how many others.
- Working out who watched together rewrote every grouped play of the history each time FinStats started, imported or saw a play end; it now writes only what changed. Finding which plays had ended no longer gets slower with the square of the number playing.
- **Recognizing a play the history already has goes through an index**, so an import of 150,000 plays takes seconds, and re-linking after a library read steps through the titles instead of reading every play while holding the database.
- **Playback insights and the overview are quicker over all time**: their independent parts are worked out side by side, the concurrency chart looks up the local day once per quarter hour instead of once per play, and genres are counted per title. On a million plays: 4.1 s to 2.4 s, and 1.6 s to 1.1 s.

### Stability
- **A library of television no longer reads as a library that has been gutted.** Reading a library makes two passes (every item, then a smaller one for the cast and crew of movies and shows only), and the check that decides whether a read can be trusted to remove what it did not see was looking at the second. On a library of television or music the two counts are nowhere near, so the check refused every read and stopped FinStats, and the install restarted and did the same again. Nothing was ever wrongly removed, but no library read could finish. If your Shows or Music library has not been picking up new titles, this is why.
- An import could fail with "database is locked" when another write (a play being refreshed) landed between its first read and its first write. Both importers take the write lock as they begin, and the database journal no longer stays as large as the largest import ever made.
- **A database file that is damaged, cut short, somebody else's or read-only is refused at once**, naming the file and saying nothing was changed, instead of 30 silent seconds; another program's database is never written into.
- A backup or pre-update snapshot interrupted half way no longer leaves a file behind, one that could take a good snapshot's place among the three kept.
- **Overwriting the place database while FinStats runs no longer crashes it**: FinStats reads from a private copy of the file.
- A Jellyfin app that reported a new device id every time could make FinStats' memory grow for as long as it ran; devices not seen for five minutes are now forgotten.
- One person keeps at most 30 signed-in sessions; the oldest is signed out at the next sign-in.

### Fixed
- **The same evening is no longer counted twice when an item has been renamed.** Re-linking history to a title that was re-added in Jellyfin could turn a play imported from a tracker into a duplicate of one already there, because the check that would have caught it ran before the id moved. It now runs again wherever ids are re-linked. Only imported plays are ever removed, never one FinStats recorded itself, and how many went is in the log. The first start of 2.0 sweeps the whole history once for the ones already there.
- **A session now follows the person as Jellyfin has them now.** An administrator Jellyfin demoted kept full access to FinStats for the rest of their 30-day session, and somebody disabled or deleted in Jellyfin stayed signed in. They now lose it as soon as FinStats reads Jellyfin's users (every 15 minutes, or at once from Settings), as API keys always do.
- Signing in writes what Jellyfin says about the person into FinStats' user list, so an imported tracker backup can no longer make somebody an administrator before the first read of the users corrects it.
- Somebody deleted in Jellyfin is marked removed even when two reads of the users fall in the same second.
- **Download errors never show a download client's password or an indexer's API key**, which Sonarr and Radarr can quote in them.
- Plays re-linked to a renamed title during a library read were not checked for watching together until the next restart; they now are, at once.

## [1.6.5] - 2026-09-24

### Added
- **A full backup is taken automatically before every upgrade.** The first time a newer FinStats opens your database, it writes a complete copy of it (your whole history, settings and all) to `data/pre-update-backups/` *before* it changes anything. If an upgrade ever breaks something, your data is safe: stop FinStats, put the copy back in place of `finstats.db`, start the version you were on, and report the bug. Nothing is lost. The newest few copies are kept; set `FINSTATS_SKIP_PREUPDATE_BACKUP=1` to turn it off if disk space is tight.

## [1.6.4] - 2026-09-24

### Added
- **Five more places to send notifications**: Telegram, Slack, Pushover, Pushbullet and e-mail, beside the webhook, Discord, ntfy and Gotify destinations already there. Each asks only for what it needs (a chat id, a user key, a mailbox), and the three that live at one service (Telegram, Pushover, Pushbullet) can only ever be reached there, so a token cannot be posted to a look-alike host. Mail goes out over TLS from the first byte or `STARTTLS`, and there is no third option.
- **Licenses**, under **Settings**: FinStats' own GPL and every third-party license it is built on (253 Rust crates, the two bundled fonts, the map outlines and the geolocation database), each text in full, as its own project wrote it. Pick a component and its license opens in the window beside the list; a crate that ships several files switches between them in place. The list is generated from the crates FinStats is actually built from, so a dependency cannot be added without its license being recorded.

## [1.6.3] - 2026-09-24

### Fixed
- The safety guard now also steps in when Jellyfin lists *no* libraries or *no* users at all (a broken read, never a normal day), which the 1.6.2 tuning had let through. Losing some libraries is still treated as ordinary; losing every one of them at once is not.

## [1.6.2] - 2026-09-24

### Fixed
- The data-integrity guard added in 1.6.1 was too eager: a library genuinely losing most of its items (a handful of clips whose files went, say) was mistaken for a broken read, so FinStats refused to update it and stopped. It now steps in only for a *clearly* broken read: a library big enough to matter that reads back completely empty, or a large one gutted to almost nothing. Everyday changes apply as before, and the "Jellyfin returned nothing" case is still caught.

## [1.6.1] - 2026-09-24

### Added
- **FinStats no longer trusts a Jellyfin read that would wipe your history.** If a library that FinStats holds thousands of items for suddenly reads back empty or nearly so (a Jellyfin upgrade that changed its API, an error dressed as an empty result), FinStats keeps the data it has, marks the sync failed (and notifies), and stops cleanly with a clear message rather than marking everything removed. Restart once Jellyfin is itself again, or set `FINSTATS_ALLOW_LIBRARY_SHRINK=1` if you really did empty a library. The same guard covers the library list and the user list.

### Security
- An `X-Forwarded-Host` header sent by a client could vouch for a foreign `Origin` and get a cross-site write past the same-origin guard. That header is trusted only behind a trusted proxy now (`FINSTATS_TRUST_PROXY`), the same rule the client-address lookup already uses. The `SameSite=Lax` session cookie was, and stays, the first line of defense.
- A personal notification destination could be aimed at `0.0.0.0` or `::`, which reach this machine. The check that keeps personal destinations pointed at public addresses now counts those as local, alongside loopback and the private ranges.

### Fixed
- The **Playback** page no longer fails to load for a library that contains a play with no recorded method (a row restored from a backup older than the column); such a play simply counts as a direct play.
- A very long word in a search or a filter is no longer a server error: SQLite refuses a `LIKE` pattern past 50,000 characters, so filter words are cut to a sane length before the query.
- The **Settings** page no longer scrolls sideways on a phone when a card reports a whole sentence back, such as the result of a restore.

## [1.6.0] - 2026-09-24

Notifications

### Added
- **Notifications** card under Settings: add a destination, check what it should hear about, press Test. No destination means no request is made to anything.
- Four kinds of destination: a plain **webhook** (JSON, documented in `docs/api.md`, optional `Authorization` header), **Discord** (an embed through a channel webhook URL), **ntfy** (ntfy.sh or your own, to a topic) and **Gotify** (your own server, with an application token). Titles travel in the message rather than in a header.
- Eleven kinds of event, each a checkbox of its own: impossible travel, an account seen in a new country, a burst of failed sign-ins, a task that failed, a backup that could not be written, something that stopped answering (Jellyfin, Sonarr, Radarr or Seerr) and when it answers again, new titles in the library (folded per show and day, as the dashboard shelf folds them), a request that became watchable, and a play beginning or ending. The last two are off by default.
- A request that became watchable names the title, who asked, and how long they waited.
- Personal destinations: grant **Be sent notifications** and somebody can add one of their own, which is sent only what they may already see: their own requests and alerts always, other people's with *see everyone's activity*, addresses with *see network details*. A personal destination must point at a public address; only an administrator may aim one inside the network.
- **Include IP addresses and places**, per destination and off by default: a message about impossible travel otherwise names places only ("Oslo, Norway and London, United Kingdom").
- **Recently sent**, in the same card: what was said, to which destination, and what the other side answered when it did not arrive. A failed message is retried four times over about an hour, and a destination that is rate-limiting is waited for.
- **The address of FinStats**, a setting for administrators, is what a notification's link is built from. Empty means messages carry no link.
- Jellyfin's own scheduled tasks on the Server page: what each one does in words rather than by the name of its code, and whether it is one of the heavy ones. A running task shows a progress bar, a percentage and how much is left; the rest show when they next run, when they last ran and whether that went well. Tasks Jellyfin hides from its own dashboard are included, and nothing in FinStats can start or stop a task.
- How much of a task is left is measured from the rate its percentage has actually moved at, against the most recent reading far enough back to mean something rather than the average of the whole run, so a task that speeds up or slows down is described by the pace it has now.
- The task lists FinStats already reads for other reasons (the library-scan check every 5 minutes, the server details every 15) feed the same measurement, so a task that has been running an hour usually has an estimate the moment the page opens. Nothing extra is asked of Jellyfin for it.
- A running task with nothing measured yet shows **ETA** and a cycling ellipsis instead of a number, and one whose percentage has not moved for half a minute reads "68% for 4m" beside it. Nothing stands in for an estimate that was not measured.
- A list of every version beside the patch notes: one click goes to any release, it marks the one being read, and on a narrow screen it becomes a row of series above the notes.

### Changed
- Patch notes no longer fold. Every series stands open and the list of versions is how you get about, instead of one group open at a time and a click to reach any other.
- **Settings → Outbound connections** lists every notification destination alongside Jellyfin and the service connections: what it is, its host, whether it is switched on, and when it last took a message.
- Nothing about collection, history or any figure on screen changes. FinStats still only ever *reads* from Jellyfin, Sonarr, Radarr and Seerr.

## [1.5.2] - 2026-09-22

### Changed
- A read of Jellyfin's session list and the reset of the clock that asked for it are one call, so the two can no longer come apart. That was the shape of the runaway-request fault found while 1.5.0 was being built.
- Proving that takes a fraction of a second instead of seven minutes against a real server, so it is checked every time anything changes. The same requests, the same history, the same figures on screen.

## [1.5.1] - 2026-09-22

### Fixed
- A transcode is recorded once, not once a second. When a play starts by transcoding and settles back to direct play, Jellyfin leaves the transcoding details on the session; each reading was compared against a value FinStats had just overwritten, so every reading looked like a change and the Activity page filled with "Transcoding" lines reading "Direct play: …" underneath.
- Lines already written are cleaned up on start-up: where a run of them says the same thing, the first is kept. A play that needed transcoding still counts as a transcode.

## [1.5.0] - 2026-09-22

WebSocket session tracking

### Changed
- FinStats keeps one connection open to Jellyfin from the moment it starts, and that is how it hears about a play. 1.4.0 shipped it as a setting, off by default, to prove itself against real servers; it is now always on. The same plays, pauses and skips, worked out by the same code.
- Nothing playing: FinStats asks Jellyfin nothing at all. An evening when nobody is watching costs no requests.
- Something playing: the session list is read once a second. That is where a pause, a seek or a track change gets its sharpness, and it is what ends a play whose client vanished without saying goodbye.
- Everything loaded paused for three readings in a row: the asking stops and the connection carries it instead, where before a paused movie cost the same question every second, around 16 MB an hour. A resume, or somebody else starting something, is answered within about a second, and paused time still never counts as watch time.
- Every outbound read asks for compressed answers and unpacks them (Jellyfin, Sonarr, Radarr and Seerr all compress when asked), which takes more than half off the two largest reads: the session list during a play, and the library read. The geolocation database is still downloaded as it is stored.
- The Jellyfin card in Settings says which of the two halves is running, and the live dot follows whether the connection is carrying rather than which half you are in.
- Only one of the two runs at a time: while FinStats is asking it tells Jellyfin to stop sending, and asks it to start again the moment the last play ends. The connection stays open throughout.
- A Jellyfin that answers the subscription with nothing is believed while it answers keep-alives: FinStats says so once, reads the session list itself meanwhile, and stays subscribed until the first push settles it. "Cannot push" and "was restarting when we asked" look alike, so silence is never a verdict.
- The fallback is untouched: a connection that closes, goes quiet or turns out not to speak this drops back to asking on a timer on the very next pass and keeps reconnecting, at the **While someone is watching, check every** and **While nothing is playing, check every** intervals.

### Added
- What the collector is doing, on `GET /api/status`: which of the four things it is at (`idle_socket`, `playing_poll`, `paused_socket`, `fallback`), whether the connection is open and subscribed, how often it is asking, how many session reads went out in the last minute, and when that last changed. Answered from memory (no request, no query), and it carries no names, titles or counts.
- Those fields are checked against each other on every pass, and a disagreement that lasts is written to the log.
- One limiter under every session read in the process: at most 2 a second and 70 a minute, with anything above that delayed, counted and logged at most once a minute. Normal watching stays well under it.

### Fixed
- Live updates really replace the polling. Switched on, 1.4.0 still asked for the session list every five seconds and reopened the connection every twenty to forty, because it judged the connection by how recently a list had arrived, and Jellyfin sends one when something *changes* and nothing in between. Liveness is now whether Jellyfin is answering at all, checked with a keep-alive about twice a minute.
- A session list that arrived while FinStats was between passes was thrown away, on the assumption that another was a second and a half behind. It is kept and used.
- **Last checked** under Settings, and the Outbound connections card, no longer go stale while the connection is quiet: Jellyfin's answer to a keep-alive is what they show.

### Removed
- The **Let Jellyfin push what is playing** setting under Settings → Collection, and `live_socket` from the settings API.
- `socket_enabled` from the collector status: there is no "switched off" any more.
- `last_reconcile_at` from the collector status, replaced by `socket_live`.

## [1.4.1] - 2026-09-22

### Changed
- Seerr is only read in full when something has changed: every five minutes FinStats asks for one row, the most recently changed request, and the pass ends there if it already knows it. That is about a kilobyte against about sixty for a page of fifty. Requests still on their way are looked at every quarter of an hour, everything is listed once a day, and a new request still appears within five minutes.
- The Sonarr and Radarr queues are read every five seconds while a page is showing them, every minute while something is in the queue and every five minutes while it is empty, instead of every minute around the clock. Opening the page, connecting a service or a new request in Seerr refreshes them at once.

## [1.4.0] - 2026-09-21

Optional WebSocket sessions, and everywhere FinStats can reach

### Added
- **Let Jellyfin push what is playing** under Settings → Collection, off until you turn it on: one connection carries the session list, and about 17,000 requests a day become almost none. The plays, pauses, skips and groups are worked out by exactly the code that worked them out before. While it is live FinStats still makes one ordinary request a minute *while something is playing*, and none when nothing is. A connection that closes, goes quiet for fifteen seconds or turns out not to speak it falls back to the timer on the next pass and keeps reconnecting.
- **Outbound connections**, a card in Settings for Jellyfin administrators: every destination FinStats can reach (your Jellyfin, the "what is my IP" service, DB-IP's database, and each Sonarr, Radarr or Seerr), with what it is for, whether it is switched on, and when it last answered. Built from what FinStats already knows, and it shows addresses only: never a key, never a base path.
- **Look up now** under Settings → Home network, for the day your public address changes.

### Changed
- The "what is my IP" lookup runs once, the first time FinStats needs an address, instead of every fifteen minutes.
- The Jellyfin card in Settings says how the collector is being told, and, when the connection is switched on but not carrying, why not.

## [1.3.0] - 2026-09-20

Sonarr, Radarr and Seerr, on one page

### Added
- **Connections** under Settings, for Jellyfin administrators: **Sonarr**, **Radarr** and **Seerr** (or Jellyseerr/Overseerr), several of a kind, each tested before it is saved. Your download client needs no setup of its own, because Sonarr and Radarr already talk to it and FinStats reads what they know.
- **Requests**: who asked for what, how long it took to arrive, and whether they ever watched it. Tiles for titles waiting and the typical wait, a chart of how that changed month by month, and lists of what arrived weeks ago and was never played, and who asks for the most.
- **Upcoming**: new episodes and movie releases from Sonarr and Radarr as an agenda by day, marked with whether *you* watch that show and, for people who may see everyone, who else does. A show counts as watched when somebody played an episode of it in the last four months. A "Coming up" row on the dashboard, one per profile for the shows that person watches, and what is next for a title on its own page.
- **Downloads**: the live queue of every Sonarr and Radarr (what it is, how far along, how fast, what went wrong on import), with the person who asked for it beside it. A season pack is one line however many episodes it holds, and what needs attention is on top. Below it, what came in over a week, a month or a year by indexer, quality and download client, and which downloads failed. The dashboard shows the same list, shortened.
- **See what is downloading**, a new permission. Without it people still see how far their *own* request has got and how long is left, and nothing else: no release names, no speeds, no other downloads. Other people's requests need *See everyone's activity*.

### Changed
- FinStats sends `GET` to these services and nothing else: there is no code in it that could approve a request, start a search, or add, pause or remove a download.
- Their API keys are stored in FinStats' own database, never sent back to the browser, never written to a log and never part of a backup. No redirect is followed, so a key cannot travel somewhere you did not enter, and certificates are verified unless you switch that off for one connection.

## [1.2.2] - 2026-09-20

### Added
- Audio and subtitle languages on every movie and episode ("Audio: Japanese · English").
- How far a dub goes: a show or season says how many of its episodes have each language ("English: 13 of 26 episodes"), and the episode list has an **Audio** column.
- **Audio languages** and **Subtitle languages** on library pages: how many files can be played in each.
- FinStats re-reads the library once after this update to pick the languages up. It never says "dubbed", because Jellyfin does not give a title's original language, and a track without a language tag is listed as "Unknown".

## [1.2.1] - 2026-09-20

### Changed
- The pictures in the README are retaken at this version, with a new one of the **Security** page. Nothing in the app changes.

## [1.2.0] - 2026-09-20

Where people watch from, on a map

### Added
- **Security page**, for people who may see network details and everyone's activity: a world map with a dot for every place your users watch from, sized by how much happens there. Home is green, places away are purple, live streams pulse and failed sign-ins from outside are red. Drag to move, zoom with the buttons, the keys or Ctrl + wheel, and overlapping dots merge until you zoom in. Below it, every place with its people, plays, watch time and sign-ins, and the countries by plays.
- **Impossible travel**: an alert when one account is seen in two places no flight connects, or in two distant places at once, with both sightings, the distance, the time between them and the speed that would have taken. **Show on map** draws the trip.
- **New country**: the first time someone plays or signs in from a country they have not been seen in.
- Resolve an alert with a note, or mute a pair of places for that person, for a VPN or a phone whose carrier sits in the capital. Alerts found in old history, after an import or on a fresh database, are filed as resolved rather than flooding the list. Alerts and what you decided about them are part of backups.
- Places come from a city database read locally: no address is ever sent anywhere, and the map is drawn from outlines bundled with FinStats rather than a map service. Download DB-IP's free database from the Security page or **Settings → Security**, let FinStats refresh it monthly (off until you switch it on), or drop your own `.mmdb` (DB-IP, MaxMind GeoLite2-City) into `data/geoip/`. `FINSTATS_GEOIP_DB` names a file elsewhere.
- **Settings → Security**: the database in use, the monthly update, and how fast (900 km/h) and how far apart (500 km) two sightings must be to count as impossible travel. City databases are often a few hundred kilometers off, which is what the distance is for.

## [1.1.3] - 2026-09-20

### Added
- Ctrl+Space also searches the cast and crew of everything in your library, under **Cast and crew**, with their photo, whether they act or direct, and how many of your titles they are in; choosing one opens their page. As forgiving as the title search (words in any order, accents ignored, a slip of the finger allowed), and when several match equally well, the one in more of your titles comes first.

## [1.1.2] - 2026-09-20

### Added
- **Recently added** on the dashboard, above the Activity chart: the 30 newest arrivals as a row of posters you can scroll sideways, with arrows on a computer. Each says when it arrived and what it is (a movie, an album, or "Season 4 · 3 episodes"), and a single new episode says which one, with the season's own poster when it has one.
- **Shift + mouse wheel** and the arrow keys move one poster, Page Up and Page Down a screenful, Home and End go to either end, and swiping works. The plain wheel still scrolls the page.
- New episodes of the same show that arrive on the same day share one entry, and a whole show added at once is one entry ("3 seasons · 60 episodes"), so one big import does not push everything else off the list.
- The row ignores the dashboard's time range and person, since it is about the library and not about plays, and hides itself while the library is empty.

## [1.1.1] - 2026-09-20

### Added
- Pages open at once: a moment after FinStats has loaded it quietly fetches what you are likely to open next (the dashboard, your profile and timeline, Activity, Users, Libraries and each library, Playback, the server pages, the recap and the most active people), so opening one shows it immediately and it still refreshes behind the scenes.
- Movies, shows and cast members are fetched on intent only, as there are thousands of them: resting the pointer on a link, touching it or reaching it with the keyboard fetches that one page.
- It waits until the page you opened has finished loading, works one page at a time while the browser is idle, pauses in a background tab, does nothing on a data-saver or very slow connection, and is forgotten when you sign out.
- A small **Repo** link with the GitHub mark in the status bar, next to the version.

### Fixed
- The **Timeline** forgot which libraries were switched off when the page was reloaded or opened from a bookmark, although the choice was in the address.

## [1.1.0] - 2026-09-20

A timeline of everything you have watched

### Added
- **Timeline**, next to **Overview** on every profile: your watching as one trail from today back to the first play FinStats knows about, with an evening of episodes folded into a single stop. Each stop is a poster with what was watched and when ("Season 2 · Episodes 3-6", a movie and whether it took more than one sitting, or an album and how many tracks), and opens the title.
- The trail follows the width of the window: three stops to a row on a wide screen, two on a narrower one, every other row running backwards with a bend joining it to the next, down to a single straight line on a phone. The first stop of each month carries the month.
- Older stops load by themselves as you scroll, all the way back to where the history starts.
- **Libraries** switches above the trail leave out what you do not want to see, such as music, and the choice is part of the address.
- Something that is still playing says **Playing now**.
- You see your own timeline; other people's need the "see everyone" permission.

## [1.0.5] - 2026-09-20

### Added
- Downgrade protection: the database remembers the newest FinStats version that has opened it, and an older version refuses to start on it instead of quietly working on data it does not fully understand. The message says what to do. Versions up to 1.0.4 were released before this check existed.

## [1.0.4] - 2026-09-20

### Fixed
- In a play's details, the copy button next to a long **Device ID** had dropped onto a line of its own.
- On the Playback page the last column of **Which clients transcode** was cut off ("Transc…"); two-word headers wrap now.

### Changed
- The screenshots in the README are current again, having still shown version 0.5.0.

## [1.0.3] - 2026-09-20

### Added
- An episode page shows that episode's own picture, the one Jellyfin shows in its episode list, instead of the show's poster. An episode Jellyfin has no picture for keeps the poster.

## [1.0.2] - 2026-09-20

### Fixed
- In **Patch notes**, the v0.9 and v0.10 groups had no headline next to their version. A group's headline is now always the first sentence of what its first release was about, so a long introduction is not cut off mid-sentence.

## [1.0.1] - 2026-09-20

### Fixed
- The published image would not start on a fresh machine: "unable to open database file: /data/finstats.db", after hanging for half a minute. Docker creates a missing `data` folder as root and FinStats runs as an ordinary user. The container now makes the folder its own and then drops to that user, so `docker run` works on the first try. For files owned by someone other than user 1000, set `PUID` and `PGID`; `--user` works as before.
- A data folder that really cannot be written is reported at once, with the command that fixes it, instead of 30 seconds later as a database error.

## [1.0.0] - 2026-09-20

Ready for everyone

### Added
- A ready-made image, now at `ghcr.io/finstats/finstats`, for 64-bit Intel/AMD and ARM machines (a Raspberry Pi 4 or 5 works): `:latest` is the newest release, a version tag stays where it is, and `:edge` is the development version.
- Every release appears on the project's GitHub releases page with these patch notes.

### Changed
- Version numbers now mean what they say: 1.x updates will not break your data, your backups or your settings.
- The Docker Compose file and all instructions use the published image. A self-built `finstats:latest` only needs the image name changed; the `data` folder carries over untouched.

## [0.10.2] - 2026-09-20

### Fixed
- On a phone, Settings and the page of a show could scroll sideways: a label meant only for screen readers escaped its table, and the episode lists and the cast row did the same. They scroll inside themselves now.
- The recap no longer scrolls sideways when a chapter's background word is wider than the page.
- A long "watching on…" line under **Now playing** ends in an ellipsis instead of being cut mid-letter.
- The poster in front of each show on a profile was a second, nameless link for screen readers; it is hidden from them and the title next to it is the link.

## [0.10.1] - 2026-09-20

### Fixed
- Downloading a backup failed in the browser ("the source file could not be read" in Firefox) with nothing on the page to say why: FinStats was compressing a backup, which is already compressed, a second time, and the doubly-packed transfer broke off before the end. Backups are sent as they are, with their size up front, so the browser can show real progress.

## [0.10.0] - 2026-09-20

Backups, and moving to a new install

### Added
- A backup every week, newest five kept: every play with its pause-and-skip timeline, seen marks, permissions, home addresses, the server log and your settings, in one small file, a few hundred KB for thousands of plays. **Settings → Backups** lists them with a **Download** button each, makes one on demand, and sets how often and how many. They live in the `backups` folder of your data directory. A backup holds no Jellyfin API key and no sign-in session, but it is a complete viewing history with IP addresses, so keep it somewhere private.
- Restoring merges rather than overwrites: plays already there are skipped, so it is safe to do twice or into an instance that has been running for a while. Uncheck "Also restore settings and permissions" for the history only. Backups work across versions in both directions. From a terminal: `finstats backup` and `finstats restore <file>`.

### Changed
- Collection checks every second while someone is watching and every 5 seconds while nobody is, where it used to be every 5 seconds throughout, so pauses, skips and track changes are recorded to the second. Both are under **Settings → Collection**; a changed old interval needs setting again.

### Fixed
- An IP address in a play's details broke across two lines in the middle of the address. The Local/Remote mark moves underneath when there is no room.

## [0.9.1] - 2026-09-20

### Fixed
- People at home were shown as remote. A device on your own network that reaches Jellyfin through its public name, such as a reverse proxy or a domain, arrives with the household's public IP, and only private addresses counted as local. FinStats now learns the public address and counts those plays as local for the whole history, and it remembers earlier addresses.

### Added
- **Settings → Home network**: the addresses FinStats treats as home, adding your own (an earlier address, a second home, a VPN exit), or switching the lookup off. The lookup asks a plain "what is my IP" service every 15 minutes, trying several (Amazon, Cloudflare and others) because ad-blocking DNS such as Pi-hole often blocks them, and one of them needs no DNS at all. The request contains nothing about you or your server, and with the switch off FinStats talks to nothing but Jellyfin. `FINSTATS_PUBLIC_IP_URL` sets a service of your own.

## [0.9.0] - 2026-09-20

Every table, in the order you want

### Added
- Every table sorts: click a header to sort by it, again to turn it around, a third time for the original order. Cell meaning is understood, so "3d 2h" sorts as time and "1.4 GB" as size, and empty cells go last. It covers the user list, watchers, episodes, devices, plugins, scheduled tasks, the table view of every chart, the permission matrix, and the bar lists (codecs, resolutions, clients and the rest), which get a slim header of their own.
- Activity and the Server log sort across all their pages rather than the rows on screen, and the order is kept in the address, so it survives a reload or a shared link.
- Tables of ten rows or more get a small filter field above them.

## [0.8.2] - 2026-09-20

### Changed
- The recap's year picker is the same switch as every other range picker in FinStats (7d · 30d · 90d …).

## [0.8.1] - 2026-09-19

### Added
- Pages for actors and directors, from the recap's "Most watched people" or the new **Cast & crew** row on any movie, show or episode: everything they are in on your server, how much has been watched and by whom, and what is still waiting. It follows the time range you pick, people who may only see their own statistics see only their own watching there, and Esc takes you back.

## [0.8.0] - 2026-09-19

The recap has a new look, and more to say

### Added
- **Most watched people**: the actors you spent the most time with and the directors behind what you watched, as a row of portraits. Cast and crew are read along with the library and appear after the first library read following this update.
- **Your year in days**: every day of the year as one square, brighter the more you watched, with your longest streak and biggest day above it. Hover a day, or walk the calendar with the arrow keys, to see what it held.
- **By the numbers**: plays, watch time, different titles, days watched, longest streak and how much was a **rewatch**, plus how the year splits between episodes, movies and music.
- The genre chapter says how many genres you touched and how large a share the top one took.

### Changed
- A new design: it opens on your year "replayed", the headline beside the posters that filled it, over a waveform of the year with one bar per week and the loudest lit, and you pick the year right above it. Every chapter has a headline with its key word in violet, a sentence that carries the figures, and the chapter's word standing large and faint behind it. It ends the way movies do, with the credits: starring, directed by, screened on, running time.
- Hours, weekdays and months share one **Activity patterns** chapter with a switch between them, and the headline follows what you are looking at ("Friday took the crown").

### Fixed
- **Now playing** on the dashboard was left blank when nobody was watching, so the heading seemed to belong to the filters under it. Its "Nothing is playing right now" box is back.

## [0.7.10] - 2026-09-19

### Added
- Library artwork: each library card, and the library's own page, shows the picture Jellyfin uses for it, through FinStats' image proxy like the posters. A library without one keeps its icon.

## [0.7.9] - 2026-09-19

### Changed
- The Genres card opens as the **list** again, with the radar as the second option on the switch. An existing choice is kept.

## [0.7.8] - 2026-09-19

### Added
- A radar view for the Genres card, on the dashboard and on profiles: one spoke per genre, switched between **Radar** and **List** in the card's corner, and the choice is remembered. Hovering a point, or using the arrow keys, shows that genre's watch time and share.

## [0.7.7] - 2026-09-19

### Fixed
- Movies that belong to a collection were shown as "No longer in library". With *group movies into collections* switched on, Jellyfin hands out the collection instead of the movies inside it, so FinStats never saw them; on one server that hid 556 of 1,238 items in the Movies library. FinStats now asks for the movies themselves, and the read this update triggers brings them back and re-attaches their plays.

## [0.7.6] - 2026-09-19

### Changed
- On profiles the **Shows** card moved down to just above Genres, so a long list of shows no longer pushes the watch time, activity chart and top titles out of sight. The day streaks stay at the top, and a show you have opened stays open when you change the time range.

## [0.7.5] - 2026-09-19

### Changed
- Search matches word by word, in any order, with anything in between, instead of needing the exact phrase, so "alya hides" finds *Alya Sometimes Hides Her Feelings in Russian*. Case, accents and punctuation do not matter, a leading "The" is ignored, and a slip of the finger is forgiven ("mentalsit" finds *The Mentalist*); words of three letters or fewer still have to be typed right. Better matches rank first, and music is also found by its artist.
- The search boxes on Activity and the Server log match word by word across all their columns: "alya opera" finds plays of that show in Opera.

## [0.7.4] - 2026-09-19

### Changed
- Patch notes are grouped by series: every `0.x` series is one fold holding its releases, with what the series was about, how many there are and when. Only the newest starts open, and a closed fold still shows which one you are running.

## [0.7.3] - 2026-09-19

### Fixed
- The Now playing clock hesitated every few seconds: the 5-second refresh was also repainting it, so whenever the server was a fraction ahead the number moved early and then stood still for a second. Only the once-a-second tick moves it now, by exactly one second (measured 999 to 1001 ms apart), and the refresh still corrects after a pause, a skip or real drift, landing on the tick.

## [0.7.2] - 2026-09-19

### Added
- Group watching, live: each Now playing card says "With maria" while people are watching the same thing together, where a group used to be recognized only once the plays had ended. Live, people count as together when they are on the same title and either started within the group window or are at nearly the same position, which still works if FinStats was restarted mid-stream.

## [0.7.1] - 2026-09-19

### Changed
- Now playing counts every second: the clock ticks and the bar glides in between, instead of jumping each time the server is asked. The server is still asked every 5 seconds and stays the source of truth: the display re-syncs on a pause, a skip or when the server is ahead, but not for a position merely a few seconds stale, since clients report only every ten seconds or so. Paused streams stand still.

## [0.7.0] - 2026-09-19

Who watches together

### Added
- Group watching: when different people start the same title at the same time, FinStats counts it as watching together. A **Watched together** card on the dashboard shows the groups, the titles they share and their hours together, each profile shows who that person watches with most, shared plays carry a small people mark in Activity, and the play details say who it was watched with. It works on your whole history, imported plays included.
- A setting for how close together the starts must be, 60 seconds by default: about a third of genuine group sessions start 6 to 60 seconds apart. People also have to keep watching alongside each other for a couple of minutes, so two people opening the same episode by coincidence is not a group.

### Changed
- Search opens with **Ctrl + Space** instead of Ctrl/⌘ + K.

## [0.6.1] - 2026-09-19

### Added
- Administrators can open another person's recap, at the top of the Recap page or with **Open recap** on their profile. It then reads about them by name instead of "you".

### Changed
- Everyone else still sees only their own recap, whatever permissions they hold, and there is still no recap of the whole server.

## [0.6.0] - 2026-09-19

Your profile, and where you are in every show

### Added
- Show progress on profiles: every series you have touched as a bar with one segment per episode (seen, started or not yet), openable season by season, sorted by how close you are to finishing, with separate views for finished shows and everything.
- **Mark as seen** on your own profile, per episode, season or show, for what you watched while nothing was recording. Jellyfin's own played marks are used as well. Marks stay in FinStats and never change anything in Jellyfin; a recorded play cannot be unmarked, your own marks can.
- Day streaks on profiles: your longest run of days in a row with a play, your current streak, and how many days you have watched something.
- **My profile** in the sidebar.
- Activity shows where playback stopped (for example `44:15 / 45:00`) under the progress bar, and the date and time under "3h ago". Plays imported from Jellystat have no stop position, because Jellystat never recorded one.

### Changed
- Episodes that are missing or have not aired yet are no longer treated as part of your library. Jellyfin lists them as placeholders without a file, and they used to count toward episode totals.

## [0.5.1] - 2026-09-19

### Added
- A logo: a play button sliced into three chart bars, in the sidebar and on the sign-in screens, as a sharp SVG with a multi-size `favicon.ico` for browsers and bookmark bars that want one, plus a home-screen icon for phones and tablets.

## [0.5.0] - 2026-09-19

You decide who sees what

### Added
- Permissions under Settings → Access, for everyone at once or person by person: **see everyone's activity** (other people's statistics and history, the Users page, every live stream), **see network details** (IP addresses, device ids, local or remote), **see the server** (the Server page, the server log, failed sign-ins, file paths) and **manage FinStats** (settings, tasks, import, deleting plays).
- Sign-in per person, to let a few people in without opening FinStats to every Jellyfin user.
- Changes apply immediately, including taking access away, and everything is enforced by the server rather than by hiding buttons.

### Changed
- Jellyfin administrators still have everything and are the only ones who can change permissions; someone who may manage FinStats cannot grant anything, to themselves or anyone else.
- The year recap stays personal whatever is granted.
- Nothing changes for existing installs until you grant something.

## [0.4.5] - 2026-09-19

### Changed
- FinStats is licensed under the **GNU General Public License v3.0**. No earlier version was ever published, so nothing was released under different terms. The licenses of the bundled fonts ship alongside them.

## [0.4.4] - 2026-09-19

### Added
- Esc steps back: on an opened library, user or title it returns you to where you came from, with the list exactly as you left it. Anything open closes first (play details, search, a dropdown, the mobile menu), and Esc is left alone while you are typing or using a chart with the keyboard.

## [0.4.3] - 2026-09-19

### Changed
- FinStats remembers what each page last showed: going back to a profile, a library or a time range you have already looked at paints it immediately, profile picture and all, while fresh numbers load behind it, and the page only redraws if something changed. What is remembered lives in the browser tab and is dropped when you sign out or change anything.
- Loading placeholders appear only when loading is actually slow. Before, every page showed them for at least a third of a second.

### Fixed
- Libraries that were deleted in Jellyfin and never had a play are no longer listed. A deleted library with history is still shown, marked as removed.

## [0.4.2] - 2026-09-19

### Fixed
- On the Users page the **Admin** tag sat on its own line and made that row taller than the others. Tags sit beside the name now.

## [0.4.1] - 2026-09-19

### Fixed
- The word "null" no longer appears under the dashboard title outside December and January, when there is no recap banner to show.

## [0.4.0] - 2026-09-19

See what changed without leaving the app

### Added
- **Patch notes** tab showing every release, with the version you are running marked.
- The version in the status bar links to it, and the tab shows a dot after an update until you have looked.

### Changed
- Re-attaching history to renamed items is far faster: 18 seconds to a third of a second with 666 orphaned titles, so start-up stays instant as history grows.

## [0.3.3] - 2026-09-19

### Changed
- The library is re-read right after Jellyfin's **Scan Media Library** task finishes, never on a separate timer and never while a scan is running. FinStats has always been read-only toward Jellyfin, and it never starts a scan there.
- A weekly safety-net read covers servers that rely on real-time monitoring, where the scan task may never run.
- The old interval is now only a fallback, for when following is switched off or the server reports no scan task.

### Added
- **Follow Jellyfin's library scan** switch under Settings → Collection, on by default.

## [0.3.2] - 2026-09-19

### Fixed
- History survives renames. Jellyfin gives a renamed file a new id, which used to strand its earlier plays under the raw folder name (`Title (2010) [tmdbid-…] [imdbid-…]`) with no poster. Those plays are re-attached to the current library entry: by TMDB/IMDb/TVDB id when the old name carries one, otherwise by cleaned title and year, and episodes by series plus season and episode number. A match has to be unambiguous, so titles that were really deleted stay as they are.
- Live TV channels imported from Jellystat were counted as movies, because Jellystat records no item type. They are recognized as Live TV, and new Live TV plays are recorded with Jellyfin's own type.

### Changed
- Live TV is left out of the recap entirely: top lists, totals, persona, records and rank.

### Added
- `finstats relink` to re-attach history on demand. It also runs at start-up and after every library read.

## [0.3.1] - 2026-09-19

### Changed
- The recap is strictly personal: everyone, administrators included, sees only their own, and the "Everyone" view, the user switcher and the server chapter are gone.
- The recap opens on the year that is "ready": the current year during December, otherwise the previous one. Other years and "Last 12 months" remain one click away.

## [0.3.0] - 2026-09-19

Your year in review

### Added
- **Recap** tab, a scrolling story of a year: hours watched, top shows, movies, tracks and genres, and a viewing persona (night owl, early bird, weekend warrior, binge watcher, movie buff, music lover, creature of habit) with hour-of-day and weekday charts.
- The year month by month, with the title that defined each month.
- Records: biggest day, biggest binge, longest daily streak, longest single play, most rewatched title, first play of the year and the oldest title watched.
- Discovery: new shows started, movies and episodes finished, and the shows that got exactly one episode.
- A one-line banner on the dashboard in December and January when a recap is ready.

## [0.2.0] - 2026-09-19

More than Jellystat ever recorded

### Added
- A timeline for every play: start, pause, resume, skip, audio and subtitle switches, direct play turning into a transcode, and stop. Plus pause and skip counts, where playback resumed from, and whether the viewer was on the local network.
- **Server** tab: Jellyfin version, pending updates and restarts, disk usage per library (Jellyfin 10.11+), plugins, scheduled task results and every registered device.
- **Playback** insights: concurrent streams over time, which clients force transcodes, how far people get before stopping, local versus remote plays and viewing behavior.
- What your library is made of: resolutions, codecs, dynamic range, containers, titles per decade, additions per month, the largest titles, and the titles nobody has ever watched, checked against both FinStats' history and Jellyfin's own played flags.
- Dashboard: peak concurrent streams, estimated data streamed, share of remote plays, genres by watch time and failed sign-ins.
- Item pages: IMDb and TMDB links, studios, bit depth and frame rate, and who has the title marked as played in Jellyfin.
- User pages: genres, and the movies, episodes and favorites Jellyfin has on record.

### Fixed
- The time label on a now-playing card no longer spills outside the card.
- Long labels on the Playback page were cut off too early.
- A series that has left the library still shows its season and episode list.

## [0.1.0] - 2026-09-19

First release

### Added
- Live collection from Jellyfin's sessions: user, title, client, device, IP address, play method, transcode reasons and hardware acceleration, video, audio and subtitle details, and time watched versus time paused.
- Sign-in with your Jellyfin account. A two-step setup creates FinStats' own API key, and passwords are never stored. Non-admin users can optionally sign in to see only their own statistics.
- Dashboard, Activity, Users, Libraries, Playback and Server log pages, a command palette (Ctrl/⌘ K) and a live status bar.
- Jellystat import: large backups stream to disk and import in seconds, and importing the same file twice is safe.
- A single small binary with an embedded web UI and one SQLite file, plus a Docker image.
