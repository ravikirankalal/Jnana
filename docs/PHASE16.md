# Phase 16: agent activity, and the design system's first components

The Agent page grew entry by entry and every screen drew its own copy of a dot, a pill, a row. Two things went wrong with that. What the page said an agent did was not always what the agent was told, and the same meaning (waiting, refused, done) was drawn in slightly different colours in different places.

This phase does two things together. It builds the first part of Jnana's design system as Rust components, and it rebuilds the Agent page from them as "Agent activity": a log of what agents did, with the exact answer each one got.

Status: **built on branch `phase16/agent-activity`** (11 Dec 2026; commits 24761bf to 1712a78), not yet merged and not yet through QA. The plan follows two approved canvases (both approved by the project owner on 11 Dec; sources in `docs/prototype/`): "Jnana: agent activity" (`agent-activity/project/`) and "Jnana: shared components" (`shared-components/project/`, published at https://claude.ai/artifact/BPKEPBqNgDhrE9V1iN4uGG on 11 Dec, with phase 17's additions marked waiting for review). The test status is not recorded here; QA runs all tests together.

## The design system (`crates/ui/src/system`)

One Rust component per canvas component, with the canvas's name and props. Design decision D25 in `HLD.html`.

- **Rules.** Look comes only from `cx.theme()` and `Tone`. The API takes meaning and content, never a colour, size, padding or style. No component implements `Styled`. Every component has a headless test and draws its words with the kit's Label.
- **The check.** `crates/ui/tests/no_style_overrides.rs` scans the workspace. A call site that chains a method which is not in the component's own builder list fails, with the file, the line and the method. To add an API, add it to the component, then to the list in that test.
- **Tone.** Muted, Normal, Success, Warning, Danger, Info, Agent. Three fixed strengths: tint (16 % dark, 12 % light), faint (8 %, 6 %) and line (35 %, 30 %). Nothing else types an opacity.
- **The components.** StatusDot, SectionHeader, LinkButton, IconButton (its role decides its look), FactList, Disclosure, EmptyState, Stamp, PointerRow, the divider; StepRail, AgentMark, ConfirmPopover, HoldLine, AllowChip, Legend; and the composites EventRow, RailHead and StatusHeader.
- **Adoption.** Only the Agent page and its header are moved in this phase. The canvas's Adoption board lists the other screens and their order; they keep their own pieces until then.

## Agent activity

Code: `crates/app/src/agent_log.rs` (pure: threads, tabs, counts), `workspace/agent_ui.rs` and `agent_status_ui.rs` (drawing), `agent_steps.rs` (the record), `agents/record.rs` (what a call leaves).

- **Agent steps only.** The user's own runs are not in the log; they are in the results' Activity.
- **Threads.** An agent's steps run on one thread under a head. A thread ends only when another actor comes (you or another agent; Jnana's lines for the agent join its thread) or after 10 quiet minutes, shown as a break ("12 min later"). A new reason is not a new thread; the step shows its own.
- **Tabs.** All, Needs you, Changes and Problems, with counts.
- **One prompt, in its tab.** A card, Run anyway or a question is answered in its terminal or file tab. The log shows a pointer ("Waiting for you in Terminal 2"), not a second prompt.
- **The exact answer.** Each entry opens the answer the agent was given, verbatim.
- **The step rail** covers 10 minutes (30 slots of 20 s) and can be clicked to select the steps in a slot.

## Recording

One hook after every tool call (`record::mark` before, `record::after_call` after, in `agents/tools.rs`).

- The exact answer is stored on the steps the call began.
- A refused call is recorded as not run, with why ("not run: read only", "not run: connection busy"). When it began no step, the refusal is a line of its own on the connection it was about, for read only, a confirmation open, a transaction open, no access and connection busy.
- Presence lines: agent mode turned on or off (including "At once, because you always allow …"), connected, stopped and left.
- Reads of one place fold into one line with a count.
- A note when an agent was answered for a connection that was merged away (`connection_merged`, phase 15), once per merge and agent.
- Jnana's automatic COMMIT and rollback sit on the agent's thread.

The log is the session's record only; it is not saved to disk.

## Not in this phase

- Moving the other screens onto the design system.
- Anything the canvas's "Later, not drawn yet" list names.
