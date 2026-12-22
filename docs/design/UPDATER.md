# In-app updater: design draft

Status: DRAFT for decision. Nothing here is built. HiWave has no updater today (the packaging PR, #2125,
ships none on purpose). This proposes one that is small, honest about the network, and safe when the
build is unsigned.

## What it does
1. **Check**: at most once a day, and on "Check for updates" in Settings, fetch a signed feed.
2. **Download**: if the feed names a newer version for this machine, download the archive to the
   app's cache directory and verify it.
3. **Install on quit**: when the user quits (or picks "Restart to update"), a helper swaps the app
   bundle and relaunches it.

Development builds ("dev build" on the About page, no `HIWAVE_BUILD_COMMIT`) never check.

## Feed
One static file per channel, served from the GitHub release assets (only `stable` for now):
`https://github.com/hiwavebrowser/hiwave-macos/releases/latest/download/update-stable.json`, plus
`update-stable.json.sig`.

```json
{
  "schema": 1,
  "channel": "stable",
  "version": "1.8.0",
  "commit": "<40 hex>",
  "published": "2026-12-26T00:00:00Z",
  "expires": "2027-01-09T00:00:00Z",
  "min_macos": "13.0",
  "builds": [
    { "arch": "arm64", "url": "https://github.com/.../HiWave-1.8.0-arm64.app.zip",
      "size": 123456789, "sha256": "<64 hex>", "signing": "adhoc" }
  ],
  "notes_url": "https://github.com/hiwavebrowser/hiwave-macos/releases/tag/v1.8.0"
}
```

- The archive is a zip of `HiWave.app`, made with `ditto -c -k --keepParent`, so code signatures and
  extended attributes survive. The DMG remains the first-install download.
- The request carries no cookies, no identifiers and no query string, with HiWave's usual user agent.
  The server learns only that some HiWave checked.

## Trust: signature check
- **Feed signature**: Ed25519 over the exact feed bytes. The public key is a constant in the app; the
  private key stays offline with the release owner, and the release script signs. Verification uses
  `ring` (already in the tree through rustls), so there is no new crate, only a direct dependency
  line.
- **Refuse unless all of these hold**:
  - the signature verifies;
  - `schema` is known;
  - `version` is greater than the running version (no downgrades);
  - `published` is not older than the last feed accepted (no replays);
  - `expires` is in the future (a frozen mirror cannot hold users back forever);
  - the download's size and SHA-256 match.
- **Developer ID builds** (when `HIWAVE_SIGN_IDENTITY` is used): also require that
  `codesign --verify --deep --strict` passes on the unpacked app, and that its team identifier equals
  the running app's. Either key alone is then not enough.
- **Size cap**: feed 64 KiB, archive 1 GiB. Downloads use HTTPS only, with redirects only to
  `github.com` and `objects.githubusercontent.com`.

## Swap and relaunch
1. Unpack with `ditto -x -k` into `<cache>/updates/<version>/`, then verify as above.
2. On quit, the app starts the *new* bundle's binary as the helper
   (`HiWave --apply-update <staged app> <installed app> <pid>`), then exits.
3. The helper waits for the pid to exit (with a timeout). It then:
   - renames the installed bundle to `<cache>/updates/previous/HiWave.app`;
   - renames the staged one into place (same volume: atomic `rename(2)`; across volumes: copy, then
     rename);
   - relaunches with `open`.
4. **Rollback**: the new version writes a "started" marker once its first window is up. If two
   launches in a row end before the marker, the next launch offers to put `previous` back. `previous`
   is deleted after one good launch.
5. **When not to swap** (show "Download ready" and open the release page instead):
   - the app runs translocated (started from the DMG or Downloads): Gatekeeper path randomisation;
   - the install folder is not writable by the user (an admin install): no privilege prompt in v1;
   - another HiWave process is running.

## Unsigned (ad-hoc) builds: today's default
- The Ed25519 feed key is the only trust root, which is why the feed must be signed.
- A file our own downloader writes gets no quarantine attribute, so an updated ad-hoc app is not
  checked by Gatekeeper. The feed signature is what stands in for it; we must never fetch an
  archive the feed did not name.
- Each ad-hoc build has a new code identity. Keychain items the app created ask again after an
  update, and any privacy permissions (camera, microphone) are asked again.
- **Proposal**: ad-hoc builds *check and notify* only ("HiWave 1.8.0 is available", with a link to
  the release). Developer ID builds get the full download and swap. That keeps the risky path behind
  the stronger identity.

## Settings and defaults
- Settings → About: "Check for updates automatically" (toggle), "Check now", last check time and
  result.
- Default: **owner's call**. On (with the disclosure in the first-run page and the privacy doc), or
  off.

## Tests
- Unit: feed parsing, plus every refusal above against a test key. Cases: a tampered byte, wrong
  SHA, oversize, downgrade, replayed `published`, expired, unknown schema, a redirect to another host.
- Lane: a local feed server (`tools/replay/server.py` style) on loopback with a test-key feed.
- Real window (serial queue): install an old build in a temp folder, update to a new one, relaunch,
  read the About version, then a forced failed start to show the rollback offer.

## Decisions needed
1. Auto-check default: on or off.
2. Whether the release owner will hold a Developer ID; without one, updates stay notify-only.
3. Key custody for the Ed25519 feed key, and whether to embed a second, rotation key now.
