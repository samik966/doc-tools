# 0011. Offline use through an own service worker

- Status: accepted
- Date: 2026-12-22

## Context
Every tool runs on the device, so nothing but the app's own files needs the network. GitHub Pages serves them with `Cache-Control: max-age=600`, so without a service worker the app doesn't open offline, and a revisit after ten minutes revalidates every file. The app should open and run offline after a visit, be installable, and move to a new release without breaking a page that is in the middle of a job.

The release is 83 files: about 190 KB of page code, styles, interface font and icons, 1.8 MB of wasm engines (1.2 MB of it the render engine) and 1.9 MB of document fonts for Word to PDF. All are content-hashed by Vite except the page, the manifest and the icons.

## Options
| Option | Cost | Notes |
|---|---|---|
| No service worker | 0 | No offline use; not installable in every browser |
| `vite-plugin-pwa` (Workbox) | Workbox runtime of about 5 KB gzip in the worker, plus a build dependency tree | General-purpose strategies and plugins, almost none of which this app uses |
| Own service worker and build plugin | `sw.js` 1.9 KB gzip; about 270 lines, page side included | Only what the app needs: one cache per release, cache first, carry-over between releases |

What to store at install:
| Choice | First-visit download | Offline |
|---|---|---|
| Everything | about 4 MB | Every tool, at once |
| Shell, the rest on first use | about 80 KB beyond what the home page loads | Every tool once used; any tool page opens |

## Decision
An own service worker (`web/src/sw/sw.ts`), built by a Vite plugin (`web/vite/offline.ts`) as `sw.js` at the site root with the release's file list prepended. No dependency.

- **One cache per release**, named by a hash of all its files, so any change gives new service worker bytes and the browser installs it.
- **Install** stores the shell: the page, every script and stylesheet, the interface font, the manifest and icons. Files the previous release cached and this one keeps are copied, not downloaded; a changed file the previous release had fetched on demand (an engine, a font) is downloaded again, best effort, so a tool that worked offline keeps working after an update. Files fetched on demand are matched across releases by their name without the hash; the build fails if two such names collide.
- **Requests** for the page and for the release's files are answered from the cache, else from the network; a hashed file fetched on demand is stored as it streams to the page. Other requests aren't handled.
- **Updates wait.** A new release installs in the background and waits until the page asks it to take over (`UpdateNotice`: "A new version is ready", Reload or Later); the page then reloads under it. The old cache is deleted only when the new release activates, so the open page keeps loading its own release's tool code. The page checks for a release when it becomes visible, at most every 30 minutes.
- **Install** as an app through `manifest.webmanifest` (standalone display, PNG icons at 192 and 512, a maskable icon, an Apple touch icon).
- An engine that can't be downloaded while the device is offline is reported as such ("needs a connection the first time"), not as an engine error.

## Consequences
- A first visit downloads about 80 KB more in the background after the page has loaded. Revisits make no requests but the service worker's update check.
- Storage grows with the tools used: up to about 4 MB with every tool used, replaced, not added to, on each release.
- The service worker is registered in production builds only; the dev server is unaffected.
- `sw.js` has its own size budget (`serviceWorker`), and `web/src/sw/` may import only its own files.
- e2e tests run with the service worker active. `offline.spec.ts` covers an offline reload and a tool run offline, the install manifest, and an update from an older release, including the carry-over of a used engine.
