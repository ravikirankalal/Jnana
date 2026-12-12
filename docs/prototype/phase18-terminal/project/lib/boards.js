/* Phase 18 boards. BOARDS.make(name, t) returns { kicker, title, sub, frames, w, h }. */
(function () {
  var X = window.TERM, SC = window.SCENES;
  var S = X.S, c = X.c, row = X.row, line = X.line;
  var W2 = 732, W1 = 1504, W3 = 474;

  function kits(t) { return { a: X.A(t), b: X.B(t), f: X.fonts(t) }; }

  /* ---------- session drawing ---------- */
  function savedA(K, t, b, first) {
    return K.a.plain([K.a.mline([X.mark(t, b.agent, 14), S(b.agent, c(t.fg, 'font-weight: 500;'))]), K.a.mline([S(b.run + ' · step ' + b.step, c(t.mutedFg, 'text-decoration: underline dotted; text-underline-offset: 3px;'))]), K.a.mline([S(b.at, c(t.mutedFg))])],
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
    return { s: 'display: flex; gap: 12px; padding: 10px 16px 10px; border-top: 1px solid ' + t.border + ';', ms: 'flex: none; width: ' + X.M + 'px; padding-top: 2px;',
      m: [K.a.mline([X.mark(t, o.agent || 'RaviBot', 14), S(o.agent || 'RaviBot', c(t.fg, 'font-weight: 500;'))]), K.a.mline([S(o.label || 'next input', c(t.mutedFg))])], bs: 'flex: 1; min-width: 0;', rows: rows };
  }
  function cardItem(K, t, rows, ml) {
    return { s: 'display: flex; gap: 12px; padding: 0 16px 12px;', ms: 'flex: none; width: ' + X.M + 'px; padding-top: 12px;', m: ml || [], bs: 'flex: 1; min-width: 0;', rows: rows };
  }

  /* ======================= boards ======================= */
  var MAKE = {};

  MAKE.plan = function (t) {
    var K = kits(t);
    var items = [
      heading(K, t, 'The task'),
      para(K, t, 'A console for querying with an agent beside you. One person typing SQL is the main case; the agent is layered on quietly. The query is what you read first, the result sits on its own surface, and who / when / how long moves to a quiet margin.'),
      heading(K, t, 'Colour'),
      para(K, t, '• Calm neutral base: theme.background for the transcript, theme.title_bar for result surfaces, theme.border for hairlines.\n• Blue has one meaning in the transcript: the agent (its mark, its ❯, its strip mark, its notes). Keywords, links, pills, chips, rules and the running spinner stop being blue. The kit\'s own focus ring and primary button stay as the kit draws them.\n• Status: ✓ green done, × red failed, spinner in ink while running, ochre ring when it waits on you (an OK, a Commit). Never colour alone: each has its glyph and word.\n• A real SQL palette: violet keywords, rose functions, olive strings, cyan numbers, grey italic comments, ink identifiers. Result values keep ink except numbers (and dates when Colour results is on).'),
      heading(K, t, 'Type'),
      para(K, t, '• Query: mono 14/22, the largest text in the transcript. Results: mono 13/20 with tabular figures. Meta and margin: Inter 12/18. Jnana\'s own sentences (notes, errors it writes, outcomes): Inter 13/20. Titles: Inter 13/20 semibold.\n• Mono only where columns must line up or code is shown (guide: platform font for interface text).'),
      heading(K, t, 'Layout'),
      para(K, t, '• A 132 px margin (the ledger) beside every block: who (only once an agent has worked here), code run · step, clock, status with duration. The body holds title · reason, the query, then the result surface.\n• Blocks are separated by one hairline and 10/12 px of space. Under 90 columns the margin folds into one meta line above the block.\n• The prompt is the next line after the last block, not pinned to the window\'s foot.'),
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
      note: 'The margin carries who, run · step, clock and status. The body is title · reason, the query (14 px, the largest text), then the result on its surface with its row count inside. Blue appears only on RaviBot\'s mark.' });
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
    items.push(agentLine(K, t, { text: "UPDATE orders SET status = 'on_hold' WHERE id IN (88102, 88140, 88177);", label: 'Waiting for you', right: [X.dot(t.ochre, true), S('Waiting for your OK', c(t.ochre))] }));
    items.push(cardItem(K, t, K.a.card({ tone: 'warning', tags: [X.tag(t, 'Real run', t.ochre, false, true)], head: [S('Run this write?  ', c(t.fg)), S('Hold the three late orders', c(t.fg, 'font-weight: 500;'))],
      headRight: [S('RaviBot asks before it writes on shop-dev', c(t.mutedFg, 'font-weight: 400; font-size: 12px;'))],
      fields: [['Why', 'They are past due and queued for refunds; holding stops shipping labels.'], ['Statement', "UPDATE orders SET status = 'on_hold' WHERE id IN (88102, 88140, 88177);", 'mono'], ['Dry run', [S('Would update 3 rows in orders: 88102, 88140, 88177.  ', c(t.fg)), S('Rolled back; nothing changed.', c(t.mutedFg)), X.btn(t, 'Show the rows', 'ghost', 'height: 20px;')]], ['Runs as', 'postgres on shop-dev, in its own transaction']],
      foot: [S('RaviBot waits for your answer. Esc is Don\'t run.', c(t.mutedFg))], buttons: [X.btn(t, "Don't run"), X.btn(t, "Always allow RaviBot's edits"), X.btn(t, 'Allow', 'primary')] })));
    items.push(K.a.prompt({ text: 'select * from refunds where order_id = 88102', nocaret: false }));
    var wide = X.frame(t, { w: 960, h: 1240, align: 'end', cap: 'After: you and RaviBot taking turns', tabTitle: 'shop-dev · Terminal', top: [header(K, { agentMode: true }), K.a.strip({ run: 'wait', code: 'Hold the three late orders', sub: false })], items: items,
      note: 'Your blocks say "You" only because an agent works here; an assisted statement says "You, with RaviBot". Rows the agent highlighted keep the ochre wash. The approval card sits above your prompt, and your half-typed statement is untouched.' });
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
      ['1 Margin', 'Who, run · step, clock, status and duration. Inter 12/18, muted. 132 px.', 'theme.muted_foreground'],
      ['2 Query', 'Hero: JetBrains Mono 14/22 in the SQL palette, ❯ faint before the first line, further lines indented two characters.', 'mono_font_size + 1 px'],
      ['3 Status', '✓ 41 ms (success glyph, muted time). × for errors, spinner while running, ochre ring when it waits on you.', 'success / danger / warning'],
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
    it.rows[0].r = [X.btn(t, 'Open in grid', 'xs'), X.btn(t, 'Copy ▾', 'xs'), X.btn(t, '⋯', 'xs')];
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
      ['Reason, margin, meta', [S('Check order volume on shop-dev · 14:10:04 · ✓ 19 ms', c(t.mutedFg, f.meta))], 'Inter 12/18 · 400 · muted'],
      ['Jnana prose', [S('↺ Rolled back. Nothing changed in shop-dev.', c(t.mutedFg, f.prose))], 'Inter 13/20 · 400'],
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
      ['Done', [S('✓ ', c(t.green, 'font-weight: 600;')), S('19 ms', c(t.mutedFg))], 'success'],
      ['Failed', [S('× ', c(t.red, 'font-weight: 600;')), S('1 ms', c(t.mutedFg))], 'danger'],
      ['Running', [X.spinner(t), S('12.4 s', c(t.fg))], 'foreground'],
      ['Waits on you', [X.dot(t.ochre, true), S('Waiting for your OK', c(t.ochre))], 'warning']
    ])).concat([heading(K, t, 'SQL palette (approved for the terminal and the SQL editor, both themes; was = today)')]).concat(sheetRows(K, t, [
      syn('kw', 'Keyword', 'SELECT'), syn('fn', 'Function', 'date_trunc'), syn('str', 'String', "'paid'"), syn('num', 'Number', '250.00'), syn('com', 'Comment', '-- newest first'), syn('op', 'Operator', '>= ::'), syn('ty', 'Type after ::', 'numeric'), syn('v', 'Variable', ':since')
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
    var mk = function (cap, items, note) { return X.frame(t, { w: W3, h: 470, cap: cap, items: [prev].concat(items), note: note }); };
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
      ['Agent page', 'Show on the Agent page (strip ⋯); ShowStep from c14 · step N', 'moved: the margin\'s run · step'],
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
      ['Step link', 'The agent\'s name no longer links to the step; c14 · step N in the margin does (same ShowStep).', 'moved'],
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
    var f1 = X.frame(t, { w: W2, h: 880, cap: 'Postgres: past block and the prompt as you type', items: [long, typing], note: 'Same palette in past blocks and at the prompt. Quoted identifiers stay ink; :since is a psql variable (rose); ::numeric is a cast (type in violet, :: as an operator).' });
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
    var spec = X.sheet(t, { w: W2, h: 280, noTab: true, cap: 'What the highlighter knows (one SQL grammar for all three engines)', items: [para(K, t, 'Keywords, functions (a name before "("), strings, numbers, comments (-- and /* */), operators and punctuation, types after ::, quoted identifiers ("…" and `…`) and variables: psql :name, :\'name\', :"name"; SQL*Plus &name and &&name; bind :1. Today variables use the warning tone; after, the function rose, so ochre keeps meaning "waits on you". Result values are never in the keyword colour except booleans, so a result can\'t be read as a query.', { color: t.mutedFg })] });
    return { kicker: 'Editing · syntax', title: 'A palette you can read at a glance, distinct from result values', sub: 'Violet keywords, rose functions and variables, olive strings, cyan numbers, grey italic comments, ink names. Same in the prompt, in past blocks, and in the cards\' Statement field.', w: 1600, h: 1260, frames: [f1, f2, f3, spec] };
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
    var f1 = X.frame(t, { w: W2, h: 500, align: 'end', cap: 'The list above the prompt: words lead mid-word', items: ctxBlocks.concat([p1]),
      ov: [popover(t, 160, -64, 520, suggestList(K, t, { up: true, words: [['customers', 'table · often used'], ['customers_by_country', 'view'], ['customer_id', 'column · orders'], ['current_date', 'function']], cont: [['select * from cus', 'tomers where tier = \'gold\'', '07:12']], queries: [['Gold customers', "select * from customers where tier = 'gold' order by created_at desc", 'Yesterday']] }))],
      note: 'Rows sit in register with the typed text. Kind words are quiet; the selected row (none yet) uses the kit\'s list selection. Row 0 is the grey text\'s, next to the prompt.' });
    var p2 = K.a.prompt({ text: 'select * from cus', ghost: [S('tomers_by_country', c(t.fg, 'font: 400 14px/22px ' + t.mono + ';')), X.key(t, 'Tab'), S('insert', c(t.lineNo, 'font: 400 11px/1 ' + t.sans + ';'))] });
    var f2 = X.frame(t, { w: W2, h: 500, align: 'end', cap: 'A row chosen with ↑: Tab inserts it', items: ctxBlocks.concat([p2]),
      ov: [popover(t, 160, -64, 520, suggestList(K, t, { up: true, sel: 1, words: [['customers', 'table · often used'], ['customers_by_country', 'view'], ['customer_id', 'column · orders'], ['current_date', 'function']], keys: [['Tab', 'Insert'], ['Esc', 'Hide']] }))] });
    var p3 = K.a.prompt({ text: 'select count(*) from orders where status', ghost: [] });
    p3.rows[0].l = p3.rows[0].l.map(function (s, i) { if (i === 0) return s; s.s += 'text-decoration: line-through; text-decoration-color: ' + t.mutedFg + ';'; return s; });
    var f3 = X.frame(t, { w: W2, h: 500, align: 'end', cap: 'A whole query chosen: it would replace the statement', items: ctxBlocks.concat([p3]),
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
    var f4 = X.frame(t, { w: W2, h: 660, cap: '\\? and \\h: the client\'s help, on the result surface', items: [help, hh, K.a.prompt({})] });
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
      ['Boolean', [S('t  f', c(t.syn.kw, K.f.res))], 'keyword violet'],
      ['Date and time',[S('2026-12-12 14:02:30+00', c(t.syn.str, K.f.res))], 'string olive'],
      ['Interval', [S('9 days 02:14:10', c(t.fg, K.f.res))], 'ink'],
      ['UUID', [S('6f1c2b8e-…', c(t.mutedFg, K.f.res))], 'muted'],
      ['JSON / JSONB', [S('{', c(t.lineNo, K.f.res)), S('"tier"', c(t.mutedFg, K.f.res)), S(': ', c(t.lineNo, K.f.res)), S('500', c(t.syn.num, K.f.res)), S('}', c(t.lineNo, K.f.res))], 'keys muted, punctuation faint'],
      ['Array', [S('{1,2,3}', c(t.fg, K.f.res))], 'ink'],
      ['bytea / RAW / BLOB', [S('\\xdeadbeef', c(t.mutedFg, K.f.res))], 'muted (was ink)'],
      ['Enum', [S('shipped', c(t.fg, K.f.res))], 'ink, as text'],
      ['Line breaks', [S('…signed by  ', c(t.fg, K.f.res)), S('+', c(t.lineNo, K.f.res))], 'psql\'s + in faint'],
      ['Very long', 'Never cut: the block scrolls sideways; the surface fades at its right edge.'],
      ['Highlighted rows', 'Agent-marked rows: ochre wash and ink, semibold (today: ochre text).']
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
    it.rows[0].r = [X.btn(t, 'Open in grid', 'xs'), X.btn(t, 'Copy ▾', 'xs'), X.btn(t, '⋯', 'xs')];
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
    return { kicker: 'Every state · blocks', title: 'Navigate, select, copy, reshape, rename, clear', sub: 'The selected block takes a neutral wash (theme.muted) and its bar (Open in grid, Copy ▾, ⋯) at the top right; the menus are the kit\'s PopupMenu.', w: 1600, h: 1160, frames: [f1, f2, f3, f4] };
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
    var f1items = [b({ sql: 'begin;', result: { text: [[['BEGIN', 'm']]] } }, true), b({ sql: "update orders set status = 'on_hold' where id = 77210;", result: { text: [[['UPDATE 1', 'm']]] }, after: bar({ title: 'UPDATE changed 1 row in shop-dev. Commit it?', note: 'Nothing is committed until you choose Commit, or type COMMIT; or ROLLBACK;', buttons: [X.btn(t, 'Roll back'), X.btn(t, 'Always allow my commits'), X.btn(t, 'Commit', 'warning')] }) }), K.a.prompt({ txn: 'txn 1' })];
    var f1 = X.frame(t, { w: W2, h: 520, cap: 'Your open transaction: header, prompt tag, Commit bar', top: [K.a.header({ txn: 'In transaction · 1 write · open 40 s' })], items: f1items });
    var f2items = [K.a.block({ by: 'agent', agent: 'RaviBot', title: 'Hold order 77210', reason: 'Inside your transaction', sql: "UPDATE orders SET status = 'on_hold' WHERE id = 77210;", at: '16:02:10', ms: '2 ms', status: 'ok', ran: true, result: { text: [[['UPDATE 1', 'm']]] },
      after: bar({ title: 'UPDATE changed 1 row in shop-dev (Production). Commit it?', note: 'Nothing is committed until you choose Commit, or type COMMIT; or ROLLBACK;', wait: 'RaviBot is waiting for your Commit or Roll back', buttons: [X.btn(t, 'Roll back'), X.btn(t, "Always allow RaviBot's commits", 'disabled'), X.btn(t, 'Commit', 'warning')] }) }, { agents: true, first: true }), K.a.prompt({ txn: 'txn 1', prod: true })];
    var f2 = X.frame(t, { w: W2, h: 520, cap: 'The agent\'s write, waiting on your Commit (Production: Always allow off)', top: [K.a.header({ txn: 'In transaction · 1 write · open 12 s', prod: true, agentMode: true })], items: f2items });
    var f3items = [b({ sql: "insert into refunds (order_id, amount) values (88102, 'x');", status: 'err', result: { tone: 'danger', text: [[['ERROR:', 'r'], ['  invalid input syntax for type numeric: "x"']]] }, after: bar({ tone: 'danger', title: 'The transaction failed, so its INSERT of 0 rows can’t be committed.', note: 'Roll back to continue, or type ROLLBACK;', buttons: [X.btn(t, 'Roll back')] }) }, true), K.a.prompt({ txn: 'aborted', failed: true })];
    var f3 = X.frame(t, { w: W2, h: 420, cap: 'Aborted transaction', top: [K.a.header({ txn: 'Transaction aborted', txnColor: t.red })], items: f3items });
    var f4items = [b({ sql: 'delete from tmp_audit;', status: 'wait', result: null, after: bar({ title: 'Jnana asks before running this.', note: 'Run anyway sends it as typed; Esc leaves it. (A DELETE without WHERE on shop-dev.)', buttons: [X.btn(t, 'Cancel'), X.btn(t, 'Run anyway', 'warning')] }) }, true),
      b({ sql: "update orders set status = 'paid' where id = 90211;", result: { text: [[['UPDATE 1', 'm']]] }, prose: [['● Committed automatically · Always allow for RaviBot · 17:06', 'ok']] }),
      K.a.plain([K.a.mline([S('16:20:00', c(t.mutedFg))])], [X.row([S('Rolled back when the connection closed (1 write)', c(t.mutedFg))], [], K.f.prose)]), K.a.prompt({})];
    var f4 = X.frame(t, { w: W2, h: 420, cap: 'Run anyway, committed automatically, rolled back on close', items: f4items });
    return { kicker: 'Every state · transactions', title: 'Open, commit, abort, ask, roll back', sub: 'The Commit bar sits under the transaction\'s last row as a popover-surface card with an ochre hairline (no tinted fill). The transaction shows three times, each quiet: the header\'s "In transaction", the prompt margin\'s txn tag, and the bar.', w: 1600, h: 1180, frames: [f1, f2, f3, f4] };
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
    var f3 = X.frame(t, { w: W2, h: 380, cap: 'Not connected: password refused', top: [K.a.header({ status: 'Password refused', statusColor: t.red, dot: t.red, host: 'localhost:5432', pid: '' })], items: [
      K.a.welcome({ second: 'Password refused for postgres. Enter password…, or Try again.', extra: [X.row([S('FATAL:  password authentication failed for user "postgres"', c(t.mutedFg, K.f.res))], [], '')] }),
      off([[S('Not connected', c(t.red, 'font-weight: 500;'))], [X.btn(t, 'Enter password…', 'xs', 'margin-left: 0;')], [X.btn(t, 'Try again', 'xs', 'margin-left: 0;')]],[X.row([S('Not run · not connected: password refused. ↵ runs it once the prompt is live.', c(t.ochre))], [], K.f.prose + 'white-space: normal;')])] });
    var f4 = X.frame(t, { w: W2, h: 380, cap: 'Reconnecting (strip) and Production waiting for Connect', top: [K.a.header({ status: 'Waiting for Connect', statusColor: t.mutedFg, dot: t.mutedFg, ring: true, pid: '', connect: true, prod: true }), X.row([X.spinner(t), S('Reconnecting… 2 of 3 · RaviBot', c(t.fg))], [X.btn(t, 'Stop', 'outline', 'height: 22px;')], 'display: flex; align-items: center;', '', 'height: 32px; align-items: center; padding: 0 12px 0 16px; background: ' + t.chrome + '; border-bottom: 1px solid ' + t.border + ';' + K.f.chrome)], items: [
      K.a.welcome({ second: 'Its own connection opens when you choose Connect. Production: nothing runs until then.' }), off([S('Waiting for Connect', c(t.mutedFg))])] });
    return { kicker: 'Every state · errors and connection', title: 'What failed, what didn\'t run, and what is still running', sub: 'Server errors stay mono on a danger-tinted surface (the caret must line up); Jnana\'s own sentences are Inter 13. Not run and Cancelled are ⊘ in the margin, never ✓.', w: 1600, h: 1240, frames: [f1, f2, f3, f4] };
  };

  /* ---------- states: the agent ---------- */
  MAKE.agent = function (t) {
    var K = kits(t);
    var strips = X.frame(t, { w: W2, h: 250, noTab: true, cap: 'The strip, every state (32 px, on the chrome, no tint)', top: [
      K.a.strip({ sub: true }), K.a.strip({ sub: false, run: 'run', steps: 'step 11', stopRun: true }), K.a.strip({ sub: false, run: 'wait', code: 'code run c14', stopRun: true }), K.a.strip({ sub: false, run: 'done', codeId: 'c17' }),
      K.a.strip({ sub: false, chip: '', allow: ['Edits without asking', 'My commits without asking'], access: 'Ask before writes', stop: true }), K.a.strip({ gone: true }), K.a.strip({ sub: false, chip: '', access: 'Read only', agent: 'Claude Code' })], items: [] });
    var hdr = X.frame(t, { w: W2, h: 250, noTab: true, cap: 'Agent mode off and on (header)', top: [K.a.header({ agentMode: false }), K.a.header({ agentMode: true })], items: [para(K, t, 'Off: no agent can use this terminal; no strip. On: the switch fills with the agent blue, the one non-agent blue left in the tab is the kit\'s focus ring.', { color: t.mutedFg, pad: '16px 20px' })] });
    var note = K.a.block({ by: 'agent', agent: 'RaviBot', title: 'Oldest queued refunds', reason: 'You asked which refunds wait longest', sql: "SELECT id, order_id, amount, now() - created_at AS waiting\nFROM refunds WHERE state = 'queued' ORDER BY created_at LIMIT 5;", at: '15:40:20', ms: '6 ms', status: 'ok',
      result: { table: { cols: ['id', 'order_id', 'amount', 'waiting'], rows: [['3301', '88102', '129.00', '9 days 02:14:10'], ['3307', '88140', '64.50', '8 days 21:03:44'], ['3312', '88177', '412.00', '8 days 04:51:02'], ['3318', '90211', '18.99', '7 days 23:40:19']] }, foot: '(4 rows)', mark: [0, 1, 2] },
      after: [X.row([X.mark(t, 'RaviBot', 16), S('RaviBot  ', c(t.fg, 'font-weight: 600;')), S('The first three are past due and already shipped; I\'d hold them before the refunds go out.', c(t.fg))], [], K.f.prose + 'white-space: normal; margin-top: 8px; padding: 6px 10px; border-radius: 6px; background: ' + t.tone.agent.faint + ';')] }, { agents: true, first: true });
    var answers = K.a.plain([K.a.mline([S('15:41:02', c(t.mutedFg))])], [X.row([S('✓ ', c(t.green)), S('Allowed: Hold the three late orders', c(t.fg)), S('    ', ''), S('⊘ ', c(t.mutedFg)), S("Didn't run: Delete tmp_audit", c(t.mutedFg, 'text-decoration: line-through;'))], [], K.f.meta + 'padding: 2px 0;')]);
    var f3 = X.frame(t, { w: W2, h: 520, cap: 'annotate: a note under the result, highlighted rows; your answers', items: [note, answers, K.a.prompt({})] });
    var lineFrame = X.frame(t, { w: W2, h: 520, align: 'end', cap: 'The agent\'s next input; ask_to_run fills your prompt', items: [
      K.a.block(SC.mixedSession()[0], { agents: true, first: true }),
      agentLine(K, t, { text: "SELECT count(*) FROM refunds WHERE state = 'queued';", from: 'You, 09:12' }),
      cardItem(K, t, K.a.card({ tone: 'agent', head: [S('For you to run  ', c(t.fg)), S('Refunds by reason', c(t.fg, 'font-weight: 500;'))], lines: [[S('See which reasons drive the queue', c(t.mutedFg))], [S('RaviBot put it in your prompt below, name and all. Edit either; ↑ brings back what you had typed.', c(t.mutedFg, 'font-size: 12px;'))]], buttons: [X.btn(t, "Don't run"), X.btn(t, 'Run ↵', 'primary')] }), [K.a.mline([X.mark(t, 'RaviBot', 14), S('RaviBot', c(t.fg, 'font-weight: 500;'))]), K.a.mline([X.dot(t.ochre, true), S('Waiting for you', c(t.ochre))])]),
      K.a.prompt({ text: '-- Refunds by reason\nSELECT reason, count(*) FROM refunds GROUP BY reason ORDER BY 2 DESC;', waiting: true })] });
    return { kicker: 'Every state · the agent', title: 'Present, named, never shouting', sub: 'The agent\'s blue lives on its mark, its ❯ and its note. Its line and its ask sit above your prompt; your prompt keeps its own ❯ in ink.', w: 1600, h: 1260, frames: [strips, hdr, f3, lineFrame] };
  };

  /* ---------- states: writes and approvals ---------- */
  MAKE.writes = function (t) {
    var K = kits(t);
    var A = 'RaviBot';
    var sql = "UPDATE orders SET status = 'on_hold' WHERE id IN (88102, 88140, 88177);";
    var ml = [K.a.mline([X.mark(t, A, 14), S(A, c(t.fg, 'font-weight: 500;'))]), K.a.mline([X.dot(t.ochre, true), S('Waiting for you', c(t.ochre))])];
    var dryCard = K.a.card({ tone: 'muted', dashed: true, tags: [X.tag(t, 'Dry run', t.mutedFg, true)], head: [S('Try this write?  ', c(t.fg)), S('Hold the three late orders', c(t.fg, 'font-weight: 500;'))], headRight: [S('RaviBot asks before it writes on shop-dev', c(t.mutedFg, 'font-size: 12px; font-weight: 400;'))],
      fields: [['Why', 'Check what holding them would change'], ['Statement', sql, 'mono']], lines: [[S('Jnana runs it inside a transaction and rolls it back. Nothing changes in shop-dev.', c(t.mutedFg))]], foot: [S('RaviBot waits for your answer. Esc is Don\'t run.', c(t.mutedFg))], buttons: [X.btn(t, "Don't run"), X.btn(t, "Always allow RaviBot's dry runs"), X.btn(t, 'Dry run', 'primary')] });
    var realCard = K.a.card({ tone: 'warning', tags: [X.tag(t, 'Real run', t.ochre, false, true)], head: [S('Run this write?  ', c(t.fg)), S('Hold the three late orders', c(t.fg, 'font-weight: 500;'))], headRight: [S('RaviBot asks before it writes on shop-dev', c(t.mutedFg, 'font-size: 12px; font-weight: 400;'))],
      fields: [['Why', 'They are past due; holding stops shipping labels.'], ['Statement', sql, 'mono'], ['Dry run', [S('Would update 3 rows in orders: 88102, 88140, 88177.  ', c(t.fg)), S('Rolled back; nothing changed.', c(t.mutedFg)), X.btn(t, 'Hide the rows', 'ghost', 'height: 20px;')]], ['', [S('  id   │ status  → on_hold', c(t.fg, K.f.res))]], ['', [S(' 88102 │ shipped → on_hold', c(t.fg, K.f.res))]], ['Runs as', 'postgres on shop-dev, in its own transaction']],
      foot: [S('RaviBot waits for your answer. Esc is Don\'t run.', c(t.mutedFg))], buttons: [X.btn(t, 'Step 12'), X.btn(t, "Don't run"), X.btn(t, "Always allow RaviBot's edits"), X.btn(t, 'Allow', 'primary')] });
    var f1 = X.frame(t, { w: W2, h: 760, align: 'end', cap: 'Dry run ask, then the real run with its dry run\'s outcome', top: [K.a.strip({ sub: false, run: 'wait', code: 'code run c14', stopRun: true })], items: [agentLine(K, t, { text: sql, label: 'dry run' }), cardItem(K, t, dryCard, ml), agentLine(K, t, { text: sql, label: 'real run' }), cardItem(K, t, realCard, ml), K.a.prompt({})] });
    var prodCard = K.a.card({ tone: 'danger', tags: [X.tag(t, 'Real run', t.red, false, true)], head: [S('Run and commit on Production?  ', c(t.fg)), S('Close stale carts', c(t.fg, 'font-weight: 500;'))], headRight: [S('RaviBot asks before it writes on shop-prod', c(t.mutedFg, 'font-size: 12px; font-weight: 400;'))],
      fields: [['Why', 'Carts idle for 90 days are closed weekly'], ['Check', 'The statement has no WHERE clause on carts.'], ['Statement', "DELETE FROM carts;", 'mono'], ['Runs as', 'app on shop-prod, in its own transaction, committed in the same step'], ['Commits', 'Yes: it runs and commits in one step. No Commit bar after.'], ['Type', [S('shop-pro', c(t.fg, 'display: inline-block; width: 220px; padding: 2px 8px; border: 1px solid ' + t.primary + '; border-radius: 6px;')), S('|', c(t.fg))]]],
      foot: [S("Production asks every time, so Always allow is off here. Esc is Don't run.", c(t.mutedFg))], buttons: [X.btn(t, "Don't run"), X.btn(t, 'Always allow', 'disabled'), X.btn(t, 'Run and commit', 'disabled')] });
    var f2 = X.frame(t, { w: W2, h: 760, cap: 'Production: the typed name enables Run (still disabled here)', top: [K.a.header({ prod: true, agentMode: true, host: 'db.prod:5432' })], items: [agentLine(K, t, { text: 'DELETE FROM carts;', label: 'real run' }), cardItem(K, t, prodCard, ml), K.a.prompt({ prod: true })] });
    var f3 = X.frame(t, { w: W2, h: 520, cap: 'Outcomes: ran after your OK, always allowed, read only, dry run block', items: [
      K.a.block({ by: 'agent', agent: A, title: 'Hold the three late orders', ran: true, sql: sql, at: '15:43:01', ms: '3 ms', status: 'ok', result: { text: [[['UPDATE 3', 'm']]] }, prose: [['● Changed 3 rows in shop-dev after your OK.', 'ok']] }, { agents: true, first: true }),
      K.a.block({ by: 'agent', agent: A, title: 'Mark refunds sent', always: true, reason: 'Edits without asking · since 16:58', sql: "UPDATE refunds SET state = 'sent' WHERE id = 3301;", at: '17:01:12', ms: '2 ms', status: 'ok', result: { text: [[['UPDATE 1', 'm']]] }, prose: [['● Changed 1 row in shop-dev without asking.', 'ok']] }, { agents: true }),
      K.a.block({ by: 'agent', agent: 'Claude Code', title: 'Clean temp tables', sql: 'DROP TABLE tmp_audit;', at: '17:02:00', status: 'refused', result: { tone: 'warning', text: [[['Not run: Claude Code is read only on shop-dev.', '']]] } }, { agents: true }),
      K.a.prompt({})] });
    var f4 = X.frame(t, { w: W2, h: 520, cap: 'A dry run block: Jnana\'s lines marked, rolled back', items: SC.mixedSession().slice(4).map(function (b, i) { return K.a.block(b, { agents: true, first: i === 0 }); }).concat([K.a.prompt({})]) });
    return { kicker: 'Every state · writes and approvals', title: 'Allow, Don\'t run, typed name, Always allow', sub: 'Cards are the popover surface with a tone hairline (grey dashed for a dry run, ochre for a real run, red on Production); the tag says Dry run or Real run in words. Buttons as today: Allow is the kit primary, Production\'s is danger and disabled until the name is typed.', w: 1600, h: 1560, frames: [f1, f2, f3, f4] };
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
    var wait = X.frame(t, { w: W2, h: 360, align: 'end', cap: 'Waiting for your OK inside a code run', top: [K.a.strip({ sub: false, run: 'wait', code: 'code run c4', stopRun: true })], items: [agentLine(K, t, { text: "UPDATE orders SET status = 'on_hold' WHERE id IN (88102, 88140, 88177);", label: 'step 7' }),
      cardItem(K, t, K.a.card({ tone: 'warning', tags: [X.tag(t, 'Real run', t.ochre, false, true)], head: [S('Run this write?', c(t.fg))], fields: [['Why', 'Hold them before the refunds go out']], foot: [S('The code run waits at step 7. Esc is Don\'t run.', c(t.mutedFg))], buttons: [X.btn(t, 'Step 7'), X.btn(t, "Don't run"), X.btn(t, 'Allow', 'primary')] }), [K.a.mline([X.mark(t, A, 14), S(A, c(t.fg, 'font-weight: 500;'))])]), K.a.prompt({})] });
    return { kicker: 'Every state · code runs', title: 'Steps, saved code, waiting, stopped', sub: 'c4 · step N in the margin is the step\'s button (ShowStep). The strip keeps Running code, Waiting for your OK, completed and stopped, with Stop code run.', w: 1600, h: 1260, frames: [f1, f2, wait, del] };
  };

  /* Board heights, measured from the rendered content (+ 40 px foot), so each board's frame matches its canvas size. */
  var H = { plan: 1200, agentHeavy: 1680, solo: 1680, mixed: 1560, anatomy: 1720, tokens: 1260, behaviour: 1400, motion: 2000, entry: 1080, syntax: 1540, complete: 1400, suggest: 1160, results: 940, types: 1640, shapes: 1600, commands: 1660, blocks: 1220, txn: 1300, errors: 1200, agent: 1100, writes: 1640, coderun: 1340 };
  window.BOARDS = { make: function (name, t) { var fn = MAKE[name]; if (!fn) throw new Error('No board ' + name); var b = fn(t); if (H[name]) b.h = H[name]; return b; }, names: Object.keys(MAKE), heights: H };
})();
