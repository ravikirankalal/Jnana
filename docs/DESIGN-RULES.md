# Jnana: design rules

What every new or changed screen is held against. The rules come from the decisions made while building Jnana up to alpha.38. `docs/DESIGN.md` has the details (colours, sizes, each screen) and wins on those; this page says what they are for.

## The rules

1. **Nothing happens behind the user's back.** What an agent or Jnana itself does is seen where it happens and told as it was. What saves, deletes, overwrites or throws away the user's work is the user's to decide.
2. **No data is lost without a word.** Uncommitted changes, typed text and files survive, or Jnana asks first and says exactly what would be lost. This goes before every other rule.
3. **Values are shown as they are.** Nothing is shortened, rounded or reformatted by itself, timestamps least of all. What doesn't fit can be opened in place, and Copy always takes the whole.
4. **Less on screen.** A line, button or message stays only if it helps with what the user is doing now. What is already said somewhere else goes. Before adding something, look for what can go.
5. **Everything has one fixed place.** Things don't jump, appear elsewhere or change size when the state changes. A tool belongs to the thing it acts on: the editor's buttons are in the editor, the result's at the result.
6. **Lines meet.** Bars that stand side by side have the same height and the same edge. Icons stand on one axis. Text starts at a shared line.
7. **The same thing looks and works the same everywhere.** One icon, one name and one behaviour for each thing: a long query folds like a long result. Use the component that exists before making another.
8. **Colour means something.** Green runs, and marks what is chosen. Yellow changes data or waits for the user. Red deletes or has failed. Violet is the agent. Colour is never the only sign, and everything else stays neutral.
9. **Long things fold, short things don't.** A few lines and one clear way to open the rest, in place. Never folded: what the user is asked to allow, and the line that failed.
10. **Jnana asks once, and only when it matters.** One question names everything that is at stake, and its buttons say what they do. No question where nothing can be lost, and none that comes back after it was answered.
11. **Plain words.** Say what happened, to what, and what to do next. No jargon, no blame, no "Success!". "Not known" is a proper answer when it isn't known.
12. **Fast, and never in the way.** The window answers at once, however slow the database is. The keyboard, the chosen cell and the scroll place stay where the user left them.
13. **Everything works from the keyboard** and can be read by a screen reader.

## Before a screen is shown

- What is the one thing the user wants here, and is it the first thing seen?
- What can go?
- Does it line up with what stands beside it?
- Does the same thing already exist elsewhere, and does it look the same there?
- What happens with nothing, with very much, with very long text, in a narrow window, and when the connection is gone?
- Can anything be lost, and does it say so?

A new or changed screen is a board first (see `CLAUDE.md`), and is built once it is approved.

## When two rules disagree

The lower number goes first. So a question may stay although it takes room (2 before 4), and a full value may take a second line (3 before 4). A deliberate exception is written in `docs/DESIGN.md` at that screen, with its reason.
