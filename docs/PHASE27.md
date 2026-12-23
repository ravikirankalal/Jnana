# Phase 27: crash and bug reports

Jnana sends a report when it crashes or catches a fault of its own, and lets
you report a problem in your own words.

## Decisions (project owner, 22 Dec 2026)

- **Sentry** receives reports (hosted, free tier). The app carries the
  project's DSN, which only allows sending.
- **Ask once, then automatic.** Nothing is sent before you say yes. A
  Preferences switch turns it off.
- **Three kinds:** crashes, Jnana's own internal errors, and Report a problem.
  Errors your database server returns are never reported.

## What a report holds

A report is built from a fixed list of fields. Anything not listed is not in it.

- Jnana's version and commit, macOS version, processor.
- What kind of report, and when.
- Crash: the source file and line of the panic, and the function names on the
  stack. **Not the panic's message**: Rust messages can quote the text being
  processed (a slicing panic prints the string), which may be your SQL.
- Internal error: a fixed code for the place in Jnana that caught it, never
  the error's text.
- Report a problem: the words you typed, shown to you before sending.
- A random id for this installation, so repeated crashes count as one user.

Never: SQL, results, passwords, connection names, host, database or user
names, file paths from your machine, your Mac's name, your network address
(the Sentry project is set to discard it).

No Sentry SDK: the app builds the report itself and posts it with `curl`, so
nothing is collected that the list above does not name.

## Flow

1. A panic hook writes the report to `<jnana folder>/reports/` as it happens;
   it sends nothing while crashing.
2. A crash that is not a panic (a fault in a system library) leaves no report
   of ours. The next launch sees that Jnana did not quit cleanly and takes the
   stack from macOS's own crash report for Jnana, keeping only function names.
3. At launch, and when an internal error happens, waiting reports are sent if
   you have said yes. A failed send is retried at the next launch; at most 20
   wait. If you say no, they are deleted.
4. Preferences shows each report that was sent, exactly as it was sent.

No agent or automation tool can send a report or change the setting.

## Release builds

`strip = true` leaves no function names. Phase 27 strips debug information
only, so stack traces are readable. The download grows somewhat.

## The Sentry project

Organization `ultrark`, project `jnana` (Rust), stored in Sentry's EU region,
with **Prevent storing of IP addresses** on (created 22 Dec 2026). The DSN the
app carries only allows sending:

`https://c10aa369b7550cf0118f78ce95f6effd@o4512646532759552.ingest.de.sentry.io/4512646545604688`

## Steps

1. Board `crash-reports` (the question, Report a problem, Preferences, a sent
   report); approval.
2. `crates/report`: capture, store, send. No UI.
3. App: the approved states, the palette command, the internal-error sites.
4. HLD, release notes; QA on a Mac with a forced panic in a debug build.
