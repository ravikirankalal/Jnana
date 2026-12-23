# Phase 26: in-place updates on macOS

Jnana.app finds a newer release, downloads and checks it in the background,
and replaces itself when you choose **Restart to update**.

## Decisions (project owner, 22 Dec 2026)

- **Genuine means signed with Jnana's own key.** The release workflow signs
  each release with an ed25519 key held as an Actions secret; the app carries
  the public key. No Apple Developer ID.
- **Download automatically.** The app checks at launch and once a day,
  downloads and verifies on its own, and only installs when you click
  Restart to update. A Preferences switch turns automatic checking off;
  Check for updates still works by hand.

## What is trusted

For each release the workflow attaches, beside the zip:

- `Jnana-<v>-macos-arm64.update`: three lines, `version=`, `arch=`, `sha256=`
  (of the zip).
- `Jnana-<v>-macos-arm64.update.sig`: the ed25519 signature of that file.

The app installs only when all of these hold: the signature matches the
built-in public key; the manifest's version is the release's and is newer
than the running one (no downgrade, so an old signed zip cannot be replayed);
the zip's SHA-256 is the manifest's; the unpacked bundle's identifier is
`dev.jnana.app` and its `CFBundleVersion` is that version; `codesign --verify`
passes. Releases without a signature (alpha.17 and earlier) are never offered.

## Flow

1. **Check.** `GET api.github.com/repos/ravikirankalal/Jnana/releases`, with a
   generic user agent and nothing about the user. The newest version with all
   three assets wins (pre-releases included: every release is one).
2. **Download and verify** into `<jnana folder>/updates/<version>/`. A failure
   leaves the installed app untouched, deletes the partial download and says
   which step failed.
3. **Ready.** A quiet "Update ready" item appears. Nothing restarts by itself,
   and no agent or automation tool can trigger an install.
4. **Restart to update.** The same leaving path as Quit (unsaved drafts are
   kept, the session is written). The dialog names what restarting ends: open
   transactions, running statements, running agent code. Then the new bundle
   is copied beside the old one, swapped in by rename (the old one is kept
   until the new one is in place), and the app relaunches.

System tools do the work, as the install script does: `curl` (no quarantine
flag is set, so Gatekeeper does not prompt), `ditto`, `codesign`.

## When it cannot update

Said plainly, with what to do instead (the install command):

- running translocated (opened from Downloads without being moved);
- the app's folder is not writable by you;
- not running from an `.app` bundle (a `cargo` build): updating is off.

## Known limits

- Releases are signed with Jnana's own self-signed certificate
  (`script/make-signing-cert.sh`; secrets `MACOS_CERT_P12` and
  `MACOS_CERT_PASSWORD`), so macOS sees the same app after an update. The
  first signed version still asks once. Whether the Keychain stays quiet
  after the following update is not yet proven.
- A running agent relay (`Jnana --mcp`) keeps the old version until its client
  starts it again.
- The first version with the updater has to be installed the old way.
- Losing the private key means installed apps can no longer update in place.

## What the owner has to do once

With OpenSSL 3 (`brew install openssl@3` on a Mac):

```sh
openssl genpkey -algorithm ed25519 -out jnana-update.pem
openssl pkey -in jnana-update.pem -pubout
```

Add the whole private file as the Actions secret `UPDATE_SIGNING_KEY`, keep a
copy somewhere safe, and give the public block (safe to share) to the app.

## Steps

1. Board `app-update` (states and entry points); approval.
2. `crates/update`: check, download, verify, swap, relaunch. No UI.
3. Release workflow: manifest and signature.
4. App: the approved states, Preferences switch, palette and menu entries.
5. HLD, DEVELOPING and release notes; QA on a Mac: N to N+1, a bad signature,
   a read-only folder.
