/* Phase 18 boards. BOARDS.make(name, t) returns { kicker, title, sub, frames, w, h }. */
(function () {
  var X = window.TERM, SC = window.SCENES;
  var S = X.S, c = X.c, row = X.row, line = X.line;
  var W2 = 732, W1 = 1504, W3 = 474;

  function kits(t) { return { a: X.A(t), b: X.B(t), f: X.fonts(t) }; }

  /* ---------- session drawing ---------- */
  function savedA(K, t, b, first) {
    return K.a.plain([K.a.mline([X.mark(t, b.agent, 14), S(b.agent, c(t.fg, 'font-weight: 500;'))]), K.a.mline([S(b.at, c(t.mutedFg))])],
      [row([S('✓ ', c(t.green, 'font-weight: 600;')), S(b.text, c(t.fg))], [], K.f.prose)], { first: first });
  }
  function savedB(K, t, b) {
    return { s: 'display: flex; gap: 8px; padding: 0 16px;', ms: 'flex: none; width: 14px;', m: [], bs: 'flex: 1; min-width: 0;',
      rows: [row([X.mark(t, b.agent, 14), S(b.agent, c(t.primary, 'text-decoration: underline;')), S(' · ' + b.text + '  ', c(t.mutedFg)), S('code run ' + b.run + ', step ' + b.step, 'display: inline-block; padding: 0 6px; border: 1px solid ' + t.border + '; border-radius: 6px; line-height: 18px; color: ' + t.fg + ';')], [], 'font: 400 12.5px/22px ' + t.sans + ';')] };
  }
  function itemsA(K, t, blocks, ctx) {
    ctx = ctx || {};
    return blocks.map(function (b, i) {
      var first = i === 0 && !ctx.welcome;
      if (b.saved) return savedA(K, t, b, first);
      return K.a.block(b, { agents: ctx.agents, first: first, narrow: ctx.narrow });
    });
  }
  function itemsB(K, t, blocks, ctx) {
    return blocks.map(function (b) { return b.saved ? savedB(K, t, b) : K.b.block(b, ctx); });
  }
  function header(K, o) { return K.a.header(o); }
  function pad(n) { return X.pad('', n); }
  function sheetRows(K, t, list) {
    /* list: [label, spans|string, note?] */
    return list.map(function (x) {
      var v = typeof x[1] === 'string' ? [S(x[1], c(t.fg))] : x[1];
      return K.a.plain([K.a.mline([S(x[0], c(t.mutedFg, 'font-weight: 500;'))])], [row(v, x[2] ? [S(x[2], c(t.mutedFg))] : [], K.f.prose + 'white-space: normal;', K.f.meta + 'max-width: 40%; white-space: normal; text-align: right; padding-top: 1px;')], { first: false, pad: '8px 16px' });
    });
  }
  function para(K, t, text, opt) {
    opt = opt || {};
    return { s: 'padding: ' + (opt.pad || '8px 20px') + ';' + (opt.rule ? 'border-top: 1px solid ' + t.border + ';' : ''), ms: 'display: none;', m: [], bs: '',
      rows: [row([S(text, c(opt.color || t.fg, opt.style || ''))], [], (opt.font || K.f.prose) + 'white-space: pre-wrap;')] };
  }
  function heading(K, t, text) { return para(K, t, text, { font: 'font: 600 13px/20px ' + t.sans + ';', pad: '16px 20px 4px' }); }
  function swatch(col, border) { return S('', 'display: inline-block; width: 14px; height: 14px; border-radius: 4px; background: ' + col + '; vertical-align: -2px; margin-right: 8px;' + (border ? 'box-shadow: inset 0 0 0 1px ' + border + ';' : '')); }
  function badge(t, n, x, y) {
    return { s: 'position: absolute; left: ' + x + 'px; top: ' + y + 'px; width: 20px; height: 20px; border-radius: 10px; background: ' + t.ochre + '; box-shadow: 0 0 0 3px ' + t.bg + ';', rows: [{ s: 'display: flex; width: 20px; height: 20px; align-items: center; justify-content: center;', ls: '', rs: 'display: none;', l: [S(String(n), 'color: ' + (t.dark ? '#17191E' : '#FFFFFF') + '; font: 700 11px/1 ' + t.sans + ';')], r: [] }] };
  }
  function callout(t, text, x, y, w) {
    return { s: 'position: absolute; left: ' + x + 'px; top: ' + y + 'px; ' + (w ? 'width: ' + w + 'px;' : '') + ' padding: 6px 10px; border-radius: 6px; background: ' + t.fg + '; color: ' + t.bg + '; font: 500 12px/17px ' + t.sans + '; box-shadow: 0 4px 14px rgba(0,0,0,0.25);', rows: [row([S(text, '')], [], 'white-space: normal;')] };
  }
  function popover(t, x, y, w, rows, extra) {
    rows.forEach(function (r) { r.s += 'padding: 0 8px;'; });
    return { s: 'position: absolute; left: ' + x + 'px; ' + (y < 0 ? 'bottom: ' + (-y) + 'px;' : 'top: ' + y + 'px;') + ' width: ' + w + 'px; box-sizing: border-box; padding: 4px 0; border-radius: 8px; border: 1px solid ' + t.border + '; background: ' + t.popover + '; box-shadow: 0 8px 24px rgba(0,0,0,' + (t.dark ? 0.45 : 0.14) + ');' + (extra || ''), rows: rows };
  }
  function menuRow(t, label, right, sel, extra) {
    return row([S(label, c(t.fg))], right ? [S(right, c(t.mutedFg))] : [], 'font: 400 13px/28px ' + t.sans + ';', 'font: 400 12px/28px ' + t.sans + ';', 'border-radius: 5px; margin: 0 4px; padding: 0 8px !important;' + (sel ? 'background: ' + t.sel + ';' : '') + (extra || ''));
  }
  function sep(t) { return row([], [], 'height: 1px; background: ' + t.border + '; margin: 4px 0;', '', ''); }
  /* The agent's own input line, above your prompt. */
  function agentLine(K, t, o) {
    var rows = K.a.queryRows(o.text, { caret: o.caret });
    rows[0].l[0] = S('❯ ', c(t.primary, 'font-weight: 600;'));
    if (o.partial != null) {
      /* Typing: the full text cut at `partial` characters, highlighted as it goes. */
      var full = o.text, cut = full.slice(0, o.partial);
      rows = K.a.queryRows(cut || ' ', { caret: true });
      rows[0].l[0] = S('❯ ', c(t.primary, 'font-weight: 600;'));
    }
    if (o.from) rows[0].r = [X.key(t, '⌃R'), S('from history · ' + o.from, c(t.mutedFg))];
    if (o.right) rows[0].r = o.right;
    rows[0].rs += K.f.meta;
    /* The title and reason go in the body, above the query, as in a finished block; never in the margin. */
    if (o.title || o.reason) rows.unshift(row([o.title ? S(o.title, c(t.fg, 'font-weight: 600;')) : S('', '')].concat(o.reason ? [S((o.title ? '   ' : '') + o.reason, c(t.mutedFg, 'font-weight: 400;'))] : []), [], K.f.title + 'white-space: nowrap; text-overflow: ellipsis;'));
    return { s: 'display: flex; gap: 12px; padding: 10px 16px 10px; border-top: 1px solid ' + t.border + ';', ms: 'flex: none; width: ' + X.M + 'px; padding-top: 2px;',
      m: [K.a.mline([X.mark(t, o.agent || 'RaviBot', 14), S(o.agent || 'RaviBot', c(t.fg, 'font-weight: 500;'))])].concat(/ step /.test(o.label || '') ? [] : [K.a.mline([S(o.label || 'next input', c(t.mutedFg))])]), bs: 'flex: 1; min-width: 0;', rows: rows };
  }
  /* A card is pending by definition: its margin carries Waiting for you (two still ochre bars), as P7's block does, unless the margin
     already has it or o.wait is false. */
  function cardItem(K, t, rows, ml, o) {
    ml = (ml || []).slice();
    if (!(o && o.wait === false) && !ml.some(function (x) { return x && x.wait; })) ml.push(K.a.waitLine());
    return { s: 'display: flex; gap: 12px; padding: 0 16px 12px;', ms: 'flex: none; width: ' + X.M + 'px; padding-top: 12px;', m: ml, bs: 'flex: 1; min-width: 0;', rows: rows };
  }

  /* ======================= boards ======================= */
  var MAKE = {};

  MAKE.plan = function (t) {
    var K = kits(t);
    var items = [
      heading(K, t, 'The task'),
      para(K, t, 'A console for querying with an agent beside you. One person typing SQL is the main case; the agent is layered on quietly. The query is what you read first, the result sits on its own surface, and who / when / how long moves to a quiet margin.'),
      heading(K, t, 'Colour'),
      para(K, t, '• Calm neutral base: theme.background for the transcript, theme.title_bar for result surfaces, theme.border for hairlines.\n• Blue has one meaning in the transcript: the agent (its mark, its ❯, its strip mark, its notes). Keywords, links, pills, chips, rules and the running spinner stop being blue. The kit\'s own focus ring and primary button stay as the kit draws them.\n• Status: ✓ green done, × red failed, spinner in ink while running, two still ochre bars and Waiting for you when it waits on you (an OK, a Commit, a typed name, Run anyway; any pending card). Never colour alone: each has its glyph and word.\n• A SQL palette that repeats no state or kind colour: sky semibold keywords (lighter and greener than the agent blue), lime-olive table names, ink semibold functions, sand literals, grey italic comments, ink columns. Result values keep ink except numbers (and dates when Colour results is on).'),
      heading(K, t, 'Type'),
      para(K, t, '• Query: mono 14/22, the largest text in the transcript. Results: mono 13/20 with tabular figures. Meta and margin: Inter 12/18. Jnana\'s own sentences (notes, errors it writes, outcomes): Inter 13/20. Titles: Inter 13/20 semibold.\n• Mono only where columns must line up or code is shown (guide: platform font for interface text).'),
      heading(K, t, 'Layout'),
      para(K, t, '• A 132 px margin (the ledger) beside every block: who (only once an agent has worked here), clock with run time, status. The body holds title · reason, the query, then the result surface.\n• Blocks are separated by one hairline and 10/12 px of space. Under 90 columns the margin folds into one meta line above the block.\n• The prompt is the next line after the last block, not pinned to the window\'s foot.'),
      heading(K, t, 'Principles'),
      para(K, t, '1. The query is the hero; everything about it is quieter than it.\n2. The outcome always sits on a surface, so query and result can never be confused.\n3. The agent is named, never shouted: one blue mark, one ❯.\n4. Same session, fewer things: no underlined name link, no chip, no italic line, no rail.\n5. Behave like a terminal: top-down, follow only when you are at the bottom.'),
      heading(K, t, 'Checked against the brief and against generic defaults'),
      para(K, t, '• Brief: agent no longer dominates (mark + name in the margin, one line of title · reason); sections separated (hairline, surface, row count inside the surface); blue reduced to one meaning; syntax legible (new palette, 14 px query); text roles differ (5 roles, 2 families); prompt follows content.\n• Generic defaults avoided: no chat bubbles, no card per block, no avatar circles, no coloured left rails, no shadows in the transcript, no zebra by default, no badge soup. The one bold move is the ledger margin; everything else is restraint.', { color: t.mutedFg }),
      heading(K, t, 'The one bold idea'),
      para(K, t, 'The ledger: a margin that answers who, when and how it went, so the body can answer only what and what came back. It reads like an annotated session log, and it is the place the agent lives, so the agent never has to enter the body to be identified.', { style: 'font-weight: 500;' })
    ];
    return { kicker: 'Phase 18 · terminal form', title: 'Design plan', sub: 'Form only: every block, card, strip and control of today stays and keeps working. Built with gpui-kit 0.11, tokens from cx.theme().', w: 1600, h: 1400,
      frames: [X.sheet(t, { w: 1100, h: 960, noTab: true, items: items })].concat([X.sheet(t, { w: 360, h: 960, noTab: true, items: [
        heading(K, t, 'Rationale'),
        para(K, t, 'Today every line of a block is the same mono at the same size, so an agent\'s header, chip, italic reason and blue name outweigh the SQL, and results run straight into the next header. The redesign gives each kind of text its own role and moves all facts about a statement into a ledger margin. The query becomes the largest, highest-contrast text; the result sits on its own quiet surface with its row count inside; blue is kept for the agent alone, so a glance down the margin tells you who did what.', { color: t.fg }),
        heading(K, t, 'Boards'),
        para(K, t, 'Redesign: before/after (agent-heavy, you alone, mixed), anatomy, type and colour, behaviour, motion, entry points and the change list.\nEditing: syntax, autocomplete, suggestions and help.\nResults: three table options, data types, shapes.\nEvery state: commands, blocks, transactions, errors and connection, the agent, writes and approvals, code runs.', { color: t.mutedFg })
      ] })])
    };
  };

  /* ---------- before / after ---------- */
  MAKE.agentHeavy = function (t) {
    var K = kits(t), blocks = SC.agentSession();
    var before = X.frame(t, { w: W2, h: 1340, align: 'end', cap: 'Before: today', tabTitle: 'RaviBot · Terminal', tabIcon: '⌂',
      top: [header(K, { agentMode: true }), K.b.strip({ run: 'run', stopRun: true })],
      items: itemsB(K, t, blocks, { agents: true }).concat([K.b.prompt({ agents: true, last: ['✓', '1 ms'] })]),
      note: 'One mono at one size for everything. Each agent block opens with a mark, an underlined blue name, its title and a chip, then an italic reason; keywords, the strip, pills and ❯ are blue; "(1 row)" touches the next header.' });
    var after = X.frame(t, { w: W2, h: 1340, align: 'end', cap: 'After: the same session', tabTitle: 'RaviBot · Terminal', tabIcon: '⌂',
      top: [header(K, { agentMode: true }), K.a.strip({ run: 'run', steps: 'step 10', stopRun: true, sub: false })],
      items: itemsA(K, t, blocks, { agents: true }).concat([K.a.prompt({ last: ['✓', '1 ms'] })]),
      note: 'The margin carries who, clock with run time, and status. The body is title · reason, the query (14 px, the largest text), then the result on its surface with its row count inside. Blue appears only on RaviBot\'s mark.' });
    return { kicker: 'Before / after · agent-heavy', title: 'RaviBot\'s code run c14 on shop-dev, with two of your statements', sub: '12 blocks: a 35-line CTE with a 12-column result cut at 10 of 196 rows, four small checks, an error and its fix, a saved-code note, your \\dt and now(), and a statement still running. Both windows are scrolled to the bottom.', w: 1600, h: 1560, frames: [before, after] };
  };

  MAKE.solo = function (t) {
    var K = kits(t), blocks = SC.soloSession();
    var before = X.frame(t, { w: W2, h: 1340, align: 'end', cap: 'Before: today, you alone', tabTitle: 'shop · Terminal',
      top: [header(K, { txn: 'In transaction · 1 write · open 40 s' })],
      items: itemsB(K, t, blocks, { agents: false }).concat([K.b.prompt({ txn: 'txn 1', last: ['✓', '3 ms'] })]) });
    var after = X.frame(t, { w: W2, h: 1340, align: 'end', cap: 'After: the same session', tabTitle: 'shop · Terminal',
      top: [header(K, { txn: 'In transaction · 1 write · open 40 s' })],
      items: itemsA(K, t, blocks, { agents: false }).concat([K.a.prompt({ txn: 'txn 1', last: ['✓', '3 ms'] })]),
      note: 'No agent has worked here, so the margin holds only the clock and the outcome. Your named query shows its title with Rename; unnamed ones go straight to the ❯. \\x output, an error with its caret, BEGIN and an UPDATE inside the open transaction: the prompt\'s margin shows "txn 1" in ochre.' });
    return { kicker: 'Before / after · you alone', title: 'A plain SQL console first: one person, no agent', sub: '\\d orders, a 30-line cohort query cut at 12 of 2,400 rows, small counts, \\x on and off with a record, a typo and its caret, the top five, then BEGIN and an UPDATE.', w: 1600, h: 1560, frames: [before, after] };
  };

  MAKE.mixed = function (t) {
    var K = kits(t), blocks = SC.mixedSession();
    var items = itemsA(K, t, blocks, { agents: true });
    items.push(agentLine(K, t, { text: "UPDATE orders SET status = 'on_hold' WHERE id IN (88102, 88140, 88177);", label: 'c14 · step 12' }));
    items.push(cardItem(K, t, K.a.card({ tone: 'warning', tags: [X.tag(t, 'Real run', t.ochre, false, true)], head: [S('Run this write?  ', c(t.fg)), S('Hold the three late orders', c(t.fg, 'font-weight: 500;'))],
      headRight: [S('RaviBot asks before it writes on shop-dev', c(t.mutedFg, 'font-weight: 400; font-size: 12px;'))],
      fields: [['Why', 'They are past due and queued for refunds; holding stops shipping labels.'], ['Statement', "UPDATE orders SET status = 'on_hold' WHERE id IN (88102, 88140, 88177);", 'mono'], ['Dry run', [S('Would update 3 rows in orders: 88102, 88140, 88177.  ', c(t.fg)), S('Rolled back; nothing changed.', c(t.mutedFg)), X.btn(t, 'Show the rows', 'ghost', 'height: 20px;')]], ['Runs as', 'postgres on shop-dev, in its own transaction']],
      foot: [S('RaviBot waits for your answer. Esc is Don\'t run.', c(t.mutedFg))], buttons: [X.btn(t, "Don't run"), X.btn(t, "Always allow RaviBot's edits"), X.btn(t, 'Allow', 'primary')] })));
    items.push(K.a.prompt({ text: 'select * from refunds where order_id = 88102', nocaret: false }));
    var wide = X.frame(t, { w: 960, h: 1240, align: 'end', cap: 'After: you and RaviBot taking turns', tabTitle: 'shop-dev · Terminal', top: [header(K, { agentMode: true }), K.a.strip({ run: 'wait', code: 'Hold the three late orders', sub: false })], items: items,
      note: 'Your blocks say "You" only because an agent works here; an assisted statement says "You, with RaviBot". Rows the agent highlighted get the agent’s blue wash and edge. The approval card sits above your prompt, and your half-typed statement is untouched.' });
    var bItems = itemsB(K, t, blocks, { agents: true });
    var before = X.frame(t, { w: 504, h: 1240, align: 'end', cap: 'Before: the same moment', tabTitle: 'shop-dev · Terminal', top: [K.b.strip({ run: 'wait' })], items: bItems.concat([K.b.prompt({ agents: true, text: 'select * from refunds where order_id = 88102' })]) });
    return { kicker: 'Before / after · mixed', title: 'Your statements and the agent\'s, interleaved', sub: 'Five blocks, then RaviBot waiting for an OK on a write while you type your own statement.', w: 1600, h: 1460, frames: [wide, before] };
  };

  /* ---------- anatomy ---------- */
  MAKE.anatomy = function (t) {
    var K = kits(t);
    var you = { by: 'you', sql: "select status, count(*) from orders\nwhere placed_at >= now() - interval '7 days'\ngroup by 1 order by 2 desc;", at: '14:10:02', ms: '41 ms', status: 'ok', result: { table: { cols: ['status', 'count'], rows: [['shipped', '1840'], ['paid', '1207'], ['pending', '311']] }, foot: '(3 rows)' } };
    var ag = { by: 'agent', agent: 'RaviBot', run: 'c14', step: 11, title: 'Orders by status', reason: 'Check order volume on shop-dev', sql: 'SELECT status, count(*) AS orders, sum(total) AS revenue\nFROM orders GROUP BY status ORDER BY orders DESC;', at: '14:10:04', ms: '19 ms', status: 'ok', result: { table: { cols: ['status', 'orders', 'revenue'], rows: [['shipped', '88140', '21480312.40'], ['paid', '61207', '14902210.05'], ['pending', '31055', '6214598.12']] }, foot: '(3 rows)' } };
    var main = X.frame(t, { w: 900, h: 760, cap: 'Your statement next to an agent\'s', tabTitle: 'shop-dev · Terminal', top: [header(K, { agentMode: true }), K.a.strip({ sub: false, chip: 'Working · step 11' })],
      items: [K.a.block(you, { agents: true, first: true }), K.a.block(ag, { agents: true }), K.a.prompt({})],
      ov: [badge(t, 1, 112, 111), badge(t, 2, 560, 111), badge(t, 3, 112, 147), badge(t, 4, 840, 192), badge(t, 5, 250, 272), badge(t, 6, 840, 301), badge(t, 7, 490, 322), badge(t, 8, 112, 322), badge(t, 9, 268, 74)] });
    var parts = X.sheet(t, { w: 564, h: 760, noTab: true, cap: 'The parts', items: sheetRows(K, t, [
      ['1 Margin', 'Who, clock with run time, status. No run · step line: the Activity list has it. Inter 12/18, muted. 132 px.', 'theme.muted_foreground'],
      ['2 Query', 'Hero: JetBrains Mono 14/22 in the SQL palette, ❯ faint before the first line, further lines indented two characters.', 'mono_font_size + 1 px'],
      ['3 Status', '14:10:04  ◷ 41 ms: run time beside the clock time, steel blue, no status. Below it a status only when there is one: × Failed, the commit state of a write, In transaction for a read. Spinner while running; two still ochre bars and Waiting for you when it waits on you.', 'run time / danger / warning'],
      ['4 Result surface', 'The client\'s output on theme.title_bar with a hairline and 6 px radius, 12 px in; header semibold with a hairline under it; │ in the line-number grey; numbers right-aligned, tabular.', 'title_bar · border'],
      ['5 Row count', 'Inside the surface, Inter 12 muted, so it can\'t touch the next block.', ''],
      ['6 Hairline', 'One theme.border line between blocks, 10 px above the next block\'s first line, 12 px under the last.', 'border'],
      ['7 Title · reason', 'Agent blocks: title in Inter 13 semibold ink, reason after it in muted regular, one line, ellipsis. No italics.', ''],
      ['8 Agent identity', 'RaviBot\'s mark (the only blue) and name in ink; c14 · step 11 is a quiet button (ShowStep) with a dotted underline on hover.', 'primary (mark only)'],
      ['9 Strip', 'One 32 px line on the chrome: mark, name, state, access, Stop, ⋯. No tint.', 'title_bar']
    ]) });
    var narrowBlocks = [you, ag].map(function (b, i) { return K.a.block(b, { agents: true, first: i === 0, narrow: true }); });
    var narrow = X.frame(t, { w: 560, h: 620, cap: 'Narrow (under 90 columns): the margin folds into one line', tabTitle: 'shop-dev · Terminal', top: [K.a.strip({ sub: false, chip: '' })], items: narrowBlocks.concat([K.a.prompt({ narrow: true })]) });
    var sel = X.frame(t, { w: 900, h: 300, cap: 'Selected block (⌘↑ / ⌘↓): neutral wash and its bar', tabTitle: 'shop-dev · Terminal', items: [selectedBlock(K, t, ag)] });
    return { kicker: 'Block anatomy', title: 'The query is the hero; the result has its own surface; the facts sit in the margin', sub: 'Every part and its token. The agent is marked by one blue mark and its name, never by a rail, a link or a chip.', w: 1600, h: 1880, frames: [main, parts, narrow, sel] };
  };
  function selectedBlock(K, t, b) {
    var it = K.a.block(Object.assign({}, b, { sel: true }), { agents: true, first: true });
    it.rows[0].r = [X.btn(t, 'Open in grid', 'xs'), X.btn(t, '⋯', 'xs')];
    return it;
  }

  /* ---------- tokens: type, spacing, colour ---------- */
  MAKE.tokens = function (t) {
    var K = kits(t), f = K.f, P = t.syn, O = t.old;
    var type = X.sheet(t, { w: 732, h: 980, noTab: true, cap: 'Type scale and spacing', items: [
      heading(K, t, 'Roles'),
    ].concat(sheetRows(K, t, [
      ['Query', [S('SELECT ', c(P.kw, f.q + 'font-weight: 500;')), S('status, ', c(t.fg, f.q)), S('count', c(P.fn, f.q)), S('(*) ', c(t.fg, f.q))], 'Mono 14/22 · 400 · ink'],
      ['Result', [S(' shipped │   88140 │ 21480312.40', c(t.fg, f.res))], 'Mono 13/20 · 400 · tnum'],
      ['Result header', [S(' status  │ orders  │ revenue', c(t.fg, f.res + 'font-weight: 600;'))], 'Mono 13/20 · 600'],
      ['Title', [S('Orders by status', c(t.fg, f.title))], 'Inter 13/20 · 600'],
      ['Reason, margin, meta', [S('Check order volume on shop-dev · 14:10:04 · ◷ 19 ms', c(t.mutedFg, f.meta))], 'Inter 12/18 · 400 · muted'],
      ['Jnana prose', [S('Ran as: … LIMIT 10000 (the row limit in Preferences)', c(t.mutedFg, f.prose))], 'Inter 13/20 · 400'],
      ['Error (Jnana)', [S("No terminator: the last statement didn't run and nothing was kept; add ; at the end.", c(t.red, f.prose))], 'Inter 13/20 · danger'],
      ['Error (server)', [S('ERROR:', c(t.red, f.res + 'font-weight: 600;')), S('  relation "order_item" does not exist', c(t.fg, f.res))], 'Mono 13/20 · label danger 600'],
      ['Notice', [S('NOTICE:', c(t.mutedFg, f.res + 'font-weight: 600;')), S('  refund queue: 41 rows', c(t.fg, f.res))], 'label muted, WARNING ochre'],
      ['Chrome', [S('Connected  localhost:5432  pid 6652', c(t.fg, f.chrome))], 'Inter 12/16'],
      ['Tags', [X.tag(t, 'Dry run', t.mutedFg, true), X.tag(t, 'txn 1', t.ochre, false, true)], 'Inter 11 · 500 · 18 high']
    ])).concat([heading(K, t, 'Spacing (the kit scale 2/4/8/12/16)')]).concat(sheetRows(K, t, [
      ['Block', 'padding 10 top, 12 bottom, 16 sides; gap 12 between margin and body', 'px_4, pt(10), pb_3, gap_3'],
      ['Between blocks', 'one hairline (theme.border), full width', 'border_t_1'],
      ['Title → query', '0; query → surface 6; surface padding 6 / 12', 'mt(6), py(6), px_3'],
      ['Margin', '132 px; lines 18 high; folds under 90 columns', 'w(rems(8.25))'],
      ['Prompt', 'padding 10 / 14, a hairline above it', '']
    ])) });
    var swRow = function (label, col, token, note) { return [label, [swatch(col, t.border), S(token, c(t.fg, 'font: 500 12px/18px ' + t.mono + ';')), S(note ? '  ' + note : '', c(t.mutedFg))]]; };
    var syn = function (k, label, sample) { return [label, [S(sample, c(P[k], f.q + (k === 'kw' ? 'font-weight: 500;' : k === 'com' ? 'font-style: italic;' : ''))), S('    was ', c(t.mutedFg, f.meta)), S(sample, c(O[k], f.q + (k === 'kw' ? 'font-weight: 500;' : k === 'fn' ? 'font-weight: 600;' : k === 'com' ? 'font-style: italic;' : '')))], P[k]]; };
    var colour = X.sheet(t, { w: 732, h: 980, noTab: true, cap: 'Colour', items: [heading(K, t, 'Base')].concat(sheetRows(K, t, [
      swRow('Transcript', t.bg, 'background'), swRow('Result surface', t.chrome, 'title_bar'), swRow('Hairlines', t.border, 'border'), swRow('Selected block', t.muted, 'muted', 'neutral, not blue'), swRow('Ink / muted', t.fg, 'foreground', t.mutedFg + ' muted_foreground')
    ])).concat([heading(K, t, 'Blue: one meaning, the agent')]).concat(sheetRows(K, t, [
      ['Kept', [X.mark(t, 'RaviBot', 16), S('mark · the agent\'s ❯ · its note\'s mark · the switch when on', c(t.fg))]],
      ['Removed', [S('keywords · name link · step chip · strip tint · rails · pg pill · ❯ · running spinner · NOTICE label · file links', c(t.mutedFg))]]
    ])).concat([heading(K, t, 'Status')]).concat(sheetRows(K, t, [
      ['Run time', [S('◷ ', c(t.dark ? '#8FB0D6' : '#3E6795', 'font-weight: 600;')), S('19 ms', c(t.dark ? '#8FB0D6' : '#3E6795'))], 'run time · steel blue'],
      ['Failed', [S('× ', c(t.red, 'font-weight: 600;')), S('Failed', c(t.red))], 'danger'],
      ['Running', [X.spinner(t), S('12.4 s', c(t.fg))], 'foreground'],
      ['Waits on you', [(function () { var x = X.pause(t); x.s += 'margin-right: 8px;'; return x; })(), S('Waiting for you', c(t.ochre))], 'warning · two still bars']
    ])).concat([heading(K, t, 'SQL palette (approved for the terminal and the SQL editor, both themes; was = today)')]).concat(sheetRows(K, t, [
      syn('kw', 'Keyword', 'SELECT'), syn('tbl', 'Table name', 'orders'), syn('fn', 'Function', 'date_trunc'), syn('str', 'String', "'paid'"), syn('num', 'Number', '250.00'), syn('com', 'Comment', '-- newest first'), syn('op', 'Operator', '>= ::'), syn('ty', 'Type after ::', 'numeric'), syn('v', 'Variable', ':since')
    ])) });
    return { kicker: 'Type, spacing and colour', title: 'Five text roles in two families; blue for the agent alone; a real SQL palette', sub: 'Values for the theme JSON (crates/ui/src/themes/jnana.json highlight.syntax); the terminal reads them through theme.highlight_theme, as today.', w: 1600, h: 1140, frames: [type, colour] };
  };

  /* ---------- behaviour ---------- */
  MAKE.behaviour = function (t) {
    var K = kits(t);
    var small = function (sql, v, at, first) { return K.a.block({ by: 'you', sql: sql, at: at, ms: '2 ms', status: 'ok', result: { table: { cols: ['count'], rows: [[v]] }, foot: '(1 row)' } }, { first: first }); };
    var f1 = X.frame(t, { w: W2, h: 520, cap: '1 · A new terminal: the prompt is at the top', items: [K.a.welcome(), K.a.prompt({})], note: 'The client\'s opening lines, then the prompt as the next line. Nothing is anchored to the foot.' });
    var f2 = X.frame(t, { w: W2, h: 520, cap: '2 · Content grows; the prompt follows the last block', items: [K.a.welcome(), small('select count(*) from orders;', '200412', '09:12:01'), small('select count(*) from refunds;', '4120', '09:12:07'), K.a.prompt({ text: 'select count(*) from cust' })], note: 'Like iTerm or Terminal.app: the prompt sits right under the newest output, with empty space below it.' });
    var many = []; for (var i = 0; i < 6; i++) many.push(small('select count(*) from orders where status = \'s' + i + '\';', String(1000 + i * 37), '09:1' + i + ':00', false));
    var f3 = X.frame(t, { w: W2, h: 440, align: 'end', cap: '3 · Taller than the window: it follows while you are at the bottom', items: many.concat([K.a.prompt({})]), ov: [scrollbar(t, 0.62, 0.38)], note: 'New output and every keystroke keep the prompt in view, because you were already at the bottom.' });
    var f4 = X.frame(t, { w: W2, h: 440, cap: '4 · Scrolled up to read: it stays where you are', items: many.slice(0, 4), ov: [scrollbar(t, 0.12, 0.38), callout(t, 'RaviBot\'s block arrives below. The view does not move; the scrollbar grows. ⌘↓ or typing at the prompt brings you back down.', 380, 300, 320)], note: 'Rule: follow only when the view was within one line of the bottom before the change. Your own ↵ and typing always scroll to the prompt.' });
    return { kicker: 'Terminal behaviour', title: 'Top-down, and follow only when you are at the bottom', sub: 'Today every new line calls scroll_to_bottom. After: one follow() that scrolls only if the view was at the bottom (within one line) before the change; your own ↵, typing and ⌘↓ still go to the prompt. The transcript is laid out from the top, so a short session leaves its space below the prompt.', w: 1600, h: 1200, frames: [f1, f2, f3, f4] };
  };
  function scrollbar(t, top, h) { return { s: 'position: absolute; right: 3px; top: calc(34px + ' + (top * 100) + '%); width: 6px; height: ' + (h * 100) + '%; border-radius: 3px; background: ' + J().alpha(t.mutedFg, 0.4) + ';', rows: [] }; }
  function J() { return window.JN; }

  /* ---------- motion ---------- */
  MAKE.motion = function (t) {
    var K = kits(t);
    var sql = "SELECT id, order_id, amount, now() - created_at AS waiting\nFROM refunds\nWHERE state = 'queued'\nORDER BY created_at\nLIMIT 5;";
    var prev = K.a.block({ by: 'you', sql: "select count(*) from refunds where state = 'queued';", at: '15:40:02', ms: '4 ms', status: 'ok', result: { table: { cols: ['count'], rows: [['41']] }, foot: '(1 row)' } }, { agents: true, first: true });
    var mk = function (cap, items, note) { return X.frame(t, { w: W3, h: 600, cap: cap, items: [prev].concat(items), note: note }); };
    var res = { table: { cols: ['id', 'order_id', 'amount', 'waiting'], rows: [['3301', '88102', '129.00', '9 days 02:14'], ['3307', '88140', '64.50', '8 days 21:03'], ['3312', '88177', '412.00', '8 days 04:51']] }, foot: '(5 rows)' };
    var A = 'RaviBot';
    var b = function (o) { return K.a.block(Object.assign({ by: 'agent', agent: A, title: 'Oldest queued refunds', reason: 'You asked which wait longest', sql: sql, at: '15:40:20' }, o), { agents: true }); };
    var frames = [
      mk('0 ms · the line opens', [agentLine(K, t, { text: sql, partial: 0, label: 'typing' }), K.a.prompt({})], 'RaviBot\'s own line above your prompt, caret only.'),
      mk('90 ms · typing, highlighted as it goes', [agentLine(K, t, { text: sql, partial: 46, label: 'typing' }), K.a.prompt({})], 'About 3 ms a character, in chunks of one frame (16 ms).'),
      mk('280 ms · all of it, final', [agentLine(K, t, { text: sql, label: 'typed' }), K.a.prompt({})], 'The whole statement, exactly as sent. A 40-line query also takes 280 ms: the chunks grow.'),
      mk('Then it runs', [b({ status: 'run', ms: '0.4 s', running: true }), K.a.prompt({})], 'The line becomes the block; the spinner in the margin.'),
      mk('Then the result', [b({ status: 'ok', ms: '6 ms', result: res }), K.a.prompt({})], ''),
      mk('Reduced motion, or a burst', [b({ status: 'ok', ms: '6 ms', result: { table: res.table, foot: '(5 rows)' } }), b({ title: 'Refunds by reason', reason: '', sql: 'SELECT reason, count(*) FROM refunds GROUP BY reason;', status: 'run', ms: '0.1 s', running: true }), K.a.prompt({})], 'No typing when the system asks for reduced motion, or when the next statement is already queued (the agent sent another before this one finished typing): each appears whole at once.'),
      mk('You are typing too', [agentLine(K, t, { text: sql, partial: 70, label: 'typing' }), K.a.prompt({ text: 'select * from refunds where order_id = 8810' })], 'RaviBot types on its own line; your prompt, its text and caret never move. Its block is inserted above your prompt when it runs.'),
      mk('ask_to_run while you type', [cardItem(K, t, K.a.card({ tone: 'agent', head: [S('For you to run  ', c(t.fg)), S('Hold the three late orders', c(t.fg, 'font-weight: 500;'))], lines: [[S('RaviBot put it in your prompt below, name and all. Edit either; ↑ brings back what you had typed.', c(t.mutedFg))]], buttons: [X.btn(t, "Don't run"), X.btn(t, 'Run ↵', 'primary')] }), [K.a.mline([X.mark(t, A, 14), S(A, c(t.fg, 'font-weight: 500;'))])]), K.a.prompt({ text: "UPDATE orders SET status = 'on_hold' WHERE id IN (88102, 88140, 88177);", waiting: true })], 'As today: the ask replaces what you were typing (select * from refunds where order_id = 8810); ↑ brings it back. Nothing runs until you press Run.')
    ];
    return { kicker: 'Motion · the agent types', title: 'Fast enough to follow, never slower than the work', sub: 'Timing: 3 ms a character, at most 280 ms for the whole statement (characters per 16 ms frame = max(5, length ÷ 17)). Syntax colours fill in as each chunk lands. The statement runs when typing ends; the text shown is the final text, never changed or hidden. Your own typing is never animated.', w: 1600, h: 1960, frames: frames };
  };

  /* ---------- entry points, changes, ideas ---------- */
  MAKE.entry = function (t) {
    var K = kits(t);
    var e = X.sheet(t, { w: 732, h: 800, noTab: true, cap: 'Entry points: nothing new opens anything', items: sheetRows(K, t, [
      ['⌃` ', 'New terminal on the front connection', 'unchanged'],
      ['⌘K', 'Palette › New terminal, Terminal settings', 'unchanged'],
      ['Sidebar', 'Connection › Open terminal; status header Settings', 'unchanged'],
      ['Agent', 'run_sql / ask_to_run / annotate open or reuse its terminal', 'unchanged'],
      ['Agent page', 'Show on the Agent page (strip ⋯); ShowStep from the agent\'s name in the margin', 'moved: the agent\'s name'],
      ['AgentDetails', 'From the agent\'s mark and name (margin, strip, cards)', 'unchanged trigger'],
      ['⌘↵ / ↵ / ⇧↵', 'Run statement / run if complete / new line', 'unchanged'],
      ['Esc / ⌃C', 'Cancel the run, else clear the input; Esc is Don\'t run on a card', 'unchanged'],
      ['⌘↑ ⌘↓', 'Previous / next block (select)', 'unchanged'],
      ['⌘C', 'Copy menu of the selected block', 'unchanged'],
      ['⌘L', 'Clear the blocks', 'unchanged'],
      ['⌃R', 'Search History', 'unchanged'],
      ['Tab  →  ⌘→', 'Suggestions (phase 13); ⌃Space or ⌥Esc opens the list', 'unchanged'],
      ['↑ ↓', 'This tab\'s inputs, from an empty prompt', 'unchanged'],
      ['Right-click / ⋯', 'Block menu: Copy, Rename query…, Open in grid, Show as', 'unchanged'],
      ['Errors', 'File links in output (\\o, \\copy, \\w) open the file', 'restyled: ink, dotted underline'],
      ['First run', 'Welcome lines with the keys', 'restyled: keycaps']
    ]).concat([heading(K, t, 'Shortcut check'), para(K, t, 'No shortcut is added or changed. Checked crates/terminal/src/lib.rs bindings (secondary-c/l/up/down, ctrl-r, escape, ctrl-c, enter, shift-enter, tab, up, down, →, secondary-→, ctrl-space / alt-escape) against CLAUDE.md\'s app shortcuts (⌘K, ⌘;, ⌘,, ⌘↵, ⌘⇧↵, ⌘T, ⌘W, ⌘N, ⌘B, ⌘J): no clash. ⌘/ stays unbound.', { color: t.mutedFg })]) });
    var ch = X.sheet(t, { w: 732, h: 800, noTab: true, cap: 'Interactions that change', items: sheetRows(K, t, [
      ['Scroll follow', 'Follows only when you were at the bottom; your own input still scrolls.', 'behaviour'],
      ['Agent typing', 'Its statements type in (≤ 280 ms) on its own line, then run. Instant under reduced motion or in a burst.', 'motion, asked for'],
      ['ask_to_run', 'As today: it replaces the prompt; ↑ brings your text back. Only restyled.', 'unchanged (decided 12 Dec)'],
      ['Step link', 'The run · step line is gone from the margin (the Activity list shows it); the agent\'s name links to the step (same ShowStep).', 'moved'],
      ['Selected block', 'Neutral muted wash instead of the blue selection.', 'look'],
      ['Narrow', 'Under 90 columns the margin folds into one meta line.', 'layout']
    ]).concat([heading(K, t, 'Ideas, not in this phase'), para(K, t, '• A "↓ New output" pill when you are scrolled up and something arrives.\n• Column type hints in the result header on hover.\n• A per-block "Copy as INSERT".\n• Suggestion rows for \\ commands with their one-line help.', { color: t.mutedFg })]) });
    return { kicker: 'Entry points', title: 'Same doors, same keys; what moves and what is only restyled', sub: 'Checked against crates/terminal (lib.rs actions and bindings, view.rs, the strip\'s ⋯ menu, the block menu) and crates/app.', w: 1600, h: 1660, frames: [e, ch] };
  };

  /* ---------- editing: syntax ---------- */
  MAKE.syntax = function (t) {
    var K = kits(t);
    var long = K.a.block({ by: 'you', title: 'Monthly revenue by country', rename: true, sql: SC.Q.revenue.split('\n').slice(0, 22).join('\n'), at: '10:02:11', ms: '412 ms', status: 'ok', result: { table: { cols: ['country', 'month', 'orders', 'revenue'], rows: [['US', '2026-11', '3212', '791204.11'], ['DE', '2026-11', '2988', '702113.40']] }, foot: '(196 rows)', more: 194 } }, { first: true });
    var typing = K.a.prompt({ text: "select o.id, o.total::numeric(12,2), c.\"Display Name\"\nfrom orders o\njoin customers c on c.id = o.customer_id\nwhere o.placed_at >= :since -- psql variable\n  and o.status in ('paid', 'shipped')\n  and o.meta ->> 'tier' = 'gold'" });
    var f1 = X.frame(t, { w: W2, h: 880, cap: 'Postgres: past block and the prompt as you type', items: [long, typing], note: 'Same palette in past blocks and at the prompt. Quoted identifiers stay ink; table names (orders, customers) are the one accent; :since is a psql variable (sand, like literals); ::numeric is a cast (type in sky, like keywords; :: as an operator).' });
    var ora = [
      K.a.block({ by: 'you', sql: "SET SERVEROUTPUT ON", at: '11:20:01', status: 'none', result: { text: [] } }, { first: true }),
      K.a.block({ by: 'you', sql: "DECLARE\n  v_total NUMBER;\nBEGIN\n  SELECT SUM(total) INTO v_total FROM orders WHERE status = '&status';\n  DBMS_OUTPUT.PUT_LINE('Total: ' || v_total);\nEND;\n/", at: '11:20:09', ms: '0.21 s', status: 'ok', result: { text: [[['old   4:   ...WHERE status = \'&status\';', 'm']], [['new   4:   ...WHERE status = \'paid\';', 'm']], 'Total: 14902210.05', '', [['PL/SQL procedure successfully completed.', 'm']]] } }),
      K.a.block({ by: 'you', sql: "SELECT * FROM orders WHERE ROWNUM <= 3 AND placed_at > SYSDATE - 7;", at: '11:20:30', ms: '12 ms', status: 'ok', result: { text: [[['        ID STATUS        TOTAL', 'b']], [['---------- ------- ----------', 'f']], [['     88102 shipped     129.00', '']], [['     88140 shipped      64.50', '']], [['     88177 paid        412.00', '']], '', [['3 rows selected.', 'm']]] } }),
      K.a.prompt({ engine: 'ora 23ai', who: 'JNANA@FREEPDB1', text: "select * from customers where name like '&&prefix%'" })
    ];
    var f2 = X.frame(t, { w: W2, h: 880, cap: 'Oracle: &substitution, PL/SQL with /, SQL*Plus output', tabTitle: 'oracle-free · Terminal', items: ora });
    var my = [
      K.a.block({ by: 'you', sql: "SELECT `order`.id, `order`.total FROM `order` LIMIT 20, 3;", at: '12:01:10', ms: '1 ms', status: 'ok', result: { table: { cols: ['id', 'total'], rows: [['21', '88.00'], ['22', '412.50'], ['23', '19.99']] }, foot: '3 rows in set (0.00 sec)' } }, { first: true }),
      K.a.prompt({ engine: 'mariadb 11.4', who: 'jnana@shop', text: "select json_extract(meta, '$.tier') from customers\\G" })
    ];
    var f3 = X.frame(t, { w: W2, h: 280, align: 'end', cap: 'MySQL / MariaDB: backquoted names, \\G', tabTitle: 'shop-maria · Terminal', items: my });
    var spec = X.sheet(t, { w: W2, h: 280, noTab: true, cap: 'What the highlighter knows (one SQL grammar for all three engines)', items: [para(K, t, 'Keywords, functions (a name before "("), strings, numbers, comments (-- and /* */), operators and punctuation, types after ::, quoted identifiers ("…" and `…`) and variables: psql :name, :\'name\', :"name"; SQL*Plus &name and &&name; bind :1. Today variables use the warning tone; after, sand like other literals, so ochre keeps its own meanings (wrote data, uncommitted; waiting is the two bars). Table names: the name after FROM, JOIN, INTO, UPDATE, TABLE or DESCRIBE, schema.table included, and each name in a FROM list. Result values are never in the keyword colour except booleans, so a result can\'t be read as a query.', { color: t.mutedFg })] });

    return { kicker: 'Editing · syntax', title: 'A palette you can read at a glance, distinct from result values', sub: 'Sky semibold keywords, lime-olive table names, ink semibold functions, sand strings, numbers and variables, grey italic comments, ink columns. No hue the terminal uses for a state or a prompt kind. Same in the prompt, in past blocks, and in the cards\' Statement field.', w: 1600, h: 1260, frames: [f1, f2, f3, spec] };
  };

  /* ---------- editing: autocomplete ---------- */
  function suggestList(K, t, o) {
    var rows = [];
    var r = function (label, kind, sel, extra) {
      return row([S(label, c(t.fg, 'font: 400 13px/26px ' + t.mono + ';'))].concat(extra || []), kind ? [S(kind, c(t.mutedFg))] : [], '', 'font: 400 12px/26px ' + t.sans + ';', 'border-radius: 5px; margin: 0 4px; padding: 0 8px !important;' + (sel ? 'background: ' + t.sel + ';' : ''));
    };
    var hist = function (typed, ins, time, sel) { return row([S(typed, c(t.mutedFg, 'font: 400 13px/26px ' + t.mono + ';')), S(ins, c(t.fg, 'font: 400 13px/26px ' + t.mono + ';'))], [S(time, c(t.mutedFg))], '', 'font: 400 12px/26px ' + t.sans + ';', 'border-radius: 5px; margin: 0 4px; padding: 0 8px !important;' + (sel ? 'background: ' + t.sel + ';' : '')); };
    var query = function (name, sql, time, sel) {
      return [row([S(name, c(t.mutedFg, 'font: 500 12px/18px ' + t.sans + ';'))], [S(time, c(t.mutedFg))], 'padding-top: 4px;', 'font: 400 12px/18px ' + t.sans + ';', 'margin: 0 4px; padding: 0 8px !important;' + (sel ? 'background: ' + t.sel + '; border-radius: 5px 5px 0 0;' : '')),
        row(X.sqlSpans(sql, t.syn, 'font: 400 13px/22px ' + t.mono + ';'), [], 'padding-bottom: 4px;', '', 'margin: 0 4px; padding: 0 8px !important;' + (sel ? 'background: ' + t.sel + '; border-radius: 0 0 5px 5px;' : ''))];
    };
    /* Units: a word or continuation is one row, a whole query two (its name above its SQL). */
    var words = (o.words || []).map(function (w, i) { return [r(w[0], w[1], o.sel === i)]; });
    var hunits = [];
    (o.cont || []).forEach(function (h, i) { hunits.push([hist(h[0], h[1], h[2], o.sel === 10 + i)]); });
    (o.queries || []).forEach(function (q, i) { hunits.push(query(q[0], q[1], q[2], o.sel === 20 + i)); });
    var groups = o.historyFirst ? [hunits, words] : [words, hunits];
    /* Above the prompt the list is mirrored: row 0 (the grey text's) sits next to the prompt. */
    if (o.up) groups = groups.slice().reverse().map(function (g) { return g.slice().reverse(); });
    groups.filter(function (g) { return g.length; }).forEach(function (g, i) { if (i > 0) rows.push(sep(t)); g.forEach(function (u) { rows = rows.concat(u); }); });
    rows.push(row([S(o.source || 'History from shop-dev', c(t.mutedFg))], (o.keys || [['Tab', 'One word'], ['→', 'All of it'], ['↑', 'Choose']]).reduce(function (a, k) { return a.concat([X.key(t, k[0]), S(k[1], c(t.mutedFg))]); }, []), 'font: 400 12px/28px ' + t.sans + ';', 'gap: 0; font: 400 12px/28px ' + t.sans + ';', 'border-top: 1px solid ' + t.border + '; margin-top: 4px; padding: 0 12px !important;'));
    return rows;
  }
  MAKE.complete = function (t) {
    var K = kits(t);
    var ctxBlocks = SC.soloSession().slice(2, 5).map(function (b, i) { return K.a.block(b, { first: i === 0 }); });
    var p1 = K.a.prompt({ text: 'select * from cus', ghost: [S('tomers', c(t.lineNo, 'font: 400 14px/22px ' + t.mono + ';')), X.key(t, 'Tab')] });
    var f1 = X.frame(t, { w: W2, h: 520, align: 'end', cap: 'The list above the prompt: words lead mid-word', items: ctxBlocks.concat([p1]),
      ov: [popover(t, 160, -64, 520, suggestList(K, t, { up: true, words: [['customers', 'table · often used'], ['customers_by_country', 'view'], ['customer_id', 'column · orders'], ['current_date', 'function']], cont: [['select * from cus', 'tomers where tier = \'gold\'', '07:12']], queries: [['Gold customers', "select * from customers where tier = 'gold' order by created_at desc", 'Yesterday']] }))],
      note: 'Rows sit in register with the typed text. Kind words are quiet; the selected row (none yet) uses the kit\'s list selection. Row 0 is the grey text\'s, next to the prompt.' });
    var p2 = K.a.prompt({ text: 'select * from cus', ghost: [S('tomers_by_country', c(t.fg, 'font: 400 14px/22px ' + t.mono + ';')), X.key(t, 'Tab'), S('insert', c(t.lineNo, 'font: 400 11px/1 ' + t.sans + ';'))] });
    var f2 = X.frame(t, { w: W2, h: 520, align: 'end', cap: 'A row chosen with ↑: Tab inserts it', items: ctxBlocks.concat([p2]),
      ov: [popover(t, 160, -64, 520, suggestList(K, t, { up: true, sel: 1, words: [['customers', 'table · often used'], ['customers_by_country', 'view'], ['customer_id', 'column · orders'], ['current_date', 'function']], keys: [['Tab', 'Insert'], ['Esc', 'Hide']] }))] });
    var p3 = K.a.prompt({ text: 'select count(*) from orders where status', ghost: [] });
    p3.rows[0].l = p3.rows[0].l.map(function (s, i) { if (i === 0) return s; s.s += 'text-decoration: line-through; text-decoration-color: ' + t.mutedFg + ';'; return s; });
    var f3 = X.frame(t, { w: W2, h: 520, align: 'end', cap: 'A whole query chosen: it would replace the statement', items: ctxBlocks.concat([p3]),
      ov: [popover(t, 160, -64, 560, suggestList(K, t, { up: true, historyFirst: true, sel: 20, queries: [['Orders by status', 'select status, count(*) from orders group by 1 order by 2 desc', '09:17'], ['Unnamed', "select count(*) from orders where status = 'paid'", '08:40']], words: [['status', 'column · orders']], keys: [['Tab', 'Replace'], ['Esc', 'Hide']] }))] });
    var f4 = X.frame(t, { w: W2, h: 500, cap: 'Near the top (a new terminal): the list opens below, top down', items: [K.a.welcome(), K.a.prompt({ text: 'sel', ghost: [S('ect', c(t.lineNo, 'font: 400 14px/22px ' + t.mono + ';')), X.key(t, 'Tab')] })],
      ov: [popover(t, 160, 190, 520, suggestList(K, t, { words: [['select', 'keyword'], ['\\set', 'command']], cont: [['sel', "ect count(*) from orders;", '09:17']], keys: [['Tab', 'One word'], ['→', 'All of it'], ['↓', 'Choose']] }))] });
    return { kicker: 'Editing · autocomplete (phase 13)', title: 'Words and history, one list, quiet', sub: 'Restyled only: Inter 12 kind words, mono rows at 13, one hairline between the groups, the footer naming its source and keys. Selection is the kit\'s list selection. Placement as built: above the prompt when it fits, else below.', w: 1600, h: 1560, frames: [f1, f2, f3, f4] };
  };

  /* ---------- editing: suggestions and help ---------- */
  MAKE.suggest = function (t) {
    var K = kits(t);
    var g = function (txt) { return S(txt, c(t.lineNo, 'font: 400 14px/22px ' + t.mono + ';')); };
    var strong = function (txt) { return S(txt, c(t.mutedFg, 'font: 400 14px/22px ' + t.mono + ';')); };
    var f1 = X.frame(t, { w: W2, h: 150, cap: 'Grey text: the next word', items: [K.a.prompt({ text: 'select * from orders wh', ghost: [g('ere'), X.key(t, 'Tab')] })] });
    var f2 = X.frame(t, { w: W2, h: 150, cap: 'A strong continuation from History: Tab after the first word, ⌘→ at the end', items: [K.a.prompt({ text: 'select * from orders where ', ghost: [strong('status'), X.key(t, 'Tab'), g(" = 'paid' and placed_at >= now() - interval '7 days'"), X.key(t, '⌘→')] })] });
    var search = popover(t, 16, -64, 700, [
      row([S('⌕ ', c(t.mutedFg)), S('refund', c(t.fg)), S('', 'display: inline-block; width: 2px; height: 15px; background: ' + t.fg + '; vertical-align: -2px;')], [S('This connection ▾', c(t.mutedFg))], 'font: 400 13px/32px ' + t.sans + ';', 'font: 400 12px/32px ' + t.sans + ';', 'border-bottom: 1px solid ' + t.border + '; padding: 0 12px !important; margin-bottom: 4px;'),
      menuRow(t, 'Oldest queued refunds', '15:40', true), row(X.sqlSpans("SELECT id, order_id, amount FROM refunds WHERE state = 'queued' ORDER BY created_at", t.syn, 'font: 400 12px/18px ' + t.mono + ';'), [], 'padding: 0 8px 6px;', '', 'margin: 0 4px; background: ' + t.sel + '; border-radius: 0 0 5px 5px; margin-top: -2px;'),
      menuRow(t, 'Refunds by reason', 'Yesterday'), row(X.sqlSpans('SELECT reason, count(*) FROM refunds GROUP BY reason', t.syn, 'font: 400 12px/18px ' + t.mono + ';'), [], 'padding: 0 8px 6px;', ''),
      menuRow(t, 'No name yet', '2 Dec'), row(X.sqlSpans("select count(*) from refunds where state = 'queued';", t.syn, 'font: 400 12px/18px ' + t.mono + ';'), [], 'padding: 0 8px 6px;', ''),
      row([S('Matches names, tables and SQL on this connection', c(t.mutedFg))], [X.key(t, '↵'), S('Put in prompt', c(t.mutedFg)), X.key(t, 'Esc'), S('Close', c(t.mutedFg))], 'font: 400 12px/28px ' + t.sans + ';', 'gap: 0; font: 400 12px/28px ' + t.sans + ';', 'border-top: 1px solid ' + t.border + '; margin-top: 4px; padding: 0 12px !important;')
    ]);
    var f3 = X.frame(t, { w: W2, h: 660, align: 'end', cap: '⌃R: search History, just above the prompt', items: SC.soloSession().slice(0, 5).map(function (b, i) { return K.a.block(b, { first: i === 0 }); }).concat([K.a.prompt({})]), ov: [search] });
    var help = K.a.block({ by: 'you', sql: '\\?', at: '09:10:00', status: 'none', result: { text: [
      [['General', 'b']], [['  \\q                     ', ''], ['close this terminal tab', 'm']], '', [['Help', 'b']], [['  \\?                     ', ''], ['show this list of commands', 'm']], [['  \\h [NAME]              ', ''], ['help on SQL commands', 'm']], '',
      [['Informational (options: + = more detail)', 'b']], [['  \\d[+] [NAME]           ', ''], ['describe table, view or sequence', 'm']], [['  \\dt[+] [PATTERN]       ', ''], ['list tables', 'm']], [['  \\df \\dn \\du \\dv \\l     ', ''], ['functions, schemas, roles, views, databases', 'm']], '',
      [['Formatting', 'b']], [['  \\pset [NAME [VALUE]]   ', ''], ['set an output option', 'm']], [['  \\x [on|off|auto]       ', ''], ['expanded output', 'm']], [['  \\timing [on|off]       ', ''], ['show how long each statement takes', 'm']], '',
      [["SQL only: \\! and piped output (\\o |, \\g |) are refused.", 'm']]
    ] } }, { first: true });
    var hh = K.a.block({ by: 'you', sql: '\\h UPDATE', at: '09:10:20', status: 'none', result: { text: [[['Command:     ', 'm'], ['UPDATE', 'b']], [['Description: ', 'm'], ['update rows of a table']], [['Syntax:', 'm']], "UPDATE [ ONLY ] table_name [ * ] [ [ AS ] alias ]", "    SET { column_name = { expression | DEFAULT } | ... } [, ...]", "    [ FROM from_item [, ...] ]", "    [ WHERE condition | WHERE CURRENT OF cursor_name ]", "    [ RETURNING * | output_expression [ [ AS ] output_name ] [, ...] ]"] } });
    var f4 = X.frame(t, { w: W2, h: 672, cap: '\\? and \\h: the client\'s help, on the result surface', items: [help, hh, K.a.prompt({})] });
    return { kicker: 'Editing · suggestions and help', title: 'Grey text, ⌃R and the client\'s help', sub: 'Grey text in the line-number grey, a strong continuation\'s first word a step darker; hint keycaps are Inter 11 hairline keycaps, never filled. Nothing new: these are phase 13 and the console\'s own help, restyled.', w: 1600, h: 1420, frames: [f1, f2, f3, f4] };
  };

  /* ---------- results: three options ---------- */
  MAKE.results = function (t) {
    var K = kits(t), f = K.f, P = t.syn;
    var data = { cols: ['id', 'customer', 'status', 'total', 'placed_at'], rows: [['88102', 'Ada Okafor', 'shipped', '129.00', '2026-12-02 14:10'], ['88140', 'Lin Wei', 'shipped', '64.50', '2026-12-02 15:41'], ['88177', 'Sara Lind', 'paid', '412.00', '2026-12-03 09:02'], ['90211', 'Tom Price', 'pending', '18.99', '2026-12-04 11:30'], ['90254', 'Mia Ross', 'paid', '-77.10', '2026-12-04 12:12'], ['90301', 'Ken Ito', 'cancelled', '250.00', '2026-12-05 08:47']] };
    var T = X.table(data.cols, data.rows);
    data = { cols: data.cols.slice(0, 4), rows: data.rows.map(function (r) { return r.slice(0, 4); }) };
    T = X.table(data.cols, data.rows);
    var sql = "select o.id, c.name as customer, o.status, o.total\nfrom orders o join customers c on c.id = o.customer_id\norder by o.placed_at limit 6;";
    /* The frames are a third of the board wide, so the margin folds (as under 90 columns). */
    var base = function (rows) { return K.a.block({ by: 'you', sql: sql, at: '10:12:40', ms: '3 ms', status: 'ok' }, { first: true, narrow: true }); };
    /* Option A: psql rules on the surface (recommended). */
    var a = base(); a.rows = a.rows.concat(K.a.resultRows({ table: data, foot: '(6 rows)' }));
    /* Option B: quiet zebra, no column rules (the │ characters drawn in the surface colour, kept for copy). */
    var b = base();
    var bRows = [];
    var hide = function (spans, bg) { return spans.map(function (s) { if (s.t === '│') s.s = c(bg); return s; }); };
    var headB = X.row(hide(X.tableLine(T, t, -1, null, { headColor: t.mutedFg }), t.bg), [], f.res + 'font-weight: 600; border-bottom: 1px solid ' + t.border + ';');
    bRows.push(headB);
    T.rows.forEach(function (x, i) { var bg = i % 2 ? t.chrome : t.bg; bRows.push(X.row(hide(X.tableLine(T, t, i, P), bg), [], f.res + 'background: ' + bg + ';')); });
    bRows.push(X.row([S('(6 rows)', c(t.mutedFg))], [], f.meta + 'padding-top: 4px;'));
    bRows[0].ls += 'margin-top: 8px;';
    b.rows = b.rows.concat(bRows);
    /* Option C: header band, hairlines between rows, no surface. */
    var cc = base();
    var cRows = [];
    cRows.push(X.row(hide(X.tableLine(T, t, -1, null, { headColor: t.fg }), t.muted), [], f.res + 'background: ' + t.muted + '; border-radius: 6px 6px 0 0; margin-top: 8px; font-weight: 600;'));
    T.rows.forEach(function (x, i) { cRows.push(X.row(hide(X.tableLine(T, t, i, P), t.bg), [], f.res + 'border-bottom: 1px solid ' + J().alpha(t.border, 0.7) + ';')); });
    cRows.push(X.row([S('6 rows', c(t.mutedFg))], [], f.meta + 'padding-top: 4px;'));
    cc.rows = cc.rows.concat(cRows);
    var next = function () { return K.a.block({ by: 'you', sql: 'select count(*) from orders;', at: '10:12:51', ms: '14 ms', status: 'ok', result: { table: { cols: ['count'], rows: [['200412']] }, foot: '(1 row)' } }, { narrow: true }); };
    var b2 = next(); var c2 = next();
    b2.rows = b2.rows.slice(0, 2).concat([X.row(X.tableLine(X.table(['count'], [['200412']]), t, -1, null, { headColor: t.mutedFg }), [], f.res + 'border-bottom: 1px solid ' + t.border + '; margin-top: 8px;'), X.row(X.tableLine(X.table(['count'], [['200412']]), t, 0, P), [], f.res), X.row([S('(1 row)', c(t.mutedFg))], [], f.meta)]);
    c2.rows = c2.rows.slice(0, 2).concat([X.row(X.tableLine(X.table(['count'], [['200412']]), t, -1, null), [], f.res + 'background: ' + t.muted + '; margin-top: 8px; font-weight: 600;'), X.row(X.tableLine(X.table(['count'], [['200412']]), t, 0, P), [], f.res + 'border-bottom: 1px solid ' + t.border + ';'), X.row([S('1 row', c(t.mutedFg))], [], f.meta)]);
    var fr = function (cap, items, note) { return X.frame(t, { w: W3, h: 560, cap: cap, items: items.concat([K.a.prompt({ narrow: true })]), note: note }); };
    return { kicker: 'Results · three options on the same data', title: 'How a result sits under its query: A is chosen', sub: 'Chosen 12 Dec: A, psql rules on a surface. B and C stay here for the record. Header, separators, alignment, padding, density, the row count and the gap to the query. The client\'s text is the same in all three (copy gives psql\'s characters); only the drawing differs.', w: 1600, h: 900, frames: [
      fr('A · psql rules on a surface (chosen)', [a, next()], 'Surface on theme.title_bar with a hairline; │ in the line-number grey; header semibold with a hairline under the headings only; numbers right, tabular; 20 px rows; "(6 rows)" inside, Inter 12 muted. The surface alone separates result from query. Reads like psql, so it keeps the console\'s promise.'),
      fr('B · quiet zebra, no column rules', [b, b2], 'No surface: rows alternate background and chrome; │ drawn in the row colour; header muted semibold over one hairline. Lighter, but long rows lose their columns without rules and the zebra competes with the selected block.'),
      fr('C · header band, row hairlines', [cc, c2], 'A muted band for the header, a hairline under every row, no surface. Looks like a grid, which invites editing it can\'t do; densest feel; the band repeats on every tiny result.')
    ] };
  };

  /* ---------- results: data types ---------- */
  MAKE.types = function (t) {
    var K = kits(t);
    var b = function (sql, res, first, at) { return K.a.block({ by: 'you', sql: sql, at: at || '10:30:00', ms: '1 ms', status: 'ok', result: res }, { first: first }); };
    var pg = [
      b('select 42 as int, -7 as neg, 3.14159::numeric(8,5) as num, 1234567.5::money as money, 9.99::numeric(10,2) as price;', { table: { cols: ['int', 'neg', 'num', 'money', 'price'], rows: [['42', '-7', '3.14159', '$1,234,567.50', '9.99']] }, foot: '(1 row)' }, true),
      b("\\pset null '(null)'", { text: [[['Null display is "(null)".', 'm']]] }),
      b("select 'paid' as short, '' as empty, null as nothing, true as yes, false as no;", { table: { cols: ['short', 'empty', 'nothing', 'yes', 'no'], rows: [['paid', '', '(null)', 't', 'f']] }, foot: '(1 row)' }),
      b("select current_date, localtime(0), now(), interval '9 days 02:14:10', gen_random_uuid();", { table: { cols: ['current_date', 'localtime', 'now', 'interval', 'gen_random_uuid'], rows: [['2026-12-12', '14:02:30', '2026-12-12 14:02:30.118+00', '9 days 02:14:10', '6f1c2b8e-4a5d-4c1e-9b7a-2f0e8d3c1a44']] }, foot: '(1 row)', wide: true }),
      b("select '{\"tier\":\"gold\",\"tags\":[\"vip\",\"eu\"],\"limits\":{\"daily\":500}}'::jsonb as meta, array[1,2,3] as ids, '\\xdeadbeef'::bytea as raw, 'shipped'::order_status as state;", { text: [
        [[' meta', 'b'], ['                                                     │ ', 'f'], ['ids', 'b'], ['     │ ', 'f'], ['raw', 'b'], ['        │ ', 'f'], ['state', 'b']],
        [[' {', 'f'], ['"tier"', 'm'], [': ', 'f'], ['"gold"'], [', ', 'f'], ['"tags"', 'm'], [': [', 'f'], ['"vip"'], [', ', 'f'], ['"eu"'], ['], ', 'f'], ['"limits"', 'm'], [': {', 'f'], ['"daily"', 'm'], [': ', 'f'], ['500', 'n'], ['}}', 'f'], [' │ ', 'f'], ['{1,2,3}'], [' │ ', 'f'], ['\\xdeadbeef', 'm'], [' │ ', 'f'], ['shipped']]
      ], foot: '(1 row)' }),
      b("select id, note from orders where id in (88102, 90211);", { text: [
        [['   id  │ note', 'b']],
        [['  88102 │ ', 'f'], ['Left at the door, signed by', ''], ['  +', 'f']],
        [['        │ ', 'f'], ['  a neighbour (flat 3)', ''], ['        ', ''], ['  ', 'f']],
        [['  90211 │ ', 'f'], ['Customer asked: "can you ship to the office instead of home, and please call before…', ''], ['', 'f']]
      ], foot: '(2 rows)', wide: true })
    ];
    var f1 = X.frame(t, { w: 1000, h: 880, cap: 'PostgreSQL (psql formatting)', tabTitle: 'shop · Terminal', items: pg.concat([K.a.prompt({})]) });
    var spec = X.sheet(t, { w: 464, h: 880, noTab: true, cap: 'By type (Colour results on; off: all ink)', items: sheetRows(K, t, [
      ['Integer, decimal', [S('42  -7  3.14159', c(t.syn.num, K.f.res))], 'number · right · tnum'],
      ['Money, numeric(10,2)', [S('$1,234,567.50  9.99', c(t.syn.num, K.f.res))], 'as the server prints'],
      ['Text', [S('paid', c(t.fg, K.f.res))], 'ink, left'],
      ['Empty string vs NULL', [S('""  ', c(t.fg, K.f.res)), S('(null)', c(t.lineNo, K.f.res))], 'NULL in line-number grey; blank unless \\pset null'],
      ['Boolean', [S('t  f', c(t.syn.kw, K.f.res))], 'keyword sky'],
      ['Date and time',[S('2026-12-12 14:02:30+00', c(t.syn.str, K.f.res))], 'string sand'],
      ['Interval', [S('9 days 02:14:10', c(t.fg, K.f.res))], 'ink'],
      ['UUID', [S('6f1c2b8e-…', c(t.mutedFg, K.f.res))], 'muted'],
      ['JSON / JSONB', [S('{', c(t.lineNo, K.f.res)), S('"tier"', c(t.mutedFg, K.f.res)), S(': ', c(t.lineNo, K.f.res)), S('500', c(t.syn.num, K.f.res)), S('}', c(t.lineNo, K.f.res))], 'keys muted, punctuation faint'],
      ['Array', [S('{1,2,3}', c(t.fg, K.f.res))], 'ink'],
      ['bytea / RAW / BLOB', [S('\\xdeadbeef', c(t.mutedFg, K.f.res))], 'muted (was ink)'],
      ['Enum', [S('shipped', c(t.fg, K.f.res))], 'ink, as text'],
      ['Line breaks', [S('…signed by  ', c(t.fg, K.f.res)), S('+', c(t.lineNo, K.f.res))], 'psql\'s + in faint'],
      ['Very long', 'Never cut: the block scrolls sideways; the surface fades at its right edge.'],
      ['Highlighted rows', 'Agent-marked rows: the agent’s blue as a wash with a 3 px left edge, ink text semibold (today: ochre text). Not ochre, which means uncommitted.']
    ]) });
    var my = [b("select id, total, placed_at, is_gift, meta from orders limit 2;", { table: { cols: ['id', 'total', 'placed_at', 'is_gift', 'meta'], rows: [['21', '88.00', '2026-12-02 14:10:00', '0', '{"tier": "gold"}'], ['22', '412.50', '2026-12-03 09:02:11', '1', 'NULL']] }, foot: '2 rows in set (0.00 sec)' }, true), b("select id, note from orders where id = 21\\G", { text: [[['*************************** 1. row ***************************', 'm']], [['  id: ', 'm'], ['21', 'n']], [['note: ', 'm'], ['NULL', 'f']], [['1 row in set (0.00 sec)', 'm']]] })];
    var f2 = X.frame(t, { w: W2, h: 400, cap: 'MySQL / MariaDB: NULL printed, tinyint booleans, \\G', tabTitle: 'shop-maria · Terminal', items: my.concat([K.a.prompt({ engine: 'mariadb 11.4', who: 'jnana@shop' })]) });
    var ora = [b("SELECT id, total, placed_at, note FROM orders WHERE ROWNUM <= 2;", { text: [[['        ID      TOTAL PLACED_AT  NOTE', 'b']], [['---------- ---------- ---------- --------------------', 'f']], [['     88102        129 02-DEC-26  Left at the door', '']], [['     88140       64.5 02-DEC-26', '']], '', [['2 rows selected.', 'm']]] }, true)];
    var f3 = X.frame(t, { w: W2, h: 400, cap: 'Oracle: SQL*Plus columns, NULL as blank, NLS dates', tabTitle: 'oracle-free · Terminal', items: ora.concat([K.a.prompt({ engine: 'ora 23ai', who: 'JNANA@FREEPDB1' })]) });
    return { kicker: 'Results · by data type', title: 'Every type as each engine returns it', sub: 'Colours come from the SpanKind the console already gives each value (Number, Bool, Temporal, Json, Binary, Uuid, Null, Text); the only change is Binary moving to muted and NULL to the line-number grey.', w: 1600, h: 1720, frames: [f1, spec, f2, f3] };
  };

  /* ---------- results: shapes ---------- */
  MAKE.shapes = function (t) {
    var K = kits(t);
    var b = function (o, first) { return K.a.block(Object.assign({ by: 'you', at: '11:00:00', ms: '2 ms', status: 'ok' }, o), { first: first }); };
    var col1 = [
      b({ sql: 'select count(*) from orders;', result: { table: { cols: ['count'], rows: [['200412']] }, foot: '(1 row)' } }, true),
      b({ sql: 'select * from customers where id = 4410;', result: { table: { cols: ['id', 'name', 'email', 'country', 'tier'], rows: [['4410', 'Ada Okafor', 'ada@example.com', 'GB', 'gold']] }, foot: '(1 row)' } }),
      b({ sql: 'select id, status, total from orders;', result: { table: { cols: ['id', 'status', 'total'], rows: [['1', 'shipped', '129.00'], ['2', 'paid', '64.50'], ['3', 'paid', '412.00'], ['4', 'pending', '18.99']] }, foot: '(4,812 rows)', more: 4808 }, prose: [['Ran as: … LIMIT 10000 (the row limit in Preferences)']] }),
      b({ sql: "select * from refunds where state = 'lost';", result: { table: { cols: ['id', 'order_id', 'amount', 'state', 'created_at'], rows: [] }, foot: '(0 rows)' } }),
      b({ sql: "update orders set status = 'on_hold' where customer_id = 4410;", result: { text: [[['UPDATE 12', 'm']]] } }),
      b({ sql: 'create table tmp_audit (id bigint, at timestamptz);', result: { text: [[['CREATE TABLE', 'm']]] } }),
      b({ sql: "set statement_timeout = '5s';", result: { text: [[['SET', 'm']]] } })
    ];
    var col2 = [
      b({ sql: 'select count(*) from orders; select count(*) from refunds;', result: { sets: [{ table: { cols: ['count'], rows: [['200412']] }, foot: '(1 row)' }, { table: { cols: ['count'], rows: [['4120']] }, foot: '(1 row)' }] } }, true),
      b({ sql: "do $$ begin raise notice 'refund queue: % rows', 41; end $$; select 41 as queued;", result: { notices: [['NOTICE', 'refund queue: 41 rows']], table: { cols: ['queued'], rows: [['41']] }, foot: '(1 row)' } }),
      b({ sql: 'commit;', result: { notices: [['WARNING', 'there is no transaction in progress']], text: [[['COMMIT', 'm']]] } }),
      b({ sql: "explain analyze select * from orders where customer_id = 4410;", ms: '0.9 ms', result: { text: [[['                QUERY PLAN                  ', 'h']], ' Index Scan using orders_customer_idx on orders  (cost=0.42..48.61 rows=12 width=52)', '                                     (actual time=0.021..0.044 rows=12 loops=1)', '   Index Cond: (customer_id = 4410)', [[' Planning Time: ', 'm'], ['0.102 ms', 'n']], [[' Execution Time: ', 'm'], ['0.071 ms', 'n']]], foot: '(5 rows)' } })
    ];
    var f1 = X.frame(t, { w: W2, h: 1260, cap: 'Single value · one row · many rows · 0 rows · command tags', items: col1.concat([K.a.prompt({})]) });
    var f2 = X.frame(t, { w: W2, h: 1260, cap: 'Several result sets · notices · EXPLAIN', items: col2.concat([b({ sql: SC.Q.revenue.split('\n').slice(-3).join('\n').replace('FROM growth', 'select * from revenue_wide'), result: { table: SC.T.revenue, foot: '(196 rows)', more: 186, wide: true } }), K.a.prompt({})]), note: 'A very wide result keeps one line per row and scrolls sideways on its own; the surface fades at the right edge and shows a sideways scrollbar under its last row.' });
    return { kicker: 'Results · shapes', title: 'From one value to a plan', sub: 'Expanded (\\x) output is on the you-alone board and in Commands. Every shape sits on the same surface; command tags (UPDATE 12, CREATE TABLE, SET) are muted on it, so even a write\'s outcome never looks like part of the query.', w: 1600, h: 1460, frames: [f1, f2] };
  };

  /* ---------- states: commands ---------- */
  MAKE.commands = function (t) {
    var K = kits(t);
    var b = function (o, first) { return K.a.block(Object.assign({ by: 'you', at: '09:30:00', status: 'none' }, o), { first: first }); };
    var link = function (p) { return [S(p, c(t.fg, 'text-decoration: underline dotted; text-underline-offset: 3px; cursor: pointer;'))]; };
    var col1 = [
      b({ sql: '\\timing on', result: { text: [[['Timing is on.', 'm']]] } }, true),
      b({ sql: 'select pg_sleep(0.2);', status: 'ok', ms: '201 ms', result: { table: { cols: ['pg_sleep'], rows: [['']] }, foot: '(1 row)', timing: '201.334 ms' } }),
      b({ sql: '\\pset format unaligned', result: { text: [[['Output format is unaligned.', 'm']]] } }),
      b({ sql: 'select id, status from orders limit 3;', status: 'ok', ms: '1 ms', result: { text: [[['id|status', 'b']], '88102|shipped', '88140|shipped', '88177|paid', [['(3 rows)', 'm']]] } }),
      b({ sql: '\\pset format csv', result: { text: [[['Output format is csv.', 'm']]] } }),
      b({ sql: 'select id, total from orders limit 2;', status: 'ok', ms: '1 ms', result: { text: ['id,total', '88102,129.00', '88140,64.50'] } }),
      b({ sql: '\\x auto', result: { text: [[['Expanded display is used automatically.', 'm']]] } }),
      b({ sql: "\\watch 2", status: 'run', ms: '6.0 s', running: true, result: { text: [[['Sat 12 Dec 2026 09:31:02 (every 2s)', 'm']], [[' count ', 'h']], [['    41', 'n']], '', [['Sat 12 Dec 2026 09:31:04 (every 2s)', 'm']], [[' count ', 'h']], [['    42', 'n']]] } })
    ];
    var col2 = [
      b({ sql: '\\o ~/exports/refunds.txt', result: { text: [link('~/exports/refunds.txt').concat([S('  Query results now go to this file.', c(t.mutedFg))])] } }, true),
      b({ sql: "\\copy (select * from refunds) to '~/exports/refunds.csv' csv header", status: 'ok', ms: '38 ms', result: { text: [[['COPY 4120', 'm']], link('~/exports/refunds.csv')] } }),
      b({ sql: '\\w ~/sql/refunds.sql', result: { text: [link('~/sql/refunds.sql').concat([S('  written', c(t.mutedFg))])] } }),
      b({ sql: '\\i ~/sql/checks.sql', status: 'ok', ms: '12 ms', result: { text: [[['Running ', 'm']].concat([['~/sql/checks.sql', '']]), [[' count ', 'h']], [['     0', 'n']], [['(1 row)', 'm']]] } }),
      b({ sql: "\\echo Refunds checked at :'now'", result: { text: ['Refunds checked at 09:33'] } }),
      b({ sql: '\\set since \'2026-12-01\'', result: { text: [] } }),
      b({ sql: '\\! ls', status: 'refused', result: { tone: 'warning', text: [[["Not run: Jnana's terminal runs SQL only; it never starts programs.", '']]] } }),
      b({ sql: '\\c other_db', status: 'refused', result: { tone: 'warning', text: [[["Not run: this terminal's connection is fixed.", '']], [["To work on another connection, open a terminal on it.", 'm']]] } }),
      b({ sql: '\\e', result: { text: [[['Opened the query in a scratch tab.', 'm']]] } })
    ];
    var f1 = X.frame(t, { w: W2, h: 1320, cap: 'Output settings: \\timing, \\pset format, \\x auto, \\watch', items: col1.concat([K.a.prompt({})]) });
    var f2 = X.frame(t, { w: W2, h: 1320, cap: 'Files and the rest: \\o, \\copy, \\w, \\i, \\echo, \\set, refused \\! and \\c, \\e', items: col2.concat([K.a.prompt({})]), note: 'File links are ink with a dotted underline (they open the file in a tab, a command, not an external URL); refusals are ochre surfaces with ⊘ Refused in the margin. Exact copy is the console\'s own.' });
    return { kicker: 'Every state · client commands', title: 'psql, mysql and SQL*Plus commands', sub: 'A command block has no duration unless it ran SQL; its output is the client\'s, on the same surface. Oracle SET / SHOW / DESCRIBE / SPOOL and MySQL use / source / warnings draw the same way.', w: 1600, h: 1520, frames: [f1, f2] };
  };

  /* ---------- states: blocks ---------- */
  MAKE.blocks = function (t) {
    var K = kits(t);
    var blocks = SC.soloSession();
    var sel = Object.assign({}, blocks[3], { sel: true });
    var it = K.a.block(sel, {});
    it.rows[0].r = [X.btn(t, 'Open in grid', 'xs'), X.btn(t, '⋯', 'xs')];
    var menu = popover(t, 300, 110, 240, [menuRow(t, 'Copy statement'), menuRow(t, 'Copy result', '›', true), menuRow(t, 'Copy both'), sep(t), menuRow(t, 'Rename query…'), menuRow(t, 'Open in grid'), menuRow(t, 'Show as', '›'), menuRow(t, 'Show result history')]);
    var sub = popover(t, 544, 146, 170, [menuRow(t, '✓  Text'), menuRow(t, '    TSV'), menuRow(t, '    CSV'), menuRow(t, '    Markdown')]);
    var f1 = X.frame(t, { w: W2, h: 620, cap: '⌘↑ selects a block; ⌘C or ⋯ opens its menu', items: [K.a.block(blocks[2], { first: true }), it, K.a.prompt({})], ov: [menu, sub] });
    var csv = K.a.block({ by: 'you', sql: blocks[3].sql, at: '09:17:20', ms: '41 ms', status: 'ok', result: { text: ['status,count', 'shipped,88140', 'paid,61207', 'pending,31055'], foot: 'Shown as CSV · Show as ▾' } }, { first: true });
    var sum = K.a.block({ by: 'you', sql: 'select status, total, placed_at from orders;', at: '09:18:00', ms: '0.9 s', status: 'ok', result: { table: { cols: ['column', 'distinct', 'nulls', 'top values'], rows: [['status', '5', '0', 'shipped 44%, paid 31%, pending 15%'], ['total', '18204', '0', '129.00, 64.50, 19.99'], ['placed_at', '200412', '0', '']] }, foot: 'Shown as Summary · 200,412 rows · Show as ▾', plain: true } });
    var ren = K.a.block({ by: 'you', sql: Q1(), at: '09:18:30', ms: '2 ms', status: 'ok', result: { table: { cols: ['count'], rows: [['41']] }, foot: '(1 row)' } }, {});
    ren.rows.unshift(X.row([S('Queued refunds', c(t.fg, 'display: inline-block; width: 300px; padding: 2px 8px; border: 1px solid ' + t.primary + '; border-radius: 6px; font: 400 12px/18px ' + t.sans + ';')), X.btn(t, 'Let Jnana name it', 'ghost')], [], 'padding-bottom: 4px;'));
    var f2 = X.frame(t, { w: W2, h: 620, cap: 'Show as CSV, Summary; renaming a query', items: [csv, sum, ren, K.a.prompt({})] });
    var f3 = X.frame(t, { w: W2, h: 240, cap: '⌘L: cleared, the prompt at the top', items: [K.a.prompt({})], note: 'Clearing keeps the welcome lines out; an open transaction\'s Commit bar stays above the prompt.' });
    var f4 = X.frame(t, { w: W2, h: 240, cap: 'Welcome lines (first open)', items: [K.a.welcome(), K.a.prompt({})] });
    return { kicker: 'Every state · blocks', title: 'Navigate, select, copy, reshape, rename, clear', sub: 'The selected block takes a neutral wash (theme.muted) and its bar (Open in grid, ⋯) at the top right; copying the result is its own ⎘ ▾; the menus are the kit\'s PopupMenu.', w: 1600, h: 1160, frames: [f1, f2, f3, f4] };
  };
  function Q1() { return "select count(*) from refunds where state = 'queued';"; }

  /* ---------- states: transactions ---------- */
  MAKE.txn = function (t) {
    var K = kits(t);
    var b = function (o, first) { return K.a.block(Object.assign({ by: 'you', at: '16:01:00', ms: '1 ms', status: 'ok' }, o), { first: first }); };
    var bar = function (o) {
      return K.a.card({ tone: o.tone || 'warning', max: 700, head: [S('⚠  ', c(o.tone === 'danger' ? t.red : t.ochre)), S(o.title, c(t.fg, 'font-weight: 500;'))],
        lines: [[S(o.note, c(t.mutedFg, 'font-size: 12px;'))]].concat(o.wait ? [[X.mark(t, 'RaviBot', 14), S(o.wait, c(t.fg, 'font-size: 12px;'))]] : []), buttons: o.buttons });
    };
    /* 13 Dec (the user's call): no Commit bar and no buttons for your own transaction; the prompt margin's txn tag says it is open and
       the counts go under it. */
    var txnPrompt = function (o, count) { var p = K.a.prompt(o); p.m.push(K.a.mline([X.S(count, X.c(o.failed ? t.red : t.mutedFg))])); return p; };
    var tx = function (it, o) { it.tx = o; return it; };
    var f1items = [tx(b({ sql: 'begin;', result: { text: [[['BEGIN', 'm']]] } }, true), { state: 'open', w: 'r', start: true }), tx(b({ sql: "update orders set status = 'on_hold' where id = 77210;", result: { text: [[['UPDATE 1', 'm']]] } }), { state: 'open', w: 'w' }), txnPrompt({ txn: 'txn 1' }, '1 write · 1 row')];
    var f1 = X.frame(t, { w: W2, h: 520, cap: 'Your open transaction: the header, and the prompt margin’s txn tag with its counts (no bar, no buttons)', top: [K.a.header({ txn: 'In transaction · 1 write · open 40 s' })], items: f1items });
    var f2items = [K.a.block({ by: 'agent', agent: 'RaviBot', title: 'Hold order 77210', sql: "UPDATE orders SET status = 'on_hold' WHERE id = 77210;", at: '16:02:10', ms: '2 ms', status: 'ok', ran: true, result: { text: [[['UPDATE 1', 'm']]] } }, { agents: true, first: true }), K.a.prompt({ prod: true })];
    f2items[0].tx = { state: 'saved', w: 'w', start: true, end: true };
    var f2 = X.frame(t, { w: W2, h: 520, cap: 'The agent\'s write: committed when you allowed it, no Commit bar (Production)', top: [K.a.header({ prod: true, agentMode: true })], items: f2items });
    var f3items = [tx(b({ sql: "insert into refunds (order_id, amount) values (88102, 'x');", status: 'err', result: { tone: 'danger', text: [[['ERROR:', 'r'], ['  invalid input syntax for type numeric: "x"']]] } }, true), { state: 'fail', w: 'w', start: true }), txnPrompt({ txn: 'aborted', failed: true }, '0 rows · can’t commit')];
    var f3 = X.frame(t, { w: W2, h: 420, cap: 'Aborted transaction', top: [K.a.header({ txn: 'Transaction aborted', txnColor: t.red })], items: f3items });
    var f4items = [b({ sql: 'delete from tmp_audit;', status: 'wait', result: null, after: bar({ title: 'Jnana asks before running this.', note: 'Run anyway sends it as typed; Esc leaves it. (A DELETE without WHERE on shop-dev.)', buttons: [X.btn(t, 'Cancel'), X.btn(t, 'Run anyway', 'warning')] }) }, true),
      /* 13 Dec (the user's call): one write, then Jnana's own rollback (the connection closed, or Auto-rollback's limit) joins the write's
         block, as your COMMIT or ROLLBACK does (P12–P14): the ROLLBACK is its muted last line with why and when, the block in the rollback colour. */
      (function () {
        var rose = t.dark ? '#E79BB8' : '#A1366A';
        var it = b({ sql: "update orders set status = 'paid' where id = 90211;\nROLLBACK;", added: [1], addedNote: 'rolled back by Jnana · the connection closed · 16:20:00', status: 'none', result: { text: [[['UPDATE 1', 'm']], [['ROLLBACK', 'm']]] } });
        it.tx = { state: 'back', w: 'w', start: true, end: true };
        it.m.push(K.a.mline([S('↺', c(rose, 'display: inline-block; width: 16.75px; font-weight: 600;')), S('Rolled back', c(rose, 'font-weight: 500;'))]));
        it.bs += 'opacity: 0.6;';
        return it;
      })(), K.a.prompt({})];
    var f4 = X.frame(t, { w: W2, h: 420, cap: 'Run anyway; one write rolled back by Jnana when the connection closed, as one block', items: f4items });
    return { kicker: 'Every state · transactions', title: 'Open, commit, abort, ask, roll back', sub: 'No Commit bar for your own transaction (13 Dec): the prompt margin\'s txn tag says it is open, with its counts under it, and you end it by typing COMMIT; or ROLLBACK;. The transaction shows twice, each quiet: the header\'s "In transaction" and the prompt margin. The bar is only for an agent waiting on your transaction.', w: 1600, h: 1180, frames: [f1, f2, f3, f4] };
  };

  /* ---------- states: errors and connection ---------- */
  MAKE.errors = function (t) {
    var K = kits(t);
    var b = function (o, first, ctx) { return K.a.block(Object.assign({ by: 'you', at: '13:00:00', ms: '1 ms' }, o), Object.assign({ first: first }, ctx || {})); };
    var f1 = X.frame(t, { w: W2, h: 480, cap: 'Errors: yours and the agent\'s', items: [
      b({ sql: 'select id, totl from orders;', status: 'err', result: { tone: 'danger', text: [[['ERROR:', 'r'], ['  column "totl" does not exist']], [['LINE 1: ', 'm'], ['select id, totl from orders;']], [['                   ^', 'r']], [['HINT:', 'm'], ['  Perhaps you meant to reference the column "orders.total".']]] } }, true, { agents: true }),
      b({ by: 'agent', agent: 'RaviBot', run: 'c14', step: 6, title: 'Check 3', reason: 'refunds match orders', sql: 'select 3 as n', status: 'notrun', ms: '', prose: [["No terminator: the last statement didn't run and nothing was kept; add ; at the end.", 'err']] }, false, { agents: true }),
      b({ sql: 'select * from orders o, order_items i;', status: 'cancel', ms: '8.1 s', result: { text: [[['Cancelled after 8.1 s. Nothing was kept.', 'm']]], dashed: true } }, false, { agents: true }),
      K.a.prompt({ last: ['×', '1 ms'] })] });
    var f2 = X.frame(t, { w: W2, h: 480, cap: 'Running: the spinner in the margin, how to stop it under the query', top: [K.a.strip({ sub: false, stop: true, chip: '' })], items: [
      b({ sql: "select * from orders o join order_items i on i.order_id = o.id\nwhere o.placed_at > now() - interval '2 years';", status: 'run', ms: '36.3 s', running: true }, true),
      K.a.prompt({ placeholder: ' Type the next statement; it runs after this one' })] });
    var off = function (lead, extra) { return K.a.prompt({ lead: lead, placeholder: false, below: extra }); };
    /* The margin's state line as built (board CS2, offline.rs render_offline_lead): the shared mark, then the word in its tone. */
    var st = function (kind, word) {
      var col = kind === 'ochre' ? t.ochre : kind === 'spin' ? t.ochre : t.red;
      var mark = kind === 'x' ? S('×', c(t.red, 'font-weight: 600; margin-right: 6px;'))
        : kind === 'spin' ? (function () { var s = X.spinner(t, t.ochre); s.s += 'margin-right: 6px;'; return s; })()
        : S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; background: ' + col + '; margin-right: 6px;');
      return [mark, S(word, c(col, 'font-weight: 500;'))];
    };
    /* The header with the shared mark (view.rs render_header, StatusMark): × for a failure, the spinner while it opens again. */
    var hx = function (o, kind) { var r = K.a.header(Object.assign({ host: 'localhost:5432', pid: ' ' }, o)); if (kind) r.l[0] = st(kind, '')[0]; return r; };
    var redWelcome = function (first, rest) { var w = K.a.welcome({ first: 'PostgreSQL on localhost:5432 · database shop as postgres', second: first }); w.rows[1].l[0].s = c(t.red, 'white-space: pre-wrap; overflow-wrap: anywhere;'); failRest(w, rest); return w; };
    /* The failure's later lines, muted, right under its first (render_empty: failure_lines before the help line). */
    function failRest(w, rest) { (rest || []).forEach(function (x, i) { w.rows.splice(2 + i, 0, X.row([S(x, c(t.mutedFg, 'white-space: pre-wrap; overflow-wrap: anywhere;'))], [], K.f.prose + 'white-space: normal;')); }); }
    var f3 = X.frame(t, { w: W2, h: 380, cap: 'Not connected: password refused (as built, 18 Dec 2026)', top: [hx({ status: 'Password refused', statusColor: t.red }, 'x')], items: [
      redWelcome('Couldn’t open its connection: Rejected for user postgres.', ['FATAL 28P01: password authentication failed for user "postgres"']),
      off([st('x', 'Password refused'), [X.btn(t, 'Enter password…', 'xs', 'margin-left: 0;')], [X.btn(t, 'Retry', 'xs', 'margin-left: 0;')]],[X.row([S('Not run: not connected (password refused). Enter password… or Retry, then ↵ runs it.', c(t.ochre))], [], K.f.prose + 'white-space: normal;')])] });
    var f4 = X.frame(t, { w: W2, h: 380, cap: 'Reconnecting (strip) and Production waiting for Connect', top: [K.a.header({ status: 'Waiting for Connect', statusColor: t.mutedFg, dot: t.mutedFg, ring: true, pid: '', connect: true, prod: true }), X.row([X.spinner(t), S('Reconnecting… 2 of 3 · RaviBot', c(t.fg))], [X.btn(t, 'Stop', 'outline', 'height: 22px;')], 'display: flex; align-items: center;', '', 'height: 32px; align-items: center; padding: 0 12px 0 16px; background: ' + t.chrome + '; border-bottom: 1px solid ' + t.border + ';' + K.f.chrome)], items: [
      K.a.welcome({ second: 'Its own connection opens when you choose Connect. Production: nothing runs until then.' }), off([S('Waiting for Connect', c(t.mutedFg))])] });
    /* Running (the user's call, phases 18 and 20): the one animated state. ER5 the same block running, then each way it ends;
       ER6 the motion, its three neighbours, Reduce motion, the clock, a long run and what is announced. */
    var TIMEC = t.dark ? '#8FB0D6' : '#3E6795';
    var ICW = 'display: inline-block; width: 16.75px; text-align: left; font-weight: 600;';
    var ends = function (item, ch, col, word, bar, small) {
      item.m.push(K.a.mline([S(ch, c(col, ICW + (small ? 'font-size: 10px;' : ''))), S(word, c(col === t.ochre && word === 'In transaction' ? t.mutedFg : col, 'font-weight: 500;'))]));
      /* The transaction line: an Uncommitted write opens a span that stays open (no end cap). */
      if (bar) item.tx = { state: 'open', w: 'w' };
      return item;
    };
    var hold = "update orders set status = 'on_hold'\nwhere placed_at < now() - interval '3 days';";
    var hb = function (o, first) { return b(Object.assign({ sql: hold, at: '13:20:04' }, o), first); };
    var lab = function (text) { return para(K, t, text, { color: t.mutedFg, font: 'font: 500 11px/16px ' + t.sans + '; letter-spacing: 0.06em; text-transform: uppercase;', pad: '12px 16px 2px', rule: true }); };
    var f5 = X.frame(t, { w: W2, h: 820, tabRunning: true, tabTitle: 'shop-dev · Terminal', cap: 'Running, then how it ends: the spinner turns while it runs and becomes the end state the frame it stops', top: [K.a.header({})], items: [
      lab('Running · 3.2 s, the clock ticking'),
      hb({ status: 'run', ms: '3.2 s', running: true }, true),
      K.a.prompt({ running: '3.2 s', placeholder: ' Type the next statement; it runs after this one' }),
      lab('Ends in your transaction · Uncommitted'),
      ends(hb({ status: 'ok', ms: '3.4 s', result: { text: [[['UPDATE 41', 'm']]] } }), '○', t.ochre, 'Uncommitted', t.ochre, true),
      lab('Ends with Autocommit on · Autocommitted'),
      (function () { var it = hb({ status: 'ok', ms: '3.4 s', result: { text: [[['UPDATE 41', 'm']]] } }); it.m.push(K.a.mline(X.ticks(t, 'auto', { word: true }))); it.tx = { state: 'saved', w: 'w', start: true, end: true }; return it; })(),
      lab('A COMMIT runs, then ends · Committed'),
      (function () { var it = b({ sql: 'commit;', at: '13:20:30', status: 'ok', ms: '12 ms', result: { text: [[['COMMIT', 'm']]] } }); it.m.push(K.a.mline(X.ticks(t, 'saved', { word: true }))); it.tx = { state: 'saved', w: 'r', cont: true, end: true }; return it; })(),
      lab('Ends in an error · Failed'),
      (function () { var it = hb({ status: 'err', ms: '3.4 s', result: { tone: 'danger', text: [[['ERROR:', 'r'], ['  canceling statement due to lock timeout', '']]] } }); it.tx = { state: 'fail', w: 'w', start: true, end: true }; return it; })()
    ], note: 'While it runs: the tab’s mark is the spinner, the margin says ◌ 3.2 s in steel blue (no state word yet: it has none), the prompt line’s end says running 3.2 s, and past 1 s one quiet line under the query says how to stop it. A running write has no bar yet: it has changed nothing until it ends. When it ends, in the same frame: the spinner becomes ◷ and the clock freezes as the run time, the end state’s icon and word appear under it, a write gets its bar, the tab gets its mark back.' });

    var sp = function (rot, still) { var x = X.spinner(t, TIMEC, { still: still !== false, rot: rot }); x.s += 'margin-right: 10px;'; return x; };
    var cell = function (spans, word) { return spans.concat([S(word, c(t.mutedFg, 'margin-right: 22px;'))]); };
    var specRows = sheetRows(K, t, [
      ['The motion', [sp(0), sp(90), sp(180), sp(270), S('one turn per 800 ms, ease-in-out, for as long as it runs', c(t.mutedFg))]],
      ['Live', [(function () { var x = X.spinner(t, TIMEC); x.s += 'margin-right: 8px;'; return x; })(), S('3.2 s', c(TIMEC, 'margin-right: 18px;')), S('this one turns (the canvas animates it)', c(t.mutedFg))]],
      ['Running', cell([(function () { var x = X.spinner(t, TIMEC); x.s += 'margin-right: 8px;'; return x; })()], 'a moving arc, steel blue')],
      ['Waiting for you', cell([(function () { var x = X.pause(t); x.s += 'margin-right: 8px;'; return x; })()], 'two still bars, ochre (was a ring)')],
      ['Uncommitted', cell([S('○', c(t.ochre, 'font-size: 10px; font-weight: 600; margin-right: 8px;'))], 'a still ring, ochre (unchanged)')],
      ['Commit ticks', [].concat(X.ticks(t, 'auto', { word: true }), [S('', 'display: inline-block; width: 22px;')], X.ticks(t, 'saved', { word: true }))],
      ['Word or icon', 'The terminal margin shows the pair and its word, always, like every status there (the user’s call). The Agent panel shows the pair alone and reveals the word on hover or focus, since a run there repeats it row after row.'],
      ['Reduce motion', [sp(0, true), S('3.2 s', c(TIMEC, 'margin-right: 12px;')), S('the arc holds still; the ticking time says it is live', c(t.mutedFg))]],
      ['The clock', 'Ticks every 100 ms: 0.4 s, 3.2 s, one decimal to 60 s, then 1 min 04 s. Tabular figures, so it never jitters. At the end it freezes and becomes the run time, ◷ 3.4 s.'],
      ['Long runs', 'Past 1 s: the line “Still running · ⌃C or Esc cancels” under the query, and Stop statement on an agent’s strip. Nothing else grows; no progress bar (Jnana can’t know the end).'],
      ['Where it shows', 'The block’s margin, the prompt line’s end, the terminal tab’s mark, the status bar’s terminal item, the agent strip (Running code · step 11) and the Agent panel’s row and run head. One spinner, the same speed everywhere.'],
      ['Read aloud', '“Running” when it starts and “Committed · 3.4 s” (or its end state) when it ends: once each, never per tick. The label while it runs is “Running · 3.2 s” for whoever asks.']
    ]);
    var bar = X.row([S('postgres@shop · pg 16', c(t.mutedFg, 'margin-right: 16px;')), (function () { var x = X.spinner(t, TIMEC); x.s += 'margin-right: 6px;'; return x; })(), S('Terminal 2 · running 3.2 s', c(t.fg))], [S('UTF-8', c(t.mutedFg))], 'display: flex; align-items: center;', '', 'height: 26px; align-items: center; padding: 0 12px; border-top: 1px solid ' + t.border + '; background: ' + t.chrome + ';' + K.f.meta);
    var f6 = X.sheet(t, { w: W2, h: 900, noTab: true, cap: 'Running: one motion, kept apart from Waiting and Uncommitted', items: specRows.concat([lab('The status bar while it runs'), { s: 'padding: 6px 16px 16px;', ms: 'display: none;', m: [], bs: 'flex: 1; min-width: 0; border: 1px solid ' + t.border + '; border-radius: 6px; overflow: hidden;', rows: [bar] }]) });

    /* As built, 18 Dec 2026 (commits 635d085 terminal, 4ebc5c3 db): a lost session, a run that waited 25 s to connect, and two
       outcomes Jnana can't know. Texts are the code's own (offline.rs SESSION_LOST and not_run_note, tab.rs run_session, db user.rs). */
    var AB = ' (as built, 18 Dec 2026)';
    var WRAP = 'white-space: pre-wrap; overflow-wrap: anywhere;';
    var redLine = function (x) { return [S(x, c(t.red, WRAP))]; };
    var prior = b({ sql: 'select count(*) from orders;', at: '13:40:02', ms: '14 ms', status: 'ok', result: { table: { cols: ['count'], rows: [['200412']] }, foot: '(1 row)' } }, false);
    var lostWelcome = K.a.welcome({ second: 'Session lost: the server ended this terminal’s session, or the network dropped. Nothing runs on it; Reconnect opens a new one.' });
    lostWelcome.rows[1].l[0].s = c(t.red);
    var f7 = X.frame(t, { w: W2, h: 470, align: 'end', cap: 'Session lost: never “Connected”; the prompt is not live, and what you type is not run' + AB, top: [K.a.header({ status: 'Session lost', statusColor: t.red, dot: t.red, host: 'localhost:5432', pid: ' ' })], items: [
      lostWelcome, prior,
      off([st('red', 'Session lost'), [X.btn(t, 'Reconnect', 'xs', 'margin-left: 0;')]], [X.row([S('Not run: the session to shop-dev was lost. Reconnect, then ↵ runs it.', c(t.ochre))], [], K.f.prose + 'white-space: normal;')])],
      note: 'Once the session’s link is found lost (noticed within ~1 s when the server closes the session; about 30 s for a dropped network; “Session lost · N min ago” counts from the real loss), the header reads Session lost in the danger tone, its dot red, and the opening line says why in red. Nothing is sent on the lost session and nothing retries by itself: the prompt margin says Session lost with Reconnect (which, like an agent’s reconnect, opens a new session), and ↵ leaves the statement in the prompt with the ochre note under it.' });
    var f8 = X.frame(t, { w: W2, h: 330, align: 'end', cap: 'A run that waited to connect ends at 25 s: Refused, nothing sent' + AB, top: [K.a.header({ status: 'Not answering', statusColor: t.ochre, dot: t.ochre, host: 'localhost:5432', pid: ' ' })], items: [
      b({ by: 'agent', agent: 'RaviBot', title: 'Orders by status', reason: 'Check order volume on shop-dev', sql: 'SELECT status, count(*) FROM orders GROUP BY status;', at: '13:42:10', status: 'refused', ms: '', result: { tone: 'warning', text: [[S('Not run · not connected: couldn’t connect to shop-dev within 25 s (no answer from the server). Nothing was sent.', c(t.fg, WRAP))]] } }, true, { agents: true }),
      off([st('ochre', 'Not answering'), [X.btn(t, 'Retry', 'xs', 'margin-left: 0;')]])],
      note: 'The run waits for the terminal’s connection to open, and the 25 s clock no longer restarts on each check: at 25 s the block ends with ⊘ Refused and one line saying how long it waited, why (“(it was still connecting)” or “(no answer from the server)”) and that nothing was sent. When the connection’s own connect ends first, the line gives its error instead (ER13). The agent is told the same. Retry at the prompt opens the connection; ↵ then runs it.' });
    var f9 = X.frame(t, { w: W2, h: 470, align: 'end', cap: 'Outcome unknown: the link went mid-run, or Esc couldn’t reach the server' + AB, items: [
      b({ sql: "update orders set status = 'on_hold'\nwhere placed_at < now() - interval '3 days';", at: '13:50:04', ms: '31.2 s', status: 'err', result: { tone: 'danger', text: [redLine('The connection to shop-dev was lost while the statement ran: it may or may not have run.'), redLine('error communicating with database: Operation timed out (os error 60)')] } }, true),
      b({ sql: 'select * from orders o, order_items i;', at: '13:52:40', ms: '9.4 s', status: 'err', result: { tone: 'danger', text: [redLine('Stopped waiting: the cancel could not reach shop-dev, so the connection was closed. The statement may or may not have run; check before you run it again.')] } }),
      off([st('red', 'Session lost'), [X.btn(t, 'Reconnect', 'xs', 'margin-left: 0;')]])],
      note: 'A statement whose link dies while it runs ends as outcome unknown, never as success: the first line says it may or may not have run, the driver’s error under it (here a sample). Esc whose cancel can’t reach the server stops waiting within 3 s, closes the connection and says the same. Both draw as an error (× Failed in the margin, danger surface, as built); the agent is told the outcome is unknown. The session is then Lost: Session lost (red dot) with Reconnect, never Can’t connect with Retry. With the connection’s reconnect set to Automatic (the default off Production) the header first shows Reconnecting… with the ochre spinner; if that fails, it is Session lost with Reconnect, as drawn.' });
    /* Approved 18 Dec 2026 (phase 21b canvas, board CS: one connection state, told the same everywhere): the terminal's part. The
       prompt margin says the state itself with the shared action, never a bare red “Not connected” with Try again. */
    var f10 = X.frame(t, { w: W2, h: 470, align: 'end', cap: 'Approved 18 Dec 2026 (CS): the header and the prompt margin use the shared words, the same as the switcher and the status bar', top: [K.a.header({ status: 'Session lost', statusColor: t.red, dot: t.red, host: 'localhost:5432', pid: ' ' })], items: [
      (function () { var w = K.a.welcome({ second: 'Session lost: the server ended this terminal’s session, or the network dropped. Nothing runs on it; Reconnect opens a new one.' }); w.rows[1].l[0].s = c(t.red); return w; })(), prior,
      off([[S('Session lost', c(t.red, 'font-weight: 500;'))], [X.btn(t, 'Reconnect', 'xs', 'margin-left: 0;')]], [X.row([S('Not run: the session to shop-dev was lost. Reconnect, then ↵ runs it.', c(t.ochre))], [], K.f.prose + 'white-space: normal;')])],
      note: 'ER7 with the shared words: the prompt margin says Session lost (red) with Reconnect, the same words and button as the switcher (“Connected · this terminal: Session lost”) and the status bar. The other states, the same way: Not answering (ochre) + Retry; Password refused (red ×) + Enter password… and Retry; Couldn’t open: why (red ×) + Retry; while the connection reconnects, the header says Reconnecting… with the ochre spinner, never Connected. The header keeps “own connection” next to its pid.' });

    /* As built, 18 Dec 2026 (QA Run 12, fix/agent-truth): ↵ while not connected, a new attempt, one deadline, Esc while it opens.
       Texts are the code's own (offline.rs not_run_note, failure_lines, open_error_lines, stopped_text; tab.rs run_session). */
    var R12 = ' (as built, 18 Dec 2026, QA Run 12)';
    var openFirst = 'PostgreSQL on localhost:5432 · database shop as postgres';
    var naWelcome = (function () { var w = K.a.welcome({ first: openFirst, second: 'Couldn’t open its connection: error connecting to server: Connection refused (os error 61)' }); w.rows[1].l[0].s = c(t.ochre, WRAP); failRest(w, ['Start the server, then Retry.']); return w; })();
    var f11 = X.frame(t, { w: W2, h: 360, align: 'end', cap: '↵ while not connected: the statement stays, and a line says why (never a silent new line)' + R12, top: [hx({ status: 'Not answering', statusColor: t.ochre, dot: t.ochre })], items: [
      naWelcome,
      K.a.prompt({ lead: [st('ochre', 'Not answering'), [X.btn(t, 'Retry', 'xs', 'margin-left: 0;')]], text: 'select 1', below: [X.row([S('Not run: not connected (shop-dev isn’t answering). Retry, then ↵ runs it.', c(t.ochre))], [], K.f.prose + 'white-space: normal;')] })],
      note: 'The not-connected check comes before the statement’s completeness, so ↵ on “select 1” (no semicolon) says why instead of adding a new line. Client commands such as \\q still work. Password refused: “Not run: not connected (password refused). Enter password… or Retry, then ↵ runs it.”; any other failure: “Not run: not connected. Retry, then ↵ runs it.”' });
    var f12 = X.frame(t, { w: W2, h: 360, align: 'end', cap: 'After Retry (or Reconnect): the old failure goes, and ↵ runs; its block waits as running' + R12, top: [hx({ status: 'Reconnecting…', statusColor: t.fg }, 'spin')], items: [
      K.a.welcome({ first: openFirst, second: 'Opening its own connection…' }),
      b({ sql: 'select 1;', at: '13:58:20', status: 'run', ms: '3.2 s', running: true }, false),
      K.a.prompt({ lead: [st('spin', 'Reconnecting…')], placeholder: ' Opening…' })],
      note: 'A new attempt clears the last failure from the opening lines (if it fails again, its own failure shows). While it opens, ↵ runs as on a terminal still opening: the block waits as running for the connection, then runs; if the connection never comes it ends ⊘ Refused, “Nothing was sent” (ER8, ER13).' });
    var f13 = X.frame(t, { w: W2, h: 330, align: 'end', cap: 'One deadline: while the connection itself connects, the waiting run ends with the connection’s own result' + R12, top: [hx({ status: 'Not answering', statusColor: t.ochre, dot: t.ochre })], items: [
      b({ sql: 'select count(*) from orders;', at: '14:02:11', status: 'refused', ms: '', result: { tone: 'warning', text: [[S('Not run · not connected: couldn’t connect to shop-dev: error connecting to server: Connection refused (os error 61). Nothing was sent.', c(t.fg, WRAP))]] } }, true),
      off([st('ochre', 'Not answering'), [X.btn(t, 'Retry', 'xs', 'margin-left: 0;')]])],
      note: 'When the connection’s own connect fails or runs out of time, a run waiting on it ends at once with that error’s first line, not at a second clock of its own. “within 25 s (it was still connecting)” and “(no answer from the server)” remain only for a run whose wait outlasts the connection’s (ER8).' });
    /* The agent strip after your Esc on its opening terminal (as built, QA Run 12e): muted, the hollow ring, as the not-connected strip. */
    var escStrip = X.row([S('', 'display: inline-block; flex: none; width: 7px; height: 7px; box-sizing: border-box; border-radius: 50%; border: 1.5px solid ' + t.mutedFg + '; margin-right: 8px;'), S('RaviBot · its open was stopped. You pressed Esc before shop-dev connected; Retry opens it again.', c(t.mutedFg, 'white-space: nowrap; overflow: hidden; text-overflow: ellipsis;'))], [], 'display: flex; align-items: center; min-width: 0; overflow: hidden;', '', 'height: 32px; align-items: center; padding: 0 12px 0 16px; background: ' + t.chrome + '; border-bottom: 1px solid ' + t.border + ';' + K.f.chrome);
    var f14 = X.frame(t, { w: W2, h: 392, align: 'end', cap: 'Esc while it opens: stopped at once, then Not connected with Retry (not a failure); an agent’s strip says the same' + R12, top: [hx({ status: 'Not connected', statusColor: t.mutedFg, dot: t.mutedFg, ring: true }), escStrip], items: [
      K.a.welcome({ first: openFirst, second: 'Stopped: you pressed Esc before shop-dev connected. Nothing was sent; Retry opens it again.' }),
      off([[S('', 'display: inline-block; flex: none; width: 7px; height: 7px; box-sizing: border-box; border-radius: 50%; border: 1.5px solid ' + t.mutedFg + '; margin-right: 6px;'), S('Not connected', c(t.mutedFg, 'font-weight: 500;'))], [X.btn(t, 'Retry', 'xs', 'margin-left: 0;')]])],
      note: 'Esc with nothing running and the connection opening stops the open: the connect it started is cancelled, a session that opens late is closed, and an agent’s open_terminal waiting on it hears the same at once. An agent’s reconnect is stopped as its Stop does. Your Esc is not a failure (the same rule as completed_with_cancels): the header and the margin say Not connected in the muted tone with the muted ring, the opening line is muted, and the action is Retry, because an open was tried (Connect is only for a connection never tried). On an agent’s opening terminal its strip reads, muted with the hollow ring as the not-connected strip: “RaviBot · its open was stopped. You pressed Esc before shop-dev connected; Retry opens it again.” After Retry the usual strip copy returns.' });

    return { kicker: 'Every state · errors and connection', title: 'What failed, what didn\'t run, and what is still running', sub: 'Server errors stay mono on a danger-tinted surface (the caret must line up); Jnana\'s own sentences are Inter 13. Not run and Cancelled are ⊘ in the margin, never ✓. Running is the one moving state: the steel-blue spinner turns while a statement runs and becomes its end state the frame it stops (ER5, ER6). As built 18 Dec 2026: Session lost, the 25 s connect limit, and outcome unknown (ER7–ER9). Approved 18 Dec 2026 (phase 21b board CS): the terminal’s part of one connection state (ER10); the margins of ER3 and ER7–ER9 now use those words, as built. As built 18 Dec 2026 (QA Run 12): ↵ while not connected, a new attempt, one deadline, Esc while it opens (ER11–ER14).', w: 1600, h: 1240, frames: [f1, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12, f13, f14] };
  };

  /* ---------- states: the agent ---------- */
  MAKE.agent = function (t) {
    var K = kits(t);
    var strips = X.frame(t, { w: W2, h: 250, noTab: true, cap: 'The strip, every state (32 px, on the chrome, no tint)', top: [
      K.a.strip({ sub: true }), K.a.strip({ sub: false, run: 'run', steps: 'step 11', stopRun: true }), K.a.strip({ sub: false, run: 'wait', code: 'code run c14', stopRun: true }), K.a.strip({ sub: false, run: 'done', codeId: 'c17' }),
      K.a.strip({ sub: false, chip: '', allow: ['Edits without asking', 'Deletes without asking'], access: 'Ask before writes', stop: true }), K.a.strip({ gone: true }), K.a.strip({ sub: false, chip: '', access: 'Read only', agent: 'Claude Code' })], items: [] });
    var hdr = X.frame(t, { w: W2, h: 250, noTab: true, cap: 'Agent mode off and on (header)', top: [K.a.header({ agentMode: false }), K.a.header({ agentMode: true })], items: [para(K, t, 'Off: no agent can use this terminal; no strip. On: the switch fills with the agent blue, the one non-agent blue left in the tab is the kit\'s focus ring.', { color: t.mutedFg, pad: '16px 20px' })] });
    var note = K.a.block({ by: 'agent', agent: 'RaviBot', title: 'Oldest queued refunds', reason: 'You asked which refunds wait longest', sql: "SELECT id, order_id, amount, now() - created_at AS waiting\nFROM refunds WHERE state = 'queued' ORDER BY created_at LIMIT 5;", at: '15:40:20', ms: '6 ms', status: 'ok',
      result: { table: { cols: ['id', 'order_id', 'amount', 'waiting'], rows: [['3301', '88102', '129.00', '9 days 02:14:10'], ['3307', '88140', '64.50', '8 days 21:03:44'], ['3312', '88177', '412.00', '8 days 04:51:02'], ['3318', '90211', '18.99', '7 days 23:40:19']] }, foot: '(4 rows)', mark: [0, 1, 2] },
      after: [X.row([X.mark(t, 'RaviBot', 16), S('RaviBot  ', c(t.fg, 'font-weight: 600;')), S('The first three are past due and already shipped; I\'d hold them before the refunds go out.', c(t.fg))], [], K.f.prose + 'white-space: normal; margin-top: 8px; padding: 6px 10px; border-radius: 6px; background: ' + t.tone.agent.faint + ';')] }, { agents: true, first: true });
    var answers = K.a.plain([K.a.mline([S('15:41:02', c(t.mutedFg))])], [X.row([S('✓ ', c(t.green)), S('Allowed: Hold the three late orders', c(t.fg)), S('    ', ''), S('⊘ ', c(t.mutedFg)), S("Didn't run: Delete tmp_audit", c(t.mutedFg, 'text-decoration: line-through;'))], [], K.f.meta + 'padding: 2px 0;')]);
    var f3 = X.frame(t, { w: W2, h: 520, cap: 'annotate: a note under the result, highlighted rows; your answers', items: [note, answers, K.a.prompt({})] });
    var lineFrame = X.frame(t, { w: W2, h: 520, align: 'end', cap: 'The agent\'s next input; ask_to_run fills your prompt', items: [
      K.a.block(SC.mixedSession()[0], { agents: true, first: true }),
      agentLine(K, t, { text: "SELECT count(*) FROM refunds WHERE state = 'queued';", from: 'You, 09:12' }),
      cardItem(K, t, K.a.card({ tone: 'agent', head: [S('For you to run  ', c(t.fg)), S('Refunds by reason', c(t.fg, 'font-weight: 500;'))], lines: [[S('See which reasons drive the queue', c(t.mutedFg))], [S('RaviBot put it in your prompt below, name and all. Edit either; ↑ brings back what you had typed.', c(t.mutedFg, 'font-size: 12px;'))]], buttons: [X.btn(t, "Don't run"), X.btn(t, 'Run ↵', 'primary')] }), [K.a.mline([X.mark(t, 'RaviBot', 14), S('RaviBot', c(t.fg, 'font-weight: 500;'))]), K.a.waitLine()]),
      K.a.prompt({ text: '-- Refunds by reason\nSELECT reason, count(*) FROM refunds GROUP BY reason ORDER BY 2 DESC;', waiting: true })] });
    return { kicker: 'Every state · the agent', title: 'Present, named, never shouting', sub: 'The agent\'s blue lives on its mark, its ❯ and its note. Its line and its ask sit above your prompt; your prompt keeps its own ❯ in ink.', w: 1600, h: 1260, frames: [strips, hdr, f3, lineFrame] };
  };

  /* ---------- states: writes and approvals ---------- */
  MAKE.writes = function (t) {
    var K = kits(t);
    /* A write committed on Allow (the agent's Autocommit) is a one-write committed transaction: the ochre line, dot to dot. */
    var solo1 = function (it) { it.m.push(K.a.mline(X.ticks(t, 'auto', { word: true }))); it.tx = { state: 'saved', w: 'w', start: true, end: true }; return it; };
    var A = 'RaviBot';
    var sql = "UPDATE orders SET status = 'on_hold' WHERE id IN (88102, 88140, 88177);";
    var ml = [K.a.mline([X.mark(t, A, 14), S(A, c(t.fg, 'font-weight: 500;'))]), K.a.waitLine()];
    var dryCard = K.a.card({ tone: 'muted', dashed: true, tags: [X.tag(t, 'Dry run', t.mutedFg, true)], head: [S('Try this write?  ', c(t.fg)), S('Hold the three late orders', c(t.fg, 'font-weight: 500;'))], headRight: [S('RaviBot asks before it writes on shop-dev', c(t.mutedFg, 'font-size: 12px; font-weight: 400;'))],
      fields: [['Why', 'Check what holding them would change'], ['Statement', sql, 'mono']], lines: [[S('Jnana runs it inside a transaction and rolls it back. Nothing changes in shop-dev.', c(t.mutedFg))]], foot: [S('RaviBot waits for your answer. Esc is Don\'t run.', c(t.mutedFg))], buttons: [X.btn(t, "Don't run"), X.btn(t, "Always allow RaviBot's dry runs"), X.btn(t, 'Dry run', 'primary')] });
    var realCard = K.a.card({ tone: 'warning', tags: [X.tag(t, 'Real run', t.ochre, false, true)], head: [S('Run this write?  ', c(t.fg)), S('Hold the three late orders', c(t.fg, 'font-weight: 500;'))], headRight: [S('RaviBot asks before it writes on shop-dev', c(t.mutedFg, 'font-size: 12px; font-weight: 400;'))],
      fields: [['Why', 'They are past due; holding stops shipping labels.'], ['Statement', sql, 'mono'], ['Dry run', [S('Would update 3 rows in orders: 88102, 88140, 88177.  ', c(t.fg)), S('Rolled back; nothing changed.', c(t.mutedFg)), X.btn(t, 'Hide the rows', 'ghost', 'height: 20px;')]], ['', [S('  id   │ status  → on_hold', c(t.fg, K.f.res))]], ['', [S(' 88102 │ shipped → on_hold', c(t.fg, K.f.res))]], ['Runs as', 'postgres on shop-dev, in its own transaction']],
      foot: [S('RaviBot waits for your answer. Esc is Don\'t run.', c(t.mutedFg))], buttons: [X.btn(t, 'Step 12'), X.btn(t, "Don't run"), X.btn(t, "Always allow RaviBot's edits"), X.btn(t, 'Allow', 'primary')] });
    var f1 = X.frame(t, { w: W2, h: 760, align: 'end', cap: 'The ask: the statement on the agent\'s line, one card under it; Allow runs it, the agent’s Autocommit or its own COMMIT commits it', top: [K.a.strip({ sub: false, run: 'wait', code: 'code run c14', stopRun: true })], items: [agentLine(K, t, { text: sql, label: 'c14 · step 12' }), cardItem(K, t, permitCard(K, t, 'edit'), ml), K.a.prompt({})] });
    var prodCard = K.a.card({ tone: 'danger', tags: [X.tag(t, 'Real run', t.red, false, true)], head: [S('Run and commit on Production?  ', c(t.fg)), S('Close stale carts', c(t.fg, 'font-weight: 500;'))], headRight: [S('RaviBot asks before it writes on shop-prod', c(t.mutedFg, 'font-size: 12px; font-weight: 400;'))],
      fields: [['Why', 'Carts idle for 90 days are closed weekly'], ['Check', 'The statement has no WHERE clause on carts.'], ['Statement', "DELETE FROM carts;", 'mono'], ['Runs as', 'app on shop-prod, RaviBot\'s session (Autocommit, its choice)'], ['Commits', 'With Autocommit, as it runs; otherwise when RaviBot sends COMMIT. No Commit bar.'], ['Type', [S('shop-pro', c(t.fg, 'display: inline-block; width: 220px; padding: 2px 8px; border: 1px solid ' + t.primary + '; border-radius: 6px;')), S('|', c(t.fg))]]],
      foot: [S("Production asks every time, so Always allow is off here. Esc is Don't run.", c(t.mutedFg))], buttons: [X.btn(t, "Don't run"), X.btn(t, 'Always allow', 'disabled'), X.btn(t, 'Run and commit', 'disabled')] });
    var f2 = X.frame(t, { w: W2, h: 760, cap: 'Production: the typed name enables Allow (still disabled here)', top: [K.a.header({ prod: true, agentMode: true, host: 'db.prod:5432' })], items: [agentLine(K, t, { text: 'DELETE FROM carts;', label: 'c15 · step 1' }), cardItem(K, t, permitCard(K, t, 'prod'), ml), K.a.prompt({ prod: true })] });
    var f3 = X.frame(t, { w: W2, h: 520, cap: 'Outcomes: ran after your OK, always allowed, read only, dry run block', items: [
      solo1(K.a.block({ by: 'agent', agent: A, title: 'Hold the three late orders', ran: true, sql: sql, at: '15:43:01', ms: '3 ms', status: 'ok', result: { text: [[['UPDATE 3', 'm']]] } }, { agents: true, first: true })),
      solo1(K.a.block({ by: 'agent', agent: A, title: 'Mark refunds sent', always: true, reason: 'Edits without asking · since 16:58', sql: "UPDATE refunds SET state = 'sent' WHERE id = 3301;", at: '17:01:12', ms: '2 ms', status: 'ok', result: { text: [[['UPDATE 1', 'm']]] } }, { agents: true })),
      K.a.block({ by: 'agent', agent: 'Claude Code', title: 'Clean temp tables', sql: 'DROP TABLE tmp_audit;', at: '17:02:00', status: 'refused', result: { tone: 'warning', text: [[['Not run: Claude Code is read only on shop-dev.', '']]] } }, { agents: true }),
      K.a.prompt({})] });
    var f4 = X.frame(t, { w: W2, h: 520, cap: 'A dry run block: Jnana\'s lines marked, rolled back', items: SC.mixedSession().slice(4).map(function (b, i) { return K.a.block(b, { agents: true, first: i === 0 }); }).concat([K.a.prompt({})]) });
    return { kicker: 'Every state · writes and approvals', title: 'Allow, Don\'t allow, typed name, Always allow', sub: 'Updated to the Permissions proposal: one card per kind (who, what kind, where), coloured by kind. Allow runs the write; committing is the agent’s, as it is yours: Autocommit (its choice), or its own COMMIT, never a Commit bar. Production keeps the typed name and has no Always allow.', w: 1600, h: 1560, frames: [f1, f2, f3, f4] };
  };

  /* ---------- the transaction line: before / after (13 Dec, the user's call) ---------- */
  MAKE.txline = function (t) {
    var K = kits(t), A = 'RaviBot';
    var rose = t.dark ? '#E79BB8' : '#A1366A';
    var ICW = 'display: inline-block; width: 16.75px; text-align: left; font-weight: 600;';
    var ml = function (spans) { return K.a.mline(spans); };
    var MK = {
      open: function () { return ml([S('○', c(t.ochre, ICW + 'font-size: 10px;')), S('Uncommitted', c(t.ochre, 'font-weight: 500;'))]); },
      inTx: function () { return ml([S('○', c(t.ochre, ICW + 'font-size: 10px;')), S('In transaction', c(t.mutedFg, 'font-weight: 500;'))]); },
      saved: function () { return ml(X.ticks(t, 'saved', { word: true })); },
      auto: function () { return ml(X.ticks(t, 'auto', { word: true })); },
      back: function () { return ml([S('↺', c(rose, ICW)), S('Rolled back', c(rose, 'font-weight: 500;'))]); },
      doomed: function () { return ml([S('×', c(t.red, ICW)), S('Can’t commit', c(t.red, 'font-weight: 500;'))]); }
    };
    var first = true;
    /* One block. o: sql, res, mark, tx { state, w, start, end, cont }, by, ms, at, err */
    var blk = function (o) {
      var it = K.a.block(Object.assign({ by: o.by || 'you', agent: A, at: o.at || '16:01:00', ms: o.ms || '1 ms', status: o.err ? 'err' : 'ok',
        result: o.err ? { tone: 'danger', text: [[['ERROR:', 'r'], ['  ' + o.err, '']]] } : o.table ? { table: o.table, foot: '(1 row)' } : { text: [[[o.res, 'm']]] } }, o.title ? { title: o.title } : {}, { sql: o.sql }), { agents: true, first: first });
      first = false;
      if (o.mark) it.m.push(MK[o.mark]());
      if (o.fade) it.bs += 'opacity: 0.6;';
      it.tx = o.tx;
      return it;
    };
    /* The six cases. Each returns fresh items (a frame owns its items). */
    var CASES = [
      ['One write, committed (Autocommit)', 300, function () { return [
        blk({ sql: "update orders set status = 'on_hold' where id = 88102;", res: 'UPDATE 1', at: '16:12:10', mark: 'auto', tx: { state: 'saved', w: 'w', start: true, end: true } }),
        K.a.prompt({})]; }],
      ['BEGIN, write, read, write, COMMIT', 640, function () { return [
        blk({ sql: 'begin;', res: 'BEGIN', at: '16:01:00', tx: { state: 'saved', w: 'r', start: true } }),
        blk({ sql: "update orders set status = 'on_hold' where id in (88102, 88140);", res: 'UPDATE 2', at: '16:01:20', mark: 'saved', tx: { state: 'saved', w: 'w' } }),
        blk({ sql: 'select count(*) from orders where status = \'on_hold\';', table: { cols: ['count'], rows: [['2']] }, at: '16:02:05', ms: '2 ms', tx: { state: 'saved', w: 'r' } }),
        blk({ sql: 'delete from refunds where order_id = 88140;', res: 'DELETE 1', at: '16:03:40', mark: 'saved', tx: { state: 'saved', w: 'w' } }),
        blk({ sql: 'commit;', res: 'COMMIT', at: '16:05:00', mark: 'saved', tx: { state: 'saved', w: 'r', end: true } }),
        K.a.prompt({})]; }],
      ['Rolled back', 520, function () { return [
        blk({ sql: 'begin;', res: 'BEGIN', at: '16:01:00', fade: true, tx: { state: 'back', w: 'r', start: true } }),
        blk({ sql: "update orders set status = 'on_hold' where id in (88102, 88140);", res: 'UPDATE 2', at: '16:01:20', mark: 'back', fade: true, tx: { state: 'back', w: 'w' } }),
        blk({ sql: 'rollback;', res: 'ROLLBACK', at: '16:10:00', mark: 'back', fade: true, tx: { state: 'back', w: 'r', end: true } }),
        K.a.prompt({})]; }],
      ['Can’t commit (PostgreSQL aborted it at an error)', 560, function () { return [
        blk({ sql: 'begin;', res: 'BEGIN', at: '16:30:00', tx: { state: 'fail', w: 'r', start: true } }),
        blk({ sql: "update orders set status = 'on_hold' where id = 88102;", res: 'UPDATE 1', at: '16:30:10', mark: 'doomed', tx: { state: 'fail', w: 'w' } }),
        blk({ sql: "insert into refunds (order_id, amount) values (88102, 'x');", err: 'invalid input syntax for type numeric: "x"', at: '16:30:30', tx: { state: 'fail', w: 'w' } }),
        K.a.prompt({ txn: 'txn 1', failed: true })]; }],
      ['Open: the line runs on into the prompt (txn 1)', 520, function () { return [
        blk({ sql: 'begin;', res: 'BEGIN', at: '16:01:00', tx: { state: 'open', w: 'r', start: true } }),
        blk({ sql: "update orders set status = 'on_hold' where id in (88102, 88140);", res: 'UPDATE 2', at: '16:01:20', mark: 'open', tx: { state: 'open', w: 'w' } }),
        (function () { var it = blk({ sql: 'select count(*) from orders where status = \'on_hold\';', table: { cols: ['count'], rows: [['2']] }, at: '16:02:05', ms: '2 ms', tx: { state: 'open', w: 'r' } }); it.m.push(MK.inTx()); return it; })(),
        K.a.prompt({ txn: 'txn 1' })]; }],
      ['Two in a row: yours, then the agent’s', 700, function () { return [
        blk({ sql: 'begin;', res: 'BEGIN', at: '16:20:00', tx: { state: 'saved', w: 'r', start: true, id: 'a' } }),
        blk({ sql: "update customers set tier = 'gold' where id = 4410;", res: 'UPDATE 1', at: '16:20:10', mark: 'saved', tx: { state: 'saved', w: 'w', id: 'a' } }),
        blk({ sql: 'commit;', res: 'COMMIT', at: '16:20:30', mark: 'saved', tx: { state: 'saved', w: 'r', end: true, id: 'a' } }),
        blk({ by: 'agent', sql: 'BEGIN;', res: 'BEGIN', at: '16:21:00', tx: { state: 'saved', w: 'r', start: true, id: 'b' } }),
        blk({ by: 'agent', title: 'Note the late payment', sql: "UPDATE orders SET note = 'paid late' WHERE id = 90211;", res: 'UPDATE 1', at: '16:21:02', mark: 'saved', tx: { state: 'saved', w: 'w', id: 'b' } }),
        blk({ by: 'agent', sql: 'COMMIT;', res: 'COMMIT', at: '16:21:04', mark: 'saved', tx: { state: 'saved', w: 'r', end: true, id: 'b' } }),
        K.a.prompt({})]; }]
    ];
    /* Before: as built in phase 19 and drawn on this canvas until now: every block of the transaction carries the same 3 px bar in its
       tone, broken by each hairline; committed and autocommitted stay ochre; nothing marks where it starts or ends. */
    var OLD = { open: t.ochre, saved: t.ochre, back: rose, fail: t.red };
    var before = function (items) { items.forEach(function (it) { if (it.tx) { it.s += 'box-shadow: inset 3px 0 0 ' + OLD[it.tx.state] + ';'; delete it.tx; } }); return items; };
    var frames = [];
    CASES.forEach(function (cs, i) {
      first = true; var bi = before(cs[2]());
      first = true; var ai = cs[2]();
      frames.push(X.frame(t, { w: W2, h: cs[1], align: 'end', cap: 'Before · ' + cs[0], top: [K.a.header({ agentMode: true })], items: bi }));
      frames.push(X.frame(t, { w: W2, h: cs[1], align: 'end', cap: 'After · ' + cs[0], top: [K.a.header({ agentMode: true })], items: ai }));
    });
    /* The rules, and what each block's label reads. */
    var rules = X.sheet(t, { w: W2, h: 760, noTab: true, cap: 'The rules', items: [heading(K, t, 'One line, two jobs: where the transaction runs, and how it stands')].concat(sheetRows(K, t, [
      ['Span', 'Unbroken from the block that opened it (BEGIN, or its first write) to the block that ended it (COMMIT, ROLLBACK, Jnana’s rollback), reads and cards between included. The hairline between blocks is drawn under it.'],
      ['Weight', '3 px on writes, 1.5 px (same colour, centred on the write’s) on BEGIN, reads, the COMMIT or ROLLBACK. Writes stand out inside the span without a second colour.'],
      ['Ends', 'Dot, line, dot (the user’s call): a 6 px dot on the first block, level with its margin’s first line, and one 16 px above the last block’s foot; the line runs between them. Two transactions in a row: one ends in a dot, the next starts with its own, a 31 px gap between.'],
      ['Open', 'Ochre, and its dot is a hollow ring (the user’s call): not settled yet; the line stops at the ring. No end dot: it runs on into the prompt’s margin (txn 1) and fades out there. A span that starts above the window has no start dot.'],
      ['Ochre = wrote', 'A write’s stretch is ochre whenever it changed data: open or committed, allowed on a card, always allowed, typed by you, autocommitted or ended by COMMIT (the user’s call). Open and done differ only by the dots: a hollow ring while open, solid once committed; the margin’s ✓✓ says saved.'],
      ['Thin stretches', 'BEGIN, reads, the COMMIT or ROLLBACK: 1.5 px in the span’s colour at 55 %. The same hue, so the span reads as one yellow bracket; lighter, so the writes inside it still stand out. A write that commits by itself is its own span: dot, short ochre line, dot.'],
      ['Overrides', 'Red when it can’t commit or a write failed (it changed nothing). Rose at 70 % once rolled back, the blocks at 60 %: nothing was written, so it is never ochre.'],
      ['Waiting', 'Ochre on the line no longer means “waits on you”: Waiting for you is only the two still ochre bars in the margin (and the prompt line’s end), never a line or a ring. The open ring matches ○ Uncommitted, a state word, not a wait. The header’s In transaction stays as it is.'],
      ['Whose', 'No ownership on the line: one connection holds one transaction, so yours and an agent’s never interleave. The mark in the first block’s margin says who began it; the colour stays the state.']
    ])) });
    var a11y = X.sheet(t, { w: W2, h: 760, noTab: true, cap: 'What each block reads aloud, and the Agent panel', items: [heading(K, t, 'Accessible label: appended to the block’s label')].concat(sheetRows(K, t, [
      ['BEGIN', '“Starts transaction 1”'],
      ['A write', '“Write 2 of 3 in transaction 1, uncommitted” (committed, rolled back, can’t commit)'],
      ['A read', '“Read in transaction 1, open”'],
      ['COMMIT', '“Ends transaction 1, committed, 3 writes”'],
      ['Autocommit', '“Write, autocommitted” (no transaction number: it is its own)'],
      ['The prompt', '“Transaction 1 open, 2 writes, 3 rows”']
    ])).concat([heading(K, t, 'Agent panel (phase 20)')]).concat(sheetRows(K, t, [
      ['Same rule', 'Steps of one transaction get one continuous line inside the run’s indent (20 px in), 3 px on write steps and 1.5 px on the rest, a dot on its first and last step, in the same colours. A one-write step: dot, short ochre line, dot. Drawn on phase 20, ST23.']
    ])) });
    frames.push(rules, a11y);
    return { kicker: 'Every state · the transaction line', title: 'One left line: the transaction’s span and its state', sub: 'Before: a 3 px bar on every block in the transaction’s tone, broken at each block, no start or end, no way to tell open from committed. After: one unbroken line from the block that opens the transaction to the one that ends it, full weight on writes and thin on everything else, a dot at each end (dot, line, dot): a hollow ring while open, solid once committed, ochre wherever it wrote, running on into the prompt while open.', w: 1600, frames: frames };
  };

  /* ---------- states: code runs ---------- */
  MAKE.coderun = function (t) {
    var K = kits(t), A = 'RaviBot';
    var s = function (n, o, first) { return K.a.block(Object.assign({ by: 'agent', agent: A, run: 'c4', step: n, at: '15:12:' + (10 + n), ms: '3 ms', status: 'ok' }, o), { agents: true, first: first }); };
    var f1 = X.frame(t, { w: W2, h: 640, align: 'end', cap: 'A code run: one statement per step', top: [K.a.strip({ sub: false, run: 'run', steps: 'step 6', stopRun: true })], items: [
      s(4, { title: 'Late orders', sql: "SELECT count(*) FROM orders WHERE status = 'paid' AND placed_at < now() - interval '5 days';", result: { table: { cols: ['count'], rows: [['3']] }, foot: '(1 row)' } }, true),
      s(5, { title: 'Their ids', sql: "SELECT id FROM orders WHERE status = 'paid' AND placed_at < now() - interval '5 days';", result: { table: { cols: ['id'], rows: [['88102'], ['88140'], ['88177']] }, foot: '(3 rows)' } }),
      { saved: true }, s(6, { title: 'Refund totals', sql: 'SELECT sum(amount) FROM refunds WHERE order_id IN (88102, 88140, 88177);', status: 'run', ms: '1.2 s', running: true }), K.a.prompt({})].map(function (x) { return x.saved ? savedA(K, t, { agent: A, run: 'c4', step: 5, text: "Saved code 'late_orders' for reuse", at: '15:12:16' }, false) : x; }) });
    var f2 = X.frame(t, { w: W2, h: 640, align: 'end', cap: 'Stopped by you: the running step cancelled, the rest not run', top: [K.a.strip({ sub: false, chip: 'Code run c4 stopped by you · 15:14:05' })], items: [
      s(7, { title: 'Hold them', sql: "UPDATE orders SET status = 'on_hold' WHERE id IN (88102, 88140, 88177);", status: 'cancel', ms: '', result: { text: [[['Cancelled. · code run stopped', 'm']]], dashed: true } }, true),
      s(8, { title: 'Notify support', sql: "INSERT INTO notes (order_id, body) VALUES (88102, 'held');", status: 'notrun', ms: '', result: { text: [[['Not run. The agent\'s code run ended · stopped by you at 15:14:05', 'm']]], dashed: true } }),
      K.a.prompt({})] });
    var del = X.frame(t, { w: W2, h: 360, cap: 'For reference: the delete card in a file tab, in the same card language', tabTitle: 'tmp2.sql', tabIcon: '▤', items: [cardItem(K, t, K.a.card({ tone: 'danger', head: [S('OpsBot wants to delete tmp2.sql', c(t.fg))], lines: [[S('It moves to the Trash; you can put it back from there.', c(t.mutedFg))], [S('Why: ', c(t.mutedFg)), S('A scratch file from yesterday\'s check, no longer used.', c(t.fg))]], buttons: [X.btn(t, "Don't delete"), X.btn(t, 'Delete', 'danger')] }), [K.a.mline([X.mark(t, 'OpsBot', 14), S('OpsBot', c(t.fg, 'font-weight: 500;'))])])] });
    var wait = X.frame(t, { w: W2, h: 360, align: 'end', cap: 'Waiting for your OK inside a code run', top: [K.a.strip({ sub: false, run: 'wait', code: 'code run c4', stopRun: true })], items: [agentLine(K, t, { text: "UPDATE orders SET status = 'on_hold' WHERE id IN (88102, 88140, 88177);", title: 'Hold them', label: 'c4 · step 7' }),
      cardItem(K, t, permitCard(K, t, 'edit'), [K.a.mline([X.mark(t, A, 14), S(A, c(t.fg, 'font-weight: 500;'))])]), K.a.prompt({})] });
    return { kicker: 'Every state · code runs', title: 'Steps, saved code, waiting, stopped', sub: 'The agent\'s name in the margin is the step\'s button (ShowStep); the step number lives in the Activity list. The strip keeps Running code, Waiting for your OK, completed and stopped, with Stop code run.', w: 1600, h: 1260, frames: [f1, f2, wait, del] };
  };

  /* ---------- proposal: one permission prompt (Allow runs and commits) ---------- */
  /* The one permission card (proposal): who, what kind, where; coloured by kind. Shared by every board. */
  function permitCard(K, t, k, o) {
    o = o || {};
    var J = window.JN, A = o.agent || 'RaviBot';
    var ink = t.dark ? '#17191E' : '#FFFFFF';
    /* One colour per kind: the card's hairline, its tag and its Allow button. */
    var KIND = {
      edit: { col: t.ochre, tag: 'Edit', ask: 'wants to edit rows in', always: 'Always allow edits' },
      del: { col: t.red, tag: 'Delete', ask: 'wants to delete rows in', always: 'Always allow deletes' },
      schema: { col: t.dark ? '#BFA5F2' : '#6A44B5', tag: 'Schema change', ask: 'wants to change the schema of', always: 'Always allow schema changes' },
      code: { col: t.dark ? '#67C6CF' : '#0F7680', tag: 'Code block', ask: 'wants to run a code block on', always: null, foot: 'Code blocks ask every time.' },
      prod: { col: t.red, tag: 'Production', ask: 'wants to delete rows in', always: null, prod: true }
    };
    if (o.kinds) return KIND;
    {
      var d = KIND[k], conn = o.conn || (d.prod ? 'shop-prod' : 'shop-dev');
      /* o.held: your transaction is open in this tab. One connection holds one transaction, so the agent's write can't run in its own: it waits. */
      var allow = d.prod || o.held ? X.btn(t, 'Allow', 'disabled') : X.btn(t, 'Allow', 'primary', 'background: ' + d.col + '; color: ' + ink + ';');
      /* 13 Dec (the user's call): Deny · Always allow · Allow; the kind is the card's title and colour. */
      var buttons = [X.btn(t, 'Deny', 'outline', 'color: ' + t.red + '; border-color: ' + J.alpha(t.red, 0.6) + ';')].concat(d.always && !o.held ? [X.btn(t, 'Always allow')] : []).concat([allow]);
      /* Live QA (13 Dec): no automatic dry run, ever; the held card turns Allow on once your transaction ends. */
      if (o.held) d = Object.assign({}, d, { foot: 'Waits for your transaction: Commit or Roll back, then Allow.' });
      var lines = d.prod ? [[S('Type ', c(t.mutedFg)), S('shop-prod', c(t.fg, 'font-weight: 500;')), S(' to allow  ', c(t.mutedFg)), S('shop-pro', c(t.fg, 'display: inline-block; width: 200px; padding: 0 8px; border: 1px solid ' + t.primary + '; border-radius: 6px;' + K.f.res)), S('|', c(t.fg))]] : [];
      var rows = K.a.card({ tone: 'warning', max: 640, tags: [X.tag(t, d.tag, d.col, false, true)], head: [S(A + ' ', c(t.fg, 'font-weight: 500;')), S(d.ask + ' ', c(t.fg)), S(conn, c(t.fg, 'font-weight: 500;'))],
        lines: lines, foot: [S(d.foot || (d.prod ? 'Production asks every time.' : 'Allow runs it. It commits with Autocommit, or when the agent sends COMMIT.'), c(t.mutedFg))], buttons: buttons });
      var from = J.alpha(t.ochre, 0.5), to = J.alpha(d.col, 0.5);
      rows.forEach(function (r) { r.s = r.s.split(from).join(to); });
      return rows;
    }
  }

  MAKE.allow = function (t) {
    var K = kits(t), J = window.JN, A = 'RaviBot';
    /* 13 Dec (the user's call): every prompt on this board ends with the Autocommit checkbox (built: terminal prompt, off Production).
       Unticked inside your transaction (Confirm commits on, the Commit bar is yours), ticked elsewhere; o.auto sets it. */
    var basePrompt = K.a.prompt;
    K.a = Object.assign({}, K.a, { prompt: function (o) {
      o = Object.assign({}, o || {});
      if (!o.right && !o.prod) {
        var on = o.auto != null ? o.auto : !o.txn;
        var box = X.S(on ? '✓' : '', 'display: inline-flex; align-items: center; justify-content: center; width: 13px; height: 13px; box-sizing: border-box; border: 1px solid ' + (on ? t.fg : t.mutedFg) + '; border-radius: 3px; background: ' + (on ? t.fg : 'transparent') + '; color: ' + (t.dark ? '#17191E' : '#FFFFFF') + '; font: 700 9px/1 ' + t.sans + '; vertical-align: -2px; margin-right: 6px;');
        o.right = [X.S('', 'display: inline-block; width: 16px;'), box, X.S('Autocommit', X.c(t.fg, 'font: 400 12px/20px ' + t.sans + ';'))];
      }
      /* 13 Dec (the user's call): no Commit bar and no buttons for your own transaction. The prompt's margin already says one is open
         (the txn tag); its counts go under the tag. You end it by typing COMMIT; or ROLLBACK;. The bar shows only while an agent waits. */
      var p = basePrompt(o);
      if (o.txn) p.m.push(K.a.mline([X.S(o.failed ? (o.txnCount || '1 write') + ' · can’t commit' : (o.txnCount || '2 writes · 3 rows'), X.c(o.failed ? t.red : t.mutedFg))]));
      return p;
    } });
    function permit(k, o) { return permitCard(K, t, k, o); }
    var KIND = permitCard(K, t, null, { kinds: true });
    /* A write keeps its ochre bar at the margin's edge for good: it says "this changed data". Only the margin state changes:
       Uncommitted (open transaction), Committed (by a COMMIT), Autocommitted (committed by itself: outside a transaction, or an agent's write on Allow), Rolled back (undone; the bar fades, the statement greys). Reads and BEGIN/COMMIT get no bar. */
    /* Rollback's own colour, rose: neither an error (red) nor a kind. The side line takes it too. */
    var slate = t.dark ? '#E79BB8' : '#A1366A';
    /* The margin's icon column: as wide as the read's ✓ and its gap (measured 16.75 px), so every word in the margin starts on one line. */
    var ICONW = 'display: inline-block; width: 16.75px; text-align: left; font-weight: 600;';
    function icon(ch, col, word) { return [S(ch, c(col, ICONW + (ch === '○' ? 'font-size: 10px;' : ''))), S(word, c(col, 'font-weight: 500;'))]; }
    var STATE = {
      open: { col: t.ochre, mark: icon('○', t.ochre, 'Uncommitted') },
      /* Committed and Autocommitted: the ✓✓ pair plus its word, always, like every margin status (the user's call, 13 Dec). */
      saved: { col: t.ochre, mark: X.ticks(t, 'saved', { word: true }) },
      auto: { col: t.ochre, mark: X.ticks(t, 'auto', { word: true }) },
      back: { col: slate, mark: icon('↺', slate, 'Rolled back') },
      /* A write that failed changed nothing: its side line turns red, and its × Failed line (from the run) is its state. */
      fail: { col: t.red, mark: null }
    };
    /* The transaction line (13 Dec, the user's call): blocks are only tagged here (it.tx); X.frame draws one continuous line per
       transaction, 3 px on writes and 1.5 px on the rest, capped where it starts and ends (term.js txnPass). A write's state maps to
       its transaction's: Autocommitted is a committed one-write transaction, so it is its own span. */
    var TXS = { open: 'open', saved: 'saved', auto: 'saved', back: 'back', fail: 'fail' };
    var qtext = function (item) { return (item.rows || []).map(function (r) { return (r.l || []).map(function (x) { return x.t; }).join(''); }).join('\n'); };
    var tag = function (item, state, w) {
      var q = qtext(item);
      item.tx = { state: TXS[state], w: w };
      if (/\bbegin;/i.test(q)) item.tx.start = true;
      if (/\b(commit|rollback);/i.test(q)) item.tx.end = true;
      if (state === 'auto') { item.tx.start = true; item.tx.end = true; }
      return item;
    };
    var inTxn = function (item, state, write, when) {
      /* A read inside an open transaction sees its uncommitted writes: it says so, and the line runs through it, thin. */
      if (!write) {
        if (state === 'open') { item.m.push(K.a.mline([S('○', c(t.ochre, ICONW + 'font-size: 10px;')), S('In transaction', c(t.mutedFg, 'font-weight: 500;'))])); tag(item, 'open', 'r'); }
        /* A read outside a transaction is its own transaction, committed when it ends: Autocommitted, like a write, but no bar. */
        if (state === 'auto') item.m.push(K.a.mline(STATE.auto.mark));
        return item;
      }
      tag(item, state, 'w');
      /* The state word goes above a Waiting for you line, so the block reads Uncommitted, then that you are waited on. */
      var wi = item.m.findIndex(function (x) { return x && x.wait; });
      if (STATE[state].mark) { if (wi >= 0) item.m.splice(wi, 0, K.a.mline(STATE[state].mark)); else item.m.push(K.a.mline(STATE[state].mark)); }
      if (state === 'back') item.bs += 'opacity: 0.6;';
      return item;
    };
    /* Live QA (13 Dec, the user's call): the side line spans the whole transaction, from its BEGIN to the COMMIT or ROLLBACK that ends it,
       reads inside included, in the transaction's state colour. Only writes carry the margin's state word. */
    /* 13 Dec (the user: P11 looked inconsistent): a rolled-back transaction fades whole, BEGIN, reads and its ROLLBACK too, as the one-block
       view does (P13); undone data must not look live. */
    /* The transaction began above the window (its first write is scrolled away): no start cap. */
    var cont = function (it) { it.tx.cont = true; return it; };
    /* A statement outside a transaction is its own one-block span. */
    var solo = function (it) { it.tx.start = true; it.tx.end = true; return it; };
    var span = function (item, state) { if (!item.tx) tag(item, state, 'r'); if (state === 'back') item.bs += 'opacity: 0.6;'; return item; };
    /* The statement that ends a transaction says how it ended, as the app's margin does (✓ Committed, ↺ Rolled back). */
    var ends = function (item, state) { span(item, state); item.tx.end = true; if (STATE[state].mark) item.m.push(K.a.mline(STATE[state].mark)); return item; };
    /* After a failed statement, PostgreSQL refuses everything but ROLLBACK: the transaction's writes can't be committed. */
    var doomed = icon('×', t.red, 'Can’t commit');
    /* A statement that didn't run: its query is struck through, in the muted ink. */
    var struck = function (item, sql) {
      var lines = sql.split('\n').map(function (x) { return x.trim(); });
      item.rows.forEach(function (r) {
        var txt = r.l.map(function (s) { return s.t; }).join('').replace(/^❯ /, '').trim();
        if (txt && lines.indexOf(txt) >= 0) r.l.forEach(function (s, i) { if (i === 0 && /^❯/.test(s.t)) return; s.s += 'text-decoration: line-through; text-decoration-color: ' + t.mutedFg + '; opacity: 0.7;'; });
      });
      return item;
    };
    var declined = [['Not run · you chose Deny', 'r']];
    var waitM = function (label) { return [K.a.mline([X.mark(t, A, 14), S(A, c(t.fg, 'font-weight: 500;'))]), K.a.mline([S(label || 'c45 · step 1', c(t.mutedFg))]), K.a.waitLine()]; };
    var kindM = function (k) { return [K.a.mline([swatch(KIND[k].col), S(KIND[k].tag, c(t.fg, 'font-weight: 500;'))])]; };

    var f1 = X.sheet(t, { w: W2, h: 600, noTab: true, cap: 'The prompt, one per kind: same words, same place, its own colour', items: /* 13 Dec (the user's comment): the Production card is gone; Production asks as its kind does. */ ['edit', 'del', 'schema', 'code'].map(function (k) { return cardItem(K, t, permit(k), kindM(k)); }) });

    var sql = "UPDATE orders SET status = 'on_hold'\nWHERE id IN (88102, 88140, 88177);";
    var line = agentLine(K, t, { text: sql, title: 'Hold late orders', label: 'c45 · step 1' });
    var f2 = X.frame(t, { w: W2, h: 600, align: 'end', cap: 'In the terminal: the statement is on the agent’s line, the card only asks', top: [K.a.strip({ sub: false, run: 'wait', code: 'code run c45', stopRun: true })], items: [
      inTxn(K.a.block({ by: 'agent', agent: A, run: 'c45', step: 0, title: 'Late orders', sql: "SELECT id FROM orders WHERE status = 'paid' AND placed_at < now() - interval '5 days';", at: '15:12:10', ms: '3 ms', status: 'ok', result: { table: { cols: ['id'], rows: [['88102'], ['88140'], ['88177']] }, foot: '(3 rows)' } }, { agents: true, first: true }), 'auto'),
      line, cardItem(K, t, permit('edit'), []), K.a.prompt({})] });

    var f3 = X.frame(t, { w: W2, h: 660, cap: 'After the answer: Allow ran it and, with the agent’s Autocommit, Jnana committed it; no Commit bar for the agent', items: [
      /* The COMMIT that ends an allowed write's own transaction is Jnana's: faint, "-- committed by Jnana". */
      inTxn(K.a.block({ by: 'agent', agent: A, run: 'c45', step: 1, title: 'Hold late orders', sql: sql + '\nCOMMIT;', added: [2], addedNote: 'committed by Jnana · Autocommit · 15:12:31', at: '15:12:31', ms: '3 ms', status: 'ok', result: { text: [[['UPDATE 3', 'm']], [['COMMIT', 'm']]] } }, { agents: true, first: true }), 'auto', true, '15:12'),
      inTxn(K.a.block({ by: 'agent', agent: A, run: 'c46', step: 1, title: 'Mark refunds sent', reason: 'Always allow edits · since 16:58', sql: "UPDATE refunds SET state = 'sent' WHERE id = 3301;\nCOMMIT;", added: [1], addedNote: 'committed by Jnana · Autocommit · 17:01:12', at: '17:01:12', ms: '2 ms', status: 'ok', result: { text: [[['UPDATE 1', 'm']], [['COMMIT', 'm']]] } }, { agents: true }), 'auto', true, '17:01'),
      struck(K.a.block({ by: 'agent', agent: A, run: 'c47', step: 1, title: 'Clear temp audit', sql: 'DELETE FROM tmp_audit WHERE created_at < now() - interval \'30 days\';', at: '17:03:40', status: 'notrun', ms: '', result: { text: [declined], dashed: true } }, { agents: true }), 'DELETE FROM tmp_audit WHERE created_at < now() - interval \'30 days\';'),
      struck(K.a.block({ by: 'agent', agent: A, run: 'c47', step: 2, title: 'Note the cleanup', sql: "INSERT INTO notes (body) VALUES ('tmp_audit cleared');", at: '17:03:41', status: 'notrun', ms: '', result: { text: [[['Not run · the step before it wasn’t allowed', 'm']]], dashed: true } }, { agents: true }), "INSERT INTO notes (body) VALUES ('tmp_audit cleared');"),
      K.a.prompt({})] });

    /* A checkbox in Jnana's neutral ink (blue means the agent). */
    var checkbox = function (on, label) {
      var ink = t.dark ? '#17191E' : '#FFFFFF';
      return S((on ? '✓' : '') + '', 'display: inline-flex; align-items: center; justify-content: center; width: 13px; height: 13px; box-sizing: border-box; border: 1px solid ' + (on ? t.fg : t.mutedFg) + '; border-radius: 3px; background: ' + (on ? t.fg : 'transparent') + '; color: ' + ink + '; font: 700 9px/1 ' + t.sans + '; vertical-align: -2px; margin-right: 6px;') ;
    };
    var checkLabel = function (on, label) { return [checkbox(on), S(label, c(t.fg, 'font: 400 12px/20px ' + t.sans + ';'))]; };
    /* Your transaction: a standing bar, not a question. It follows the last block and never blocks the prompt. */
    /* 13 Dec (the user's call): Roll back counts down to Jnana's automatic rollback (the connection's Auto-rollback, 5 min by default):
       "Roll back · 4:12". In its last minute it fills rose. With Auto-rollback off there is no timer. o.left sets the time; o.last the last minute. */
    var rb = function (o) { return o.left === false ? 'Roll back' : 'Roll back · ' + (o.left || '4:12'); };
    var txnBar = function (o) {
      /* 13 Dec (the user's call): the bar shows only while an agent waits on your transaction; otherwise the status at the prompt is the control. */
      if (!o.waiting) return null;
      /* o.waiting: an agent's write is held by this transaction; the bar says who waits, and for what. */
      var lines = o.lines || [];
      /* o.failed: PostgreSQL aborted the transaction at an error. Only Roll back is left; Commit would roll back anyway. */
      if (o.failed) return K.a.card({ tone: 'danger', max: 640, head: [S('Transaction failed  ', c(t.red, 'font-weight: 500;')), S(o.count, c(t.fg)), S('  ·  can’t be committed', c(t.red))],
        lines: lines, foot: [S('PostgreSQL stopped it at the error. Roll back undoes it, then carry on.', c(t.mutedFg))], buttons: [X.btn(t, rb(o), 'primary', 'background: ' + slate + '; color: ' + (t.dark ? '#17191E' : '#FFFFFF') + '; font-variant-numeric: tabular-nums;')] });
      if (o.waiting) lines = lines.concat([[X.mark(t, A, 14), S(' ' + A + ' is waiting for your Commit or Roll back', c(t.fg, 'font-weight: 500;')), S('  ·  ' + o.waiting, c(t.mutedFg))]]);
      /* 13 Dec (the user's call): "Always allow my commits" is gone. The bar offers Roll back and Commit; o.auto (the rejected proposal A, unused) adds the
         Autocommit checkbox, which turns Confirm commits off for this connection from your next write. Never on Production. */
      return K.a.card({ tone: 'warning', max: 640, head: [S('Open transaction  ', c(t.fg, 'font-weight: 500;')), S(o.count, c(t.fg)), S('  ·  uncommitted', c(t.ochre))],
        lines: lines, foot: [S(o.foot || (o.waiting ? 'Its edit can run once this transaction ends.' : 'Keep running reads and writes; Commit commits them all.'), c(t.mutedFg))], buttons: (o.auto ? checkLabel(false, 'Autocommit').concat([S('', 'display: inline-block; width: 12px;')]) : []).concat([(o.last ? X.btn(t, rb(o), 'primary', 'background: ' + slate + '; color: ' + (t.dark ? '#17191E' : '#FFFFFF') + '; font-variant-numeric: tabular-nums;') : X.btn(t, rb(o), 'outline', 'color: ' + slate + '; border-color: ' + J.alpha(slate, 0.6) + '; font-variant-numeric: tabular-nums;')), X.btn(t, 'Commit', 'warning')]) });
    };
    /* Your statements show their name above the query, where the agent's title goes: Jnana's generated name (-- jnana:) when there is one.
       BEGIN, COMMIT and ROLLBACK are never named. */
    var NAMES = [
      [/^select id, status from orders where id in/, 'Held orders'],
      [/^update orders set status = 'on_hold' where id in/, 'Hold two orders'],
      [/^update orders set status = 'on_hold' where id = 88102/, 'Hold order 88102'],
      [/^delete from refunds/, 'Drop refund for 88140'],
      [/^update customers set tier/, 'Upgrade customer 4410'],
      [/^select tier from customers/, 'Tier of customer 4410'],
      [/^select id, staus/, 'Status of order 88102'],
      [/^insert into refunds/, 'Refund order 88102'],
      [/^select count\(\*\) from refunds/, 'Count refunds']
    ];
    var autoName = function (sql) { var hit = NAMES.filter(function (n) { return n[0].test(sql || ''); })[0]; return hit ? hit[1] : null; };
    var b = function (o, first) { var nm = o.title || autoName(o.sql); return K.a.block(Object.assign({ by: 'you', ms: '1 ms', status: 'ok' }, o, nm ? { title: nm } : {}), { first: first, agents: true }); };
    var f4 = X.frame(t, { w: W2, h: 760, align: 'end', cap: 'Your own transaction: run as many reads and writes as you like, then one Commit', top: [K.a.header({ txn: 'In transaction · 2 writes · open 3 min' })], items: [
      span(b({ at: '16:01:00', sql: 'begin;', result: { text: [[['BEGIN', 'm']]] } }, true), 'open'),
      inTxn(b({ at: '16:01:20', sql: "update orders set status = 'on_hold' where id in (88102, 88140);", result: { text: [[['UPDATE 2', 'm']]] } }), 'open', true),
      span(inTxn(b({ at: '16:02:05', sql: "select id, status from orders where id in (88102, 88140);", ms: '2 ms', result: { table: { cols: ['id', 'status'], rows: [['88102', 'on_hold'], ['88140', 'on_hold']] }, foot: '(2 rows)' } }), 'open'), 'open'),
      inTxn(b({ at: '16:03:40', sql: 'delete from refunds where order_id = 88140;', result: { text: [[['DELETE 1', 'm']]] }, after: txnBar({ count: '2 writes · 3 rows changed' }) }), 'open', true),
      K.a.prompt({ txn: 'txn 1', text: "select count(*) from refunds where order_id = 88140;" })] });

    /* The prompt stays fully live inside your transaction: Tab, ⌘→ and ⌃R work as in phase 13. */
    var g = function (txt) { return S(txt, c(t.lineNo, 'font: 400 14px/22px ' + t.mono + ';')); };
    var strong = function (txt) { return S(txt, c(t.mutedFg, 'font: 400 14px/22px ' + t.mono + ';')); };
    var txnTail = [
      inTxn(b({ at: '16:01:20', sql: "update orders set status = 'on_hold' where id in (88102, 88140);", result: { text: [[['UPDATE 2', 'm']]] } }, true), 'open', true),
      inTxn(b({ at: '16:03:40', sql: 'delete from refunds where order_id = 88140;', result: { text: [[['DELETE 1', 'm']]] }, after: txnBar({ count: '2 writes · 3 rows changed' }) }), 'open', true)];
    /* A popover drawn in the flow, right under the prompt, so it never covers a query. */
    var under = function (pop, left) {
      return { s: 'display: flex; padding: 0 16px 14px ' + left + 'px;', ms: 'display: none;', m: [], bs: pop.s.replace(/position: absolute;/, '').replace(/left: [^;]+;/, '').replace(/(bottom|top): [^;]+;/, ''), rows: pop.rows };
    };
    var tabPrompt = K.a.prompt({ txn: 'txn 1', text: 'select * from refunds where ', ghost: [strong('order_id'), X.key(t, 'Tab'), g(' = 88140'), X.key(t, '⌘→')] });
    var f7 = X.frame(t, { w: W2, h: 680, align: 'end', cap: 'In your transaction: Tab takes the next word, ⌘→ the rest of the History line', top: [K.a.header({ txn: 'In transaction · 2 writes · open 3 min' })],
      items: txnTail.concat([tabPrompt, under(popover(t, 0, 0, 520, suggestList(K, t, { words: [['order_id', 'column · refunds'], ['order_items', 'table']], cont: [['select * from refunds where ', 'order_id = 88140', '16:02']], keys: [['Tab', 'One word'], ['⌘→', 'All of it'], ['↓', 'Choose']] })), 160)]) });
    var search = popover(t, 16, -64, 700, [
      row([S('⌕ ', c(t.mutedFg)), S('on_hold', c(t.fg)), S('', 'display: inline-block; width: 2px; height: 15px; background: ' + t.fg + '; vertical-align: -2px;')], [S('This connection ▾', c(t.mutedFg))], 'font: 400 13px/32px ' + t.sans + ';', 'font: 400 12px/32px ' + t.sans + ';', 'border-bottom: 1px solid ' + t.border + '; padding: 0 12px !important; margin-bottom: 4px;'),
      menuRow(t, 'Held orders', '16:02', true), row(X.sqlSpans("select id, status from orders where status = 'on_hold'", t.syn, 'font: 400 12px/18px ' + t.mono + ';'), [], 'padding: 0 8px 6px;', '', 'margin: 0 4px; background: ' + t.sel + '; border-radius: 0 0 5px 5px; margin-top: -2px;'),
      menuRow(t, 'No name yet', 'Yesterday'), row(X.sqlSpans("update orders set status = 'on_hold' where id = 77210;", t.syn, 'font: 400 12px/18px ' + t.mono + ';'), [], 'padding: 0 8px 6px;', ''),
      row([S('History works the same inside a transaction', c(t.mutedFg))], [X.key(t, '↵'), S('Put in prompt', c(t.mutedFg)), X.key(t, 'Esc'), S('Close', c(t.mutedFg))], 'font: 400 12px/28px ' + t.sans + ';', 'gap: 0; font: 400 12px/28px ' + t.sans + ';', 'border-top: 1px solid ' + t.border + '; margin-top: 4px; padding: 0 12px !important;')
    ]);
    var f8 = X.frame(t, { w: W2, h: 680, align: 'end', cap: 'In your transaction: ⌃R searches History, just above the prompt', top: [K.a.header({ txn: 'In transaction · 2 writes · open 3 min' })], items: txnTail.concat([K.a.prompt({ txn: 'txn 1' }), under(search, 16)]) });

    /* The same transaction as "Your own transaction", after Commit and after Roll back: bars stay on the writes, the margin state changes. */
    var ended = function (state, endSql, endRes, line) {
      return (state === 'saved' ? [inTxn(b({ at: '15:57:40', sql: 'select tier from customers where id = 4410;', ms: '2 ms', result: { table: { cols: ['tier'], rows: [['silver']] }, foot: '(1 row)' } }, true), 'auto'), inTxn(b({ at: '15:58:10', sql: "update customers set tier = 'gold' where id = 4410;", result: { text: [[['UPDATE 1', 'm']]] } }, true), 'auto', true, '15:58')] : []).concat([
        span(b({ at: '16:01:00', sql: 'begin;', result: { text: [[['BEGIN', 'm']]] } }, state !== 'saved'), state),
        inTxn(b({ at: '16:01:20', sql: "update orders set status = 'on_hold' where id in (88102, 88140);", result: { text: [[['UPDATE 2', 'm']]] } }), state, true),
        span(b({ at: '16:02:05', sql: "select id, status from orders where id in (88102, 88140);", ms: '2 ms', result: { table: { cols: ['id', 'status'], rows: [['88102', 'on_hold'], ['88140', 'on_hold']] }, foot: '(2 rows)' } }), state),
        inTxn(b({ at: '16:03:40', sql: 'delete from refunds where order_id = 88140;', result: { text: [[['DELETE 1', 'm']]] } }), state, true),
        // No outcome line under the result: the margin's state says it. The COMMIT or ROLLBACK closes the side line.
        ends(b({ at: state === 'saved' ? '16:05:00' : '16:10:00', sql: endSql, result: { text: [[[endRes, 'm']]] } }), state),
        K.a.prompt({})]);
    };
    var f6 = X.frame(t, { w: W2, h: 1040, align: 'end', cap: 'After Commit: Uncommitted becomes Committed. Outside a transaction, a write says Autocommitted and a read shows only its run time', top: [K.a.header({})],
      items: ended('saved', 'commit;', 'COMMIT', ['● Committed by you · 2 writes, 3 rows · 16:05', 'ok']) });
    var f9 = X.frame(t, { w: W2, h: 1040, align: 'end', cap: 'After Roll back: the line and the state take the rollback colour, the writes grey out', top: [K.a.header({})],
      items: ended('back', 'rollback;', 'ROLLBACK', ['↺ Rolled back by you · 2 writes, 3 rows undone · 16:10', 'm']) });
    /* The summary line takes the rollback colour. */
    f9.items.forEach(function (it) { (it.rows || []).forEach(function (r) { (r.l || []).forEach(function (s) { if (/^↺ Rolled back by you/.test(s.t)) s.s += 'color: ' + slate + '; font-weight: 500;'; }); }); });

    /* 13 Dec (the user's call, proposal): one write, then at once its end, read as one block. When your transaction holds exactly one
       statement, a write (no BEGIN, nothing between), and the very next thing is its end (Commit or Roll back on the bar, or COMMIT; or
       ROLLBACK; typed), the end joins the write's block: one margin (the write's time and run time, then the outcome), the end as the
       block's last query line with its time, and both results. Anything more (BEGIN, a second statement, a read, a failure, an agent's
       write waiting on it) keeps its own blocks, as above. */
    /* 13 Dec (the user's call): an agent commits as you do. Always allow is permission to write; the agent sets its own Autocommit
       (starting from the connection's). Off, its write leaves the transaction open with no Commit bar, and its own COMMIT ends it: the
       same one block, the COMMIT highlighted, "sent by RaviBot". */
    var fJ1 = X.frame(t, { w: W2, h: 600, align: 'end', cap: 'Proposal, Autocommit off: your one write, then COMMIT; typed, reads as one block, the COMMIT its last line with who and when; an agent with Autocommit off commits the same way, sending COMMIT itself (no bar)', top: [K.a.header({})], items: [
      inTxn(b({ at: '16:12:10', sql: "update orders set status = 'on_hold' where id = 88102;\ncommit;", added: [1], addedNote: 'typed by you · 16:12:40', result: { text: [[['UPDATE 1', 'm']], [['COMMIT', 'm']]] } }, true), 'saved', true),
      inTxn(K.a.block({ by: 'agent', agent: 'RaviBot', title: 'Hold order 88140', always: true, reason: 'Edits without asking · since 15:40', sql: "UPDATE orders SET status = 'on_hold' WHERE id = 88140;\nCOMMIT;", added: [1], addedNotes: { 1: 'sent by RaviBot · 16:13:02' }, at: '16:12:58', ms: '2 ms', status: 'ok', result: { text: [[['UPDATE 1', 'm']], [['COMMIT', 'm']]] } }, { agents: true }), 'saved', true),
      K.a.prompt({ auto: false })] });
    /* The same with Autocommit ticked (13 Dec, the user's call: both modes). A write there commits by itself, so only your BEGIN leaves one
       open: BEGIN, the one write and its end join as one block, BEGIN and the end as muted lines around the write. */
    /* 13 Dec (the user's call): the same rule for an agent's own transaction. Its BEGIN, its one write and its own COMMIT (or ROLLBACK)
       join as one agent block, BEGIN and the end muted lines noted "sent by RaviBot"; no Commit bar, as before. */
    var fJ0 = X.frame(t, { w: W2, h: 760, align: 'end', cap: 'Proposal, Autocommit ticked: begin; one write; commit; reads as one block, BEGIN and COMMIT as its first and last lines, each with a comment saying who ran it; the agent’s own transaction too', top: [K.a.header({})], items: [
      inTxn(b({ at: '16:30:02', sql: "begin;\nupdate customers set tier = 'gold' where id = 4410;\ncommit;", added: [0, 2], addedNotes: { 0: 'typed by you · 16:30:02', 2: 'typed by you · 16:30:20' }, result: { text: [[['BEGIN', 'm']], [['UPDATE 1', 'm']], [['COMMIT', 'm']]] } }, true), 'saved', true),
      inTxn(K.a.block({ by: 'agent', agent: 'RaviBot', title: 'Upgrade customer 4410', always: true, reason: 'Edits without asking · since 15:40', sql: "BEGIN;\nUPDATE customers SET tier = 'gold' WHERE id = 4410;\nCOMMIT;", added: [0, 2], addedNotes: { 0: 'sent by RaviBot · 16:31:00', 2: 'sent by RaviBot · 16:31:04' }, at: '16:31:00', ms: '2 ms', status: 'ok', result: { text: [[['BEGIN', 'm']], [['UPDATE 1', 'm']], [['COMMIT', 'm']]] } }, { agents: true }), 'saved', true),
      K.a.prompt({ auto: true })] });
    var fJ2 = X.frame(t, { w: W2, h: 600, align: 'end', cap: 'Proposal: one write, then ROLLBACK; typed, reads as one block in the rollback colour, the write greyed out', top: [K.a.header({})], items: [
      inTxn(b({ at: '16:20:10', sql: "delete from refunds where order_id = 88140;\nrollback;", added: [1], addedNote: 'typed by you · 16:20:31', result: { text: [[['DELETE 1', 'm']], [['ROLLBACK', 'm']]] } }, true), 'back', true),
      K.a.prompt({ auto: false })] });

    /* Failed queries. Outside a transaction: the statement fails alone, nothing changed. A failed write keeps its bar, in red. */
    var err = function (msg) { return { tone: 'danger', text: [[['ERROR:', 'r'], ['  ' + msg]]] }; };
    var fA = X.frame(t, { w: W2, h: 680, align: 'end', cap: 'A failed query outside a transaction: ◷ and × Failed; a failed write is its own red span, changed nothing', top: [K.a.header({ agentMode: true })], items: [
      b({ at: '16:20:05', sql: 'select id, staus from orders where id = 88102;', ms: '1 ms', status: 'err', result: err('column "staus" does not exist') }, true),
      solo(inTxn(b({ at: '16:20:40', sql: 'insert into refunds (order_id, amount) values (88102, 40);', ms: '2 ms', status: 'err', result: err('duplicate key value violates unique constraint "refunds_order_id_key"') }), 'fail', true)),
      solo(inTxn(K.a.block({ by: 'agent', agent: A, run: 'c49', step: 1, title: 'Hold the order', sql: "UPDATE orders SET status = 'held' WHERE id = 88177;", at: '16:21:12', ms: '1 ms', status: 'err', result: err('invalid input value for enum order_status: "held"') }, { agents: true }), 'fail', true)),
      K.a.prompt({ last: ['×', '1 ms'] })] });
    /* Inside your open transaction (PostgreSQL): the error aborts it. The writes before can't be committed; later statements are refused; the bar offers Roll back only. */
    var fB = X.frame(t, { w: W2, h: 680, align: 'end', cap: 'A failed query inside your transaction (PostgreSQL): the transaction is aborted and only Roll back is left', top: [K.a.header({ txn: 'Transaction failed · roll back' })], items: [
      span(b({ at: '16:30:00', sql: 'begin;', result: { text: [[['BEGIN', 'm']]] } }, true), 'fail'),
      (function () { var it = inTxn(b({ at: '16:30:10', sql: "update orders set status = 'on_hold' where id = 88102;", result: { text: [[['UPDATE 1', 'm']]] } }), 'open', true); it.m[it.m.length - 1] = K.a.mline(doomed); it.tx.state = 'fail'; return it; })(),
      inTxn(b({ at: '16:30:30', sql: "insert into refunds (order_id, amount) values (88102, 'x');", status: 'err', result: err('invalid input syntax for type numeric: "x"') }), 'fail', true),
      span(b({ at: '16:30:50', sql: 'select count(*) from refunds;', status: 'err', result: err('current transaction is aborted, commands ignored until end of transaction block'), after: txnBar({ failed: true, count: '1 write' }) }), 'fail'),
      K.a.prompt({ txn: 'txn 1', failed: true })] });

    /* One connection holds one transaction. While yours is open in the tab, an agent's write can't have its own: it waits for your Commit or Roll back. */
    var aSql = "UPDATE orders SET note = 'paid late' WHERE id = 90211;";
    var aLine = agentLine(K, t, { text: aSql, title: 'Note the late payment', label: 'c48 · step 1' });
    /* Live QA (13 Dec, the user's call): one prompt at a time. While your transaction is open, the Commit bar alone says the agent waits and for what;
       no card yet, and nothing of the agent's runs (no dry run either). */
    var f5 = X.frame(t, { w: W2, h: 560, align: 'end', cap: 'The agent wants to write while your transaction is open: only your Commit bar says so, nothing of it runs yet', top: [K.a.header({ txn: 'In transaction · 2 writes · open 4 min', agentMode: true })], items: [
      cont(inTxn(b({ at: '16:03:40', sql: 'delete from refunds where order_id = 88140;', result: { text: [[['DELETE 1', 'm']]] }, after: txnBar({ count: '2 writes · 3 rows changed', waiting: 'Note the late payment', foot: 'Its edit is asked once this transaction ends (or just runs, if you always allow it).' }) }, true), 'open', true)),
      K.a.prompt({ txn: 'txn 1', held: true })] });
    /* After your Commit or Roll back: then, and only then, its prompt (Ask before writes). */
    var f5b = X.frame(t, { w: W2, h: 640, align: 'end', cap: 'After your Commit, on Ask before writes: its card comes now, and on Allow the write autocommits', top: [K.a.header({ agentMode: true })], items: [
      ends(b({ at: '16:05:00', sql: 'commit;', result: { text: [[['COMMIT', 'm']]] } }), 'saved'),
      aLine, cardItem(K, t, permit('edit'), []),
      K.a.prompt({})] });
    /* Already allowed (Always allow edits, or Read and write): no card at all; it runs right after your Commit and autocommits. */
    var f5c = X.frame(t, { w: W2, h: 600, align: 'end', cap: 'After your Commit, when its edits are always allowed (or on Read and write): no card, it runs and autocommits', top: [K.a.header({ agentMode: true })], items: [
      ends(b({ at: '16:05:00', sql: 'commit;', result: { text: [[['COMMIT', 'm']]] } }), 'saved'),
      inTxn(K.a.block({ by: 'agent', agent: A, run: 'c48', step: 1, title: 'Note the late payment', reason: 'Always allow edits · since 15:40', sql: aSql + '\nCOMMIT;', added: [1], addedNote: 'committed by Jnana · Autocommit · 16:05:00', at: '16:05:00', ms: '2 ms', status: 'ok', result: { text: [[['UPDATE 1', 'm']], [['COMMIT', 'm']]] } }, { agents: true }), 'auto', true, '16:05'),
      K.a.prompt({})] });

    /* 13 Dec (the user's call): "Always allow my commits" is replaced by one switch, Autocommit, at the prompt line's end (built): Confirm commits
       off for this connection, from the next statement. Off Production. The Commit bar keeps Roll back and Commit only. */
    /* Unticked (Confirm commits on): your plain write (no BEGIN) stays open and waits for Commit or Roll back. */
    var fM1 = X.frame(t, { w: W2, h: 560, align: 'end', cap: 'Autocommit unticked: your write stays open; the prompt margin says so with its counts, no bar; type COMMIT; or ROLLBACK;. Tick it to commit each write as it runs', top: [K.a.header({ txn: 'In transaction · 1 write · open 1 min', agentMode: true })], items: [
      inTxn(b({ at: '16:12:10', sql: "update orders set status = 'on_hold' where id = 88102;", result: { text: [[['UPDATE 1', 'm']]] } }, true), 'open', true),
      K.a.prompt({ txn: 'txn 1', txnCount: '1 write · 1 row', auto: false })] });
    /* Ticked: the write autocommits, nothing stays open, so an agent's write is never held by you and its card comes at once. BEGIN still opens
       a transaction that is yours to end. */
    var fM2 = X.frame(t, { w: W2, h: 600, align: 'end', cap: 'Autocommit ticked: your write autocommits, no Commit bar, and the agent’s card comes at once', top: [K.a.header({ agentMode: true })], items: [
      inTxn(b({ at: '16:12:10', sql: "update orders set status = 'on_hold' where id = 88102;", result: { text: [[['UPDATE 1', 'm']]] } }, true), 'auto', true),
      aLine, cardItem(K, t, permit('edit'), []),
      K.a.prompt({ auto: true })] });

    var e = X.sheet(t, { w: W2, h: 720, noTab: true, cap: 'Entry points: where the prompt shows, and the doors that change', items: sheetRows(K, t, [
      ['Terminal', 'run, batch and code-run steps: the card under the agent’s line', 'restyled: one prompt'],
      ['File tab', 'run_file: the card above the statement it asks about', 'restyled: one prompt'],
      ['Strip', 'Waiting for your OK · code run c45; chips list what is always allowed', '"My commits" chip removed'],
      ['Agent page', 'Activity row Waiting for you; ShowStep from the agent\'s name (the margin no longer shows c45 · step N)', 'changed'],
      ['⌘J', 'Activity: Allowed / Deny / Always allowed', 'wording'],
      ['Esc', 'Deny on the focused card', 'unchanged key'],
      ['Preferences › Agents', 'Always allow: Edits, Deletes, Schema changes', 'Commits row removed'],
      ['Transaction status', 'Your own open transaction: the prompt margin’s txn tag, with its counts under it ("2 writes · 3 rows"; failed: "can’t commit"). No bar, no buttons: type COMMIT; or ROLLBACK;', 'changed'],
      ['Commit bar', 'Only while an agent waits on your transaction: says who waits and for what, with Roll back and Commit', 'changed'],
      ['Autocommit', 'One checkbox at the prompt line’s end, off Production, on every prompt. Ticked = Confirm commits off for this connection, from the next statement, no reconnect. Same switch as Edit connection › Confirm commits', 'new'],
      ['Agent COMMIT', 'Never asked: Allow already committed; an agent’s own COMMIT/ROLLBACK is refused', 'changed']
    ]).concat([heading(K, t, 'Shortcut check'), para(K, t, 'No key added. Esc keeps its meaning (Deny on a card, else cancel). ⌘↵ stays Run statement and never answers a card.', { color: t.mutedFg })]) });

    var ch = X.sheet(t, { w: W2, h: 1224, noTab: true, cap: 'What changes', items: sheetRows(K, t, [
      ['One prompt', 'Allow and Commit merge: an agent’s write runs in its own transaction and commits when you allow it.', 'model'],
      ['Always allow', 'Always allow edits also commits them; there is no separate “Always allow commits”.', 'model'],
      ['No details', 'The card asks only: who, what kind, where. The statement, name and step are on the agent’s line above it.', 'look'],
      ['Colour', 'Edit ochre, Delete red, Schema change violet, Code block cyan, Production red with a typed name. Each with its word, never colour alone.', 'look'],
      ['Your transaction', 'Reads and writes keep running inside it; the bar is a standing summary (writes, rows), not a question after each write.', 'behaviour'],
      ['Transaction line', 'One left line per transaction (TL board): unbroken from the block that opened it to the one that ended it, reads included; 3 px on writes, 1.5 px on the rest; dot, line, dot. Ochre while open (on into the prompt), red when it can’t commit, rose once rolled back (greyed), ochre wherever it wrote, open (hollow ring) or committed (solid dot). A write that commits by itself is its own short span. The margin says Uncommitted, ✓✓ Committed, ✓✓ Autocommitted or ↺ Rolled back.', 'look'],
      ['Failed', '◷ run time, then × Failed, and the error in red. A failed write is a one-block red span: it changed nothing. An agent’s failed write rolls back its own transaction. Inside your transaction, PostgreSQL aborts it: earlier writes say × Can’t commit, later statements are refused, and the bar offers Roll back only (MySQL and Oracle fail just the statement).', 'look'],
      ['Reads', 'A read outside a transaction says ✓✓ Autocommitted, like a write, but has no bar since it changed nothing. A read inside your open transaction says ○ In transaction: it sees your uncommitted writes; the line goes once the transaction ends.', 'look'],
      ['Run time', '◷ 2 ms in steel blue, beside the clock time on every statement; it never carries a status: the state line below it does. Agent margins drop the Ran after your OK / Always allowed pills, which the line under the result already says.', 'look'],
      ['Not run', 'A statement that didn’t run is struck through; “you chose Deny” is red, the ones after it say why they didn’t run.', 'look'],
      ['Agent’s own', 'Agent statements manage their own transactions: each write runs in its own transaction and commits on Allow, never inside yours.', 'model'],
      ['Your transaction open', 'One connection holds one transaction. While yours is open in the tab, an agent’s write waits, and only your Commit bar says so (who waits, and for what): no card yet. Once you Commit or Roll back it is asked on its card, or runs at once when its kind is always allowed or the access is Read and write. Its reads still run, and say In transaction. The agent is told waits_for_user.', 'model'],
      ['Dry run', 'No automatic dry run: nothing of the agent’s write runs before your answer, on any access level or Production. The agent may call dry_run itself (its own rolled-back block); a BEGIN … ROLLBACK you type keeps the Rolled back bar.', 'removed'],
      ['Confirm commits', 'Now about your own transactions only, and switched where you work: the Autocommit checkbox is its opposite. Preferences › Agents › Yours loses its "My commits" row (and the strip its "Your commits: always allowed" chip).', 'scope'],
      ['Agent told', 'run answers approved (committed), declined or no_answer. A write that meets your open transaction waits (the Commit bar names it); once you Commit or Roll back it is asked on its card, or runs at once when already allowed, and the answer says which.', 'API']
    ]).concat([heading(K, t, 'Also fixed here (QA bug 6)'), para(K, t, 'The waiting block carries its title in one margin, not two.', { color: t.mutedFg })]) });

    /* annotate: the agent marks rows (blue wash and edge) and leaves a note under a result, its own or yours. The note carries the bare bot glyph; the margin stays who, when, state. */
    var annNote = function (text) { return [X.row([X.mark(t, A, 16), S(A + '  ', c(t.fg, 'font-weight: 600;')), S(text, c(t.fg))], [], K.f.prose + 'white-space: normal; margin-top: 8px; padding: 6px 10px; border-radius: 6px; background: ' + t.tone.agent.faint + ';')]; };
    var fD = X.frame(t, { w: W2, h: 680, align: 'end', cap: 'annotate on its own result: the rows it means are marked, its note sits under the result', top: [K.a.header({ agentMode: true })], items: [
      inTxn(K.a.block({ by: 'agent', agent: A, title: 'Oldest queued refunds', reason: 'You asked which refunds wait longest', sql: "SELECT id, order_id, amount, now() - created_at AS waiting\nFROM refunds WHERE state = 'queued' ORDER BY created_at LIMIT 5;", at: '15:40:20', ms: '6 ms', status: 'ok',
        result: { table: { cols: ['id', 'order_id', 'amount', 'waiting'], rows: [['3301', '88102', '129.00', '9 days 02:14'], ['3307', '88140', '64.50', '8 days 21:03'], ['3312', '88177', '412.00', '8 days 04:51'], ['3318', '90211', '18.99', '7 days 23:40'], ['3320', '90240', '72.00', '7 days 02:10']] }, foot: '(5 rows)', mark: [0, 1, 2] },
        after: annNote('The first three are past due and already shipped; I’d hold them before the refunds go out.') }, { agents: true, first: true }), 'auto'),
      K.a.prompt({})] });
    var fE = X.frame(t, { w: W2, h: 680, align: 'end', cap: 'annotate on your result: your block, its rows marked, the agent’s note under it; and on your error', top: [K.a.header({ agentMode: true })], items: [
      inTxn(b({ at: '15:52:10', sql: "select id, total, paid from orders where placed_at > now() - interval '1 day';", ms: '4 ms',
        result: { table: { cols: ['id', 'total', 'paid'], rows: [['90301', '58.00', '58.00'], ['90302', '120.00', '12.00'], ['90303', '33.50', '33.50'], ['90304', '210.00', '201.00']] }, foot: '(4 rows)', mark: [1, 3] },
        after: annNote('These two were paid less than their total: 90302 looks like a missing zero, 90304 like swapped digits.'), title: 'Orders in the last day' }, true), 'auto'),
      b({ at: '15:53:02', title: 'Status of order 90302', sql: 'select id, staus from orders where id = 90302;', status: 'err', result: err('column "staus" does not exist'),
        after: annNote('The column is status. I can run it as select id, status from orders where id = 90302; if you want.') }),
      K.a.prompt({ last: ['×', '1 ms'] })] });

    /* Copy: one click, top right of a result, only while the pointer is over it. */
    var ordersT = { cols: ['id', 'status', 'total'], rows: [['88102', 'on_hold', '129.00'], ['88140', 'on_hold', '64.50'], ['88177', 'shipped', '412.00']] };
    var rq = function (at, first, copy) { return inTxn(b({ at: at, title: 'Recent orders', sql: 'select id, status, total from orders order by id limit 3;', ms: '2 ms', result: { table: ordersT, foot: '(3 rows)', copy: copy } }, first), 'auto'); };
    var fC = X.frame(t, { w: W2, h: 800, cap: 'Copy on results: not hovered; just copied (⎘ turns ✓); hovered with ▾ open to pick the format', top: [K.a.header({ agentMode: true })], items: [
      rq('16:30:02', true), rq('16:30:40', false, 'copied'), rq('16:31:05', false, 'menu'), K.a.prompt({})] });
    var copyNote = X.sheet(t, { w: W2, h: 800, noTab: true, cap: 'Copy: what it does', items: [
      ['Where', 'Top right corner of the result box, over the header row: never covers the query or the margin.'],
      ['When', 'Only while the pointer is over the result, or keyboard focus is in it. Not drawn otherwise, so results stay clean.'],
      ['⎘ (icon)', 'One click copies the whole result in the chosen format. TSV with the header row by default, ready to paste into a sheet. Errors and notices copy as their text.'],
      ['▾ (attached)', 'Opens the format menu: TSV, CSV, Markdown table, JSON, SQL INSERT (into the query’s table, when there is one), Plain text as shown; and Include header row. Picking a format copies in it at once and makes it the icon’s format.'],
      ['Remembered', 'The format is kept per tab for the session; a new tab starts at TSV.'],
      ['After', '⎘ turns into a green ✓ with "Copied as TSV" beside it for 1.5 s, then back.'],
      ['Agent’s results', 'Same button on results the agent ran; marked rows copy like any other.'],
      ['Keyboard', '⌘C with a result focused does the same (no new shortcut).']
    ].map(function (p, i) { return K.a.plain([K.a.mline([S(p[0], c(t.fg, 'font-weight: 600;'))])], [row([S(p[1], c(t.mutedFg))], [], K.f.prose + 'white-space: normal;')], { first: i === 0 }); }) });

    /* Every query status, one row each: the real margin on the left, what it means on the right. Writes carry the side bar; reads never do. */
    var TIMEC = t.dark ? '#8FB0D6' : '#3E6795';
    var when = function (ms) { return K.a.mline([S('16:01:20', c(t.mutedFg, 'margin-right: 10px;')), S('◷', c(TIMEC, 'font-weight: 600; margin-right: 4px;')), S(ms || '1 ms', c(TIMEC))]); };
    var stRow = function (i, o) {
      var m = [];
      if (o.time !== false) m.push(when(o.ms)); else m.push(K.a.mline([S('16:01:20', c(t.mutedFg))]));
      (o.lines || []).forEach(function (x) { m.push(K.a.mline(x)); });
      var it = K.a.plain(m, [row([S(o.name, c(o.col || t.fg, 'font-weight: 600;'))], [], K.f.title), row([S(o.what, c(t.mutedFg))], [], K.f.prose + 'white-space: normal;')], { first: i === 0 });
      if (o.tx) it.tx = { state: o.tx, w: 'w', start: true, end: true };
      return it;
    };
    var sl = function (b) { return K.a.statusLines(b); };
    var writesS = [
      { name: 'Uncommitted', what: 'A write in your open transaction. Commit or Roll back ends it.', lines: [STATE.open.mark], tx: 'open', col: t.ochre },
      { name: 'Committed', what: 'Your transaction was committed; this write is saved. ✓✓ with a heavier blue second tick, and the word.', lines: [STATE.saved.mark], tx: 'saved', col: t.green },
      { name: 'Autocommitted', what: 'A write outside a transaction, or an agent’s write on Allow: it committed by itself. ✓✓ all green, and the word.', lines: [STATE.auto.mark], tx: 'saved', col: t.green },
      { name: 'Rolled back', what: 'Your transaction was rolled back; this write is undone.', lines: [STATE.back.mark], tx: 'back', col: slate },
      { name: 'Failed', what: 'The write failed and changed nothing.', lines: sl({ status: 'err' }).slice(1), tx: 'fail', col: t.red },
      { name: 'Can’t commit', what: 'An error later in your transaction aborted it (PostgreSQL): only Roll back is left.', lines: [doomed], tx: 'fail', col: t.red }
    ].map(function (o, i) { return stRow(i, o); });
    var readsS = [
      { name: 'Autocommitted', what: 'A read outside a transaction. No bar: it changed nothing.', lines: [STATE.auto.mark], col: t.green },
      { name: 'In transaction', what: 'A read inside your open transaction: it sees your uncommitted writes.', lines: [[S('○', c(t.ochre, ICONW + 'font-size: 10px;')), S('In transaction', c(t.mutedFg, 'font-weight: 500;'))]] },
      { name: 'Failed', what: 'The statement failed; the error is under the query.', lines: sl({ status: 'err' }).slice(1), col: t.red },
      { name: 'Running', what: 'Still running: the spinner turns (800 ms a turn; still under Reduce motion) and the time ticks up; past 1 s, ⌃C or Esc cancels. When it ends it becomes its end state (ER5).', time: false, lines: sl({ status: 'run', ms: '12.4 s' }) },
      { name: 'Waiting for you', what: 'An agent’s statement waits on its prompt. Two still ochre bars, never a ring, so it isn’t read as Uncommitted’s ○ or the spinner.', time: false, lines: sl({ status: 'wait' }), col: t.ochre },
      { name: 'Not run', what: 'It never ran: you chose Deny, or a step before it failed. The query is struck through.', time: false, lines: sl({ status: 'notrun' }) },
      { name: 'Cancelled', what: 'Stopped while running; nothing it did is kept.', time: false, lines: sl({ status: 'cancel' }) },
      { name: 'Refused', what: 'Jnana refused it before running (e.g. \\! or \\c from an agent).', time: false, lines: sl({ status: 'refused' }), col: t.ochre }
    ].map(function (o, i) { return stRow(i, o); });
    /* The Roll back timer: counting down (left) and in its last minute (filled rose). Its tooltip: "Jnana rolls this transaction back in 4:12
       if it stays open (Auto-rollback, Edit connection). Any statement you run restarts it." */
    /* 13 Dec (the user's call): with no buttons, the countdown is a margin line under the counts, shown only in the last minute, rose. */
    var lastMinute = (function () { var p = K.a.prompt({ txn: 'txn 1', txnCount: '1 write · 1 row', auto: false }); p.m.push(K.a.mline([S('rolls back in 0:42', c(slate, 'font-weight: 500;'))])); return p; })();
    var fT = X.frame(t, { w: W2, h: 560, align: 'end', cap: 'The last minute before Jnana’s automatic rollback: the prompt margin counts it down in rose', top: [K.a.header({ txn: 'In transaction · 1 write · open 4 min', agentMode: true })], items: [
      inTxn(b({ at: '16:12:10', sql: "update orders set status = 'on_hold' where id = 88102;", result: { text: [[['UPDATE 1', 'm']]] } }, true), 'open', true),
      lastMinute] });
    var sW = X.sheet(t, { w: W2, h: 600, noTab: true, cap: 'Every query status · writes: each its own short line; the margin says where it stands', items: writesS });
    var sR = X.sheet(t, { w: W2, h: 600, noTab: true, cap: 'Every query status · reads, and statements that didn’t finish: no bar', items: readsS });

    return { kicker: 'Proposal · permissions', title: 'One prompt: Allow runs it; the agent commits as you do', sub: 'For agents, Allow is the one question, asked per kind and coloured by kind; Always allow is permission to write, not to commit. Each agent sets its own Autocommit (from the connection\'s): on, Jnana commits each write as it runs; off, the agent sends COMMIT itself, with no Commit bar. Allow is asked with nothing to read but who, what and where. Your own transaction has no Commit bar either: the prompt margin’s txn tag and counts say it is open, and you type COMMIT; or ROLLBACK;. The bar shows only while an agent waits on your transaction.', w: 1600, h: 10300, frames: [fM1, fM2, fT, f1, f2, sW, sR, f3, f4, f6, f9, fJ1, fJ2, fJ0, fA, fB, fD, fE, fC, copyNote, f7, f8, f5, f5b, f5c, e, ch] };
  };
  /* The canvas shows at most 8000 px of an artboard, so the Permissions board is drawn as two artboards: part 1 (Autocommit, statuses,
     your transaction) and part 2 (failures, copy, the agent's held write, entry points, what changes). */
  MAKE.allow1 = function (t) { var b = MAKE.allow(t); b.frames = b.frames.slice(0, 13); b.kicker += ' · 1 of 2'; return b; };
  MAKE.allow2 = function (t) { var b = MAKE.allow(t); b.frames = b.frames.slice(13); b.kicker += ' · 2 of 2'; b.title = 'Failures, copy, the agent’s write while your transaction is open, entry points, what changes'; return b; };

  /* Board heights, measured from the rendered content (+ 40 px foot), so each board's frame matches its canvas size. */
  var H = { txline: 4700, allow: 10300, allow1: 5800, allow2: 7700, plan: 1200, agentHeavy: 1680, solo: 1680, mixed: 1560, anatomy: 1720, tokens: 1260, behaviour: 1400, motion: 2380, entry: 1080, syntax: 1540, complete: 1400, suggest: 1160, results: 940, types: 1640, shapes: 1600, commands: 1660, blocks: 1220, txn: 1300, errors: 4680, agent: 1100, writes: 1640, coderun: 1340 };
  /* 13 Dec (the user's call): every mockup carries a number, board code + place, so it can be named in a message ("P14"). The two
     Permissions boards share one count (2 of 2 goes on from 1 of 2). */
  var CODE = { allow: 'P', allow1: 'P', allow2: 'P', plan: 'PL', agentHeavy: 'AH', solo: 'SO', mixed: 'MX', anatomy: 'AN', tokens: 'TK', behaviour: 'BH', motion: 'MO', entry: 'EP', syntax: 'SY', complete: 'AC', suggest: 'SG', results: 'RS', types: 'DT', shapes: 'SH', commands: 'CM', blocks: 'BL', txn: 'TX', errors: 'ER', agent: 'AG', writes: 'WR', coderun: 'CR', txline: 'TL' };
  var FIRST = { allow2: 13 };
  function numbered(name, b) {
    var code = CODE[name] || name.slice(0, 2).toUpperCase();
    (b.frames || []).forEach(function (f, i) {
      var n = code + ((FIRST[name] || 0) + i + 1);
      f.cap = n + (f.cap ? '  ·  ' + f.cap : '');
      if (f.capS) f.capS = f.capS.replace('display: none;', '');
    });
    return b;
  }
  window.BOARDS = { make: function (name, t) { var fn = MAKE[name]; if (!fn) throw new Error('No board ' + name); var b = fn(t); if (H[name]) b.h = H[name]; return numbered(name, b); }, names: Object.keys(MAKE), heights: H };
})();
