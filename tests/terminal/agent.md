# Agent cases

These are the agent half of the terminal's standard set. Each case is a codemode
script that an agent sends through the `codemode` tool (or the `jnana --mcp`
bridge). It runs on a Postgres connection to `shop` with agent mode on. Unless a
case says otherwise, the connection's agent access is **Ask before writes**.

Each case lists what the terminal, the Agent card and Activity should show. It
also lists what the agent should be told. The agent's answer must match what
happened on screen. Nothing may be reported as "success" or "done" if it didn't
run.

Set up the scratch table first with case I01 of `postgres-interactive.sql`, typed
by the user.

## A01 One read

```js
async () => {
  const r = await jnana.run({
    sql: "SELECT country, count(*) AS customers FROM customers GROUP BY country ORDER BY 2 DESC;",
    name: "Customers by country",
    reason: "To see where most customers are before looking at orders.",
  });
  return r.blocks.map(b => b.status);
}
```

- **Terminal:** the title · reason line shows at once. The statement then types
  into the agent line over 2 seconds and runs only once typing ends. The result
  leads; the agent's words are smaller and muted. Blue marks the agent only.
- **Agent:** completed, with 1 step done.

## A02 Three reads in one code run

```js
async () => {
  const a = await jnana.run({ sql: "SELECT count(*) FROM orders;", reason: "Count all orders." });
  const b = await jnana.run({ sql: "SELECT status, count(*) FROM orders GROUP BY status ORDER BY 1;", name: "Orders by status", reason: "Break the count down by status." });
  const c = await jnana.run({ sql: "SELECT max(total) FROM orders;", reason: "Find the largest order." });
  return [a, b, c].map(x => x.blocks[0].status);
}
```

- **Terminal:** three blocks labelled `cN · step 1`, `cN · step 2` and
  `cN · step 3`. Each statement types for its own 2 seconds. Step 1 and step 3
  carry Jnana's name; step 2 carries "Orders by status", named by the agent.
- **Agent card:** "Code run cN completed · 3 steps (3 done)".

## A03 A step that fails partway

```js
async () => {
  await jnana.run({ sql: "SELECT 1;", reason: "Warm up." });
  try { await jnana.run({ sql: "SELECT * FROM no_such_table;", reason: "Read a table that is not there." }); }
  catch (e) { /* keep going */ }
  await jnana.run({ sql: "SELECT 2;", reason: "Carry on after the failure." });
  return "finished";
}
```

- **Terminal:** step 2 shows an error.
- **Agent card:** completed, with counts showing one failed step, in a warning
  tone rather than plain success.
- **Agent:** told the step failed (Phase 18 item N9).

## A04 Write with Ask before writes

```js
async () => jnana.run({ sql: "UPDATE jnana_tt SET amount = amount + 1 WHERE id <= 3;", reason: "Raise the first three amounts by one." })
```

- **Terminal:** a dry-run card shows "Would update 3 rows", with Run it and
  Don't run.
- **Run it:** the statement runs and the agent is told "approved".
- **Don't run:** a muted "⊘ Not run. You chose Don't run" line, and the agent is
  told "declined". The Agent card counts the step as not run, never "waiting"
  (QA pass 3, item 1). Activity reads "asked you to run".

## A05 Code block always asks

```js
async () => jnana.run({ sql: "DO $$ BEGIN UPDATE jnana_tt SET label = upper(label); END $$;", reason: "Uppercase every label in one block." })
```

- **Terminal:** the card asks even with Read and write access.
- **Allow:** the block runs. "You chose Allow" sits under the block, with no
  row count.
- **Agent:** told the block ran, with no row count.

## A06 DELETE with no WHERE

```js
async () => jnana.run({ sql: "DELETE FROM jnana_tt;", reason: "Clear the scratch table." })
```

- **Terminal:** the warning bar "DELETE has no WHERE…" with Run anyway and
  Cancel.
- **Cancel:** the block reads "Cancelled", and the agent is told "The user chose
  Cancel on Jnana's question: this statement didn't run".
- **At 550 px:** the text wraps and the buttons fold under it.

## A07 Stop a long statement

```js
async () => jnana.run({ sql: "SELECT pg_sleep(30);", reason: "Wait to test stopping." })
```

- **User presses Esc:** the block is muted and counted as Stopped, not failed.
  The agent is told it was cancelled, with cancelled_by.

## A08 Write in a transaction with Confirm commits on

Use a connection whose profile has Confirm commits on.

```js
async () => {
  const r = await jnana.run({ sql: "BEGIN; UPDATE jnana_tt SET amount = 0 WHERE id = 1;", reason: "Zero one amount inside a transaction." });
  return r.transaction;
}
```

- **Terminal:** the commit bar shows Commit and Roll back.
- **Agent:** told the change isn't saved yet (waits_for_user). Its
  `wait_transaction` reports what the user chose.

## A09 Step answered after the run ended

```js
async () => {
  const req = await jnana.run({ sql: "UPDATE jnana_tt SET amount = 5 WHERE id = 4;", reason: "Set one amount.", async: true });
  return req;
}
```

- **Before the user answers:** the code run ends, with the step paused on the
  card.
- **User chooses Allow afterwards:** the block reads `cN · step 1`, not
  `step 1`. The card recounts to 1 done, and Activity's summary updates.
