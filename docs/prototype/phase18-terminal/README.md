# Jnana phase 18: terminal form

The master design for the terminal tab (CLAUDE.md, terminal blueprint). `project/` mirrors the live artifact byte for byte.

- URL: https://claude.ai/artifact/HZ2CoVg1csKQx13EB6NUnD
- Slug: 860ac2c8-4679-4a80-a4de-66a99f42f422
- Version mirrored: 1797575123-afef (18 Dec 2026)

History:
- 1797535042-a781: the user's export restored as a new artifact (the earlier artifact's link no longer opened).
- 1797535190-8755: Errors board, as built 18 Dec 2026: Session lost, the 25 s connect limit, outcome unknown (ER7–ER9).
- 1797536553-2936: Errors board ER10, proposal: the terminal's part of one connection state (phase 21b board CS).
- 1797536653-5a39: ER10 approved by the user, 18 Dec 2026 (with phase 21b board CS).
- 1797539454-ef2f: Errors board as built after QA Run 12 (ER11–ER14: ↵ while not connected, a new attempt, one deadline, Esc while it opens); ER3 and ER7–ER9 margins in the shared words (Retry, Reconnect).
- 1797539622-5305: ER14's opening line is the stop text alone (no "Couldn’t open its connection: " prefix); ER9's note: the session becomes Lost, Reconnecting… first when reconnect is Automatic.
- 1797544740-5189: ER7's note: a loss is noticed within ~1 s when the server closes the session, about 30 s for a dropped network.
- 1797575037-f239: ER14 (QA Run 12e): after your Esc, muted Not connected with Retry and a muted stop line; an Esc is not a failure.
- 1797575123-afef: ER14 adds the agent strip after your Esc (muted, hollow ring: "{agent} · its open was stopped. You pressed Esc before {connection} connected; Retry opens it again."); the Errors board is 4680 tall and the boards below it moved down 140.

To render locally, serve `project/` with a `support.js` that concatenates the Design runtime (React, ReactDOM, support).
