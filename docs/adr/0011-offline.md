# 0011. Offline use through an own service worker

- Status: accepted
- Date: 2026-12-22

## Context
Every tool runs on the device, so nothing but the app's own files needs the network. GitHub Pages serves them with `Cache-Control: max-age=600`, so without a service worker the app doesn't open offline, and a revisit after ten minutes revalidates every file. The app should open and run offline after a visit, be installable, and move to a new release without breaking a page in the middle of a job.

A release is the page, the manifest, four icons and 79 content-hashed files under `assets/`. Transfer sizes, gzip: about 190 KB of page code, styles and interface font; 1.8 MB of wasm engines (1.2 MB of it the render engine); 1.8 MB of document fonts for Word to PDF, of which 0.7 MB covers Latin text.

## Options
| Option | Cost | Notes |
|---|---|---|
| No service worker | 0 | No offline use; not installable in every browser |
| `vite-plugin-pwa` (Workbox) | Workbox runtime of about 5 KB gzip in the worker, plus a build dependency tree | General-purpose strategies, almost none of which this app uses |
| Own service worker and build plugin | `sw.js` 2.5 KB gzip; about 400 lines with the page side | Only what the app needs: shared and per-release caches, cache first, carry-over between releases |

What to store at install:
| Choice | First-visit download | Offline |
|---|---|---|
| Everything | about 4 MB | Every tool, at once |
| Shell, the rest on first use | about 80 KB beyond what the home page loads | Every tool once used; any tool page opens |

## Decision
An own service worker (`web/src/sw/sw.ts`), built by a Vite plugin (`web/vite/offline.ts`) as `sw.js` at the site root with the release's file list and the page's SHA-256 prepended. No dependency.

- **Two kinds of cache.** Content-hashed files (`assets/…`) live in one cache shared by every release: a hashed file never changes, so a release adds only its new files and copies nothing. The page, manifest and icons, whose names stay, live in a small cache per release, named by a hash of all the release's files; any change gives new service worker bytes, and the browser installs it.
- **Install** stores the shell: the page, every script and stylesheet, the interface font, the manifest and icons. Only the page, manifest and icons are revalidated; hashed files come from the HTTP cache when there. The page must hash to this release's digest, so a CDN edge still serving the earlier page fails the install, which the browser retries later. A failed install leaves no cache behind.
- **Carry-over.** A changed file fetched on demand before (an engine, a font) is downloaded again at install, best effort and not on a connection set to save data, so a tool that worked offline keeps working after an update. Such files are matched across releases by their name without the hash; the build fails if two of these names collide.
- **Requests** for the page and for hashed files are answered from the caches, else the network; a hashed file of this release is stored as it streams to the page. Other requests aren't handled.
- **First visit.** Registration waits for the page's `load`, and the worker takes the page once the shell is stored. The page then sends it the files it loaded meanwhile (the home picture, a tool opened at once), which are stored too. An engine fetched by a worker in those first seconds isn't listed and is stored on its next use.
- **Word to PDF's fonts.** After its first conversion, the fonts for Latin text that no document has needed yet are fetched once, so that the worker stores them (0.7 MB). Fonts for other scripts stay on demand.
- **Updates wait.** A new release installs in the background and waits until a page asks it to take over (`UpdateNotice`: "A new version is ready", Reload or Later); that page reloads under it. Other open tabs are taken over too but keep running their release: on activation a release deletes the page caches and hashed files of every earlier release but the one active until now, which stays until the next update; their Reload only reloads. The page checks for a release when it becomes visible, at most every 30 minutes, and watches an install the browser started at navigation.
- **Install** as an app through `manifest.webmanifest` (standalone display, PNG icons at 192 and 512, a maskable icon, an Apple touch icon).
- **Engines** load through `platform/load-once.ts`: a failed download is reported as such ("isn't stored on this device yet and couldn't be downloaded") and tried again on the next call.

## Consequences
- A first visit downloads about 80 KB more in the background after the page has loaded. Revisits make no requests but the service worker's update check.
- Cache Storage holds bodies decompressed: about 0.4 MB for the shell, up to about 6.4 MB with every tool used and every document font fetched. An update adds only the files it changes; those of the release before stay until the next update.
- Browsers may evict the caches under storage pressure, and Safari after weeks without use; the app then needs the network again, as on a first visit. Persistent storage isn't requested.
- The service worker is registered in production builds only; the dev server is unaffected.
- `sw.js` has its own size budget (`serviceWorker`), and `web/src/sw/` may import only its own files.
- The plan of an install and of an activation are pure functions (`web/src/sw/plan.ts`) with unit tests.
- e2e tests run with the service worker active. `offline.spec.ts` covers an offline reload and a tool run offline, an unused tool offline and then online, Word to PDF offline, the install manifest, a rejected page from another release, and updates in one and two tabs, including the carry-over of a used engine.
