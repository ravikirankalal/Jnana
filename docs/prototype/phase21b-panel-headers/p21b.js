/* Jnana phase 21b: panel headers. The boards, built on the phase 21 lib (lib/ is phase 21's own: window.P21 and window.TERM).
   Content is QA's data of 14 Dec (Maria, a MariaDB connection on Staging; agent Qa3Bot). Only the approved design is drawn
   (the user, 14 Dec: no before frames, no rejected variants); the dbBefore / scBefore / cnBefore builders and the repeat
   tags are unused, kept only as a record of the code as built. */
(function () {
  var X = window.TERM, J = window.JN, S = X.S, c = X.c, row = X.row, P = window.P21;
  var W1 = 1504, W2 = 732, W3 = 474;

  /* Icons the app uses here that phase 21's set lacks (Lucide, 24 grid; crates/ui/src/icons.rs: Filter = ListFilter,
     GroupSort = ArrowDownWideNarrow, Refresh = RotateCw, Hold = Link, NewGroup = FolderPlus). */
  Object.assign(window.JNICONS, {
    'list-filter': 'M3 6h18 M7 12h10 M10 18h4',
    'rotate-cw': 'M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8 M21 3v5h-5',
    'arrow-down-wide-narrow': 'M3 16l4 4 4-4 M7 20V4 M11 4h10 M11 8h7 M11 12h4',
    'link': 'M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71 M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71',
    'folder-plus': 'M12 10v6 M9 13h6 M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z'
  });
  /* The MariaDB seal (crates/ui/assets/icons/engines/mariadb.svg) in its engine colour (icons.rs engine_color). */
  var SEAL = 'M23.157 4.412c-.676.284-.79.31-1.673.372-.65.045-.757.057-1.212.209-.75.246-1.395.75-2.02 1.59-.296.398-1.249 1.913-1.249 1.988 0 .057-.65.998-.915 1.32-.574.713-1.08 1.079-2.14 1.59-.77.36-1.224.524-4.102 1.477-1.073.353-2.133.738-2.367.864-.852.449-1.515 1.036-2.203 1.938-1.003 1.32-.972 1.313-3.042.947a12.264 12.264 0 00-.675-.063c-.644-.05-1.023.044-1.332.334L0 17.193l.177.088c.094.05.353.234.561.398.215.17.461.347.55.391.088.044.17.088.183.101.012.013-.089.17-.228.353-.435.581-.593.871-.574 1.048.019.164.032.17.43.17.517-.006.826-.056 1.261-.208.65-.233 2.058-.94 2.784-1.4.776-.5 1.717-.998 1.956-1.042.082-.02.354-.07.594-.114.58-.107 1.464-.095 2.587.05.108.013.373.045.6.064.227.025.43.057.454.076.026.012.474.037.998.056.934.026 1.104.007 1.3-.189.126-.133.385-.631.498-.985.209-.643.417-.921.366-.492-.113.966-.322 1.692-.713 2.411-.259.499-.663 1.092-.934 1.395-.322.347-.315.36.088.315.619-.063 1.471-.397 2.096-.82.827-.562 1.647-1.691 2.19-3.03.107-.27.22-.22.183.083-.013.094-.038.315-.057.498l-.031.328.353-.202c.833-.48 1.414-1.262 2.127-2.884.227-.518.877-2.922 1.073-3.976a9.64 9.64 0 01.271-1.042c.127-.429.196-.555.48-.858.183-.19.625-.555.978-.808.72-.505.953-.75 1.187-1.205.208-.417.284-1.13.132-1.357-.132-.202-.284-.196-.763.006Z';
  function seal(t, size, s) { return { t: '', s: 'display: inline-block; flex: none; width: ' + size + 'px; height: ' + size + 'px; vertical-align: middle;' + (s || ''), svg: true, vb: '0 0 24 24', paths: [{ d: SEAL, f: t.dark ? '#D58C6E' : '#A9634A', st: 'none', sw: 0 }] }; }

  /* ---------- the kit for one theme: the pieces every board draws with ---------- */
  function K(t) {
    var k = {};
    var m12 = 'font: 400 12px/18px ' + t.sans + ';', m13 = 'font: 400 13px/20px ' + t.sans + ';';
    var HOV = t.dark ? '#262A32' : '#E2E2DB';
    k.m12 = m12;
    k.txt = function (x, col, f) { return S(x, c(col || t.fg, (f || m12) + 'white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0;')); };
    k.fix = function (x, col, f) { return S(x, c(col || t.fg, (f || m12) + 'white-space: nowrap; flex: none;')); };
    k.icon = function (n, size, col, s) { return P.ico(n, size, col || t.mutedFg, { s: 'flex: none;' + (s || '') }); };
    /* A kit ghost small icon button (Button::new().ghost().small().icon(..)): 16 px glyph in a 26 px box. */
    k.ib = function (n, col) { return P.ib(t, n, { size: 16, box: 26, col: col || t.fg }); };
    /* A kit outline xsmall button. */
    k.outline = function (label) { return S(label, 'display: inline-flex; flex: none; align-items: center; height: 24px; box-sizing: border-box; padding: 0 9px; border: 1px solid ' + t.border + '; border-radius: 6px; font: 500 12px/1 ' + t.sans + '; color: ' + t.fg + '; background: ' + t.bg + '; white-space: nowrap;'); };
    /* The canvas's one bold mark: a repeat, tagged in place (dashed ring, numbered disc). Ink only, so it never reads as a state. */
    k.rep = function (sp) { var x = Object.assign({}, sp); x.s = (x.s || '') + 'outline: 1.5px dashed ' + J.alpha(t.fg, 0.8) + '; outline-offset: 2px; border-radius: 3px;'; return x; };
    k.tag = function (n) { return S(String(n), 'display: inline-flex; flex: none; align-items: center; justify-content: center; width: 16px; height: 16px; border-radius: 50%; background: ' + t.fg + '; color: ' + t.bg + '; font: 700 10px/16px ' + t.sans + '; margin-left: 2px;'); };
    k.tagged = function (spans, n, on) { return on ? spans.map(k.rep).concat([k.tag(n)]) : spans; };

    /* ---------- the connection header (header_ui.rs): the one place that names the connection ---------- */
    /* st: { agent, wait, txn, down, failed, narrow, panelAgent (the after rule: the Agent panel is open, so line 2 leaves the agent to it) } */
    k.header = function (st) {
      st = st || {};
      var nar = st.narrow;
      /* st.shop (AGL7, AGL8): the Shop connection (PostgreSQL, no environment tag, as in the switcher). */
      var L1 = st.shop ? [P.ico('postgres', 16, P.PG(t)), k.txt('Shop', t.fg, 'font: 600 13px/20px ' + t.sans + ';')]
        : [seal(t, 16), k.txt('Maria', t.fg, 'font: 600 13px/20px ' + t.sans + ';'), k.fix(nar ? 'Stg' : 'Staging', t.ochre, 'font: 500 12px/20px ' + t.sans + ';')];
      var R1 = [P.ib(t, 'chevron-down', { size: 14, box: 22, col: t.mutedFg })];
      var L2 = [], R2 = [];
      var agent = st.agent && !st.panelAgent;
      var dot = S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; background: ' + t.green + ';');
      var who = function () { var a = [k.icon('bot', 14, t.primary)]; if (!nar) a.push(k.fix('Qa3Bot', t.primary, 'font: 600 12px/18px ' + t.sans + ';')); return a; };
      if (st.down) { L2.push(S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; box-sizing: border-box; border: 1.5px solid ' + t.mutedFg + ';'), k.txt('Not connected', t.mutedFg)); R2.push(k.outline('Connect')); }
      else if (st.failed) { L2.push(k.icon('x', 12, t.red, ''), k.txt(nar ? 'Can’t connect' : 'Can’t connect: access denied', t.red)); R2.push(k.outline('Retry')); }
      else if (st.wait) { var b = X.pause(t); b.s += 'margin-right: 0;'; L2.push(b, k.fix(nar ? 'Waiting' : 'Waiting for you', t.ochre, 'font: 500 12px/18px ' + t.sans + ';')); if (agent) L2 = L2.concat(who()); }
      else if (st.txn) { L2.push(P.ring(t), k.fix(nar ? 'Txn open 2:14' : 'Transaction open 2:14', t.ochre, 'font: 500 12px/18px ' + t.sans + ';')); if (agent) L2 = L2.concat(who()); }
      else if (agent) { L2.push(dot, k.fix('Connected', t.mutedFg), k.fix('·', t.mutedFg)); L2 = L2.concat(who()); if (!nar) R2.push(k.fix('Release…', t.fg, 'font: 500 12px/18px ' + t.sans + ';')); }
      else { L2.push(dot, k.txt(st.shop ? 'localhost:5432/shop' : '127.0.0.1:3306/shop', t.mutedFg)); }
      return [row(L1, R1, 'display: flex; align-items: center; gap: 8px; overflow: hidden; min-width: 0;', '', 'align-items: center; padding: 10px 8px 0 14px;'),
        row(L2, R2, 'display: flex; align-items: center; gap: 6px; overflow: hidden; min-width: 0;', 'display: flex; align-items: center;', 'align-items: center; min-height: 24px; padding: 2px 10px 8px 14px; border-bottom: 1px solid ' + t.border + ';')];
    };

    /* ---------- panel rows ---------- */
    var BAR = 'align-items: center; height: 32px; box-sizing: border-box; border-bottom: 1px solid ' + t.border + ';';
    k.titleBar = function (L, R) { return row(L, R, 'display: flex; align-items: baseline; gap: 6px; overflow: hidden; min-width: 0;', 'display: flex; align-items: center; gap: 0;', BAR + 'padding: 0 4px 0 12px; gap: 8px;'); };
    /* The filter field (kit Input, small, cleanable, Filter icon prefix). */
    k.field = function (ph, o) {
      o = o || {};
      /* o.xs: the kit Input's xsmall size (20 px), for the Agent panel's hold line. */
      var hh = o.xs ? 20 : 24;
      var f = S(o.val || ph, c(o.val ? t.fg : t.mutedFg, 'position: relative; display: inline-block; flex: 1; min-width: 0; height: ' + hh + 'px; box-sizing: border-box; padding: 0 8px 0 ' + (o.xs ? 24 : 27) + 'px; border: 1px solid ' + (o.focus ? t.primary : t.border) + '; border-radius: ' + (o.xs ? 5 : 6) + 'px; background: ' + (o.off ? 'transparent' : t.bg) + '; font: 400 ' + (o.xs ? '12px' : '12.5px') + '/' + (hh - 2) + 'px ' + t.sans + '; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;' + (o.off ? 'opacity: 0.55;' : '')));
      f.inner = P.ico('list-filter', o.xs ? 12 : 14, t.mutedFg, { s: 'position: absolute; left: ' + (o.xs ? 6 : 7) + 'px; top: ' + (o.xs ? 3 : 4) + 'px;' });
      return f;
    };
    /* A filter row: the field, then the panel's own buttons (before: only Group and sort; after: every panel action). */
    /* o.label (option A, chosen by the user, 14 Dec, with one change): the panel's name opens the row
       and the filter rests as a Filter icon button, at every width. o.open (a string, '' for just
       opened): the field shows over the name, focused; Esc or clearing it folds it back; while it holds
       text it stays open, so a filtered list always shows its filter. o.off: the icon rests disabled. */
    k.filterRow = function (ph, R, o) {
      o = o || {};
      var L = [], closed = o.label && o.open == null;
      /* The name gives way last but can still end in "…" (Connections at 188 px, beside four buttons). */
      /* o.head (H1, the user's comment, 14 Dec: "make it look like a header"): header treatment, not
         an icon: the row on the chrome surface (title_bar, as the tab bar and the rail), the name a
         step up (14 px 600, foreground), the hairline under it. */
      if (closed) {
        L.push(S(o.label, c(t.fg, 'flex: 0 1 auto; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font: 600 ' + (o.head ? '14px' : '13px') + '/20px ' + t.sans + '; margin: 0 4px;')));
        L.push(S('', 'flex: 1;'));
        R = [k.ib('list-filter', o.off ? t.mutedFg : undefined)].concat(R || []);
      /* The one blue-line rule (the user, 14 Dec): the kit Input's focus ring (primary border) shows only on a
         filter field with keyboard focus; o.blur = the field holds text but focus is in the list (plain border). */
      } else L.push(k.field(ph, o.label ? { val: o.open, focus: !o.blur } : o));
      return row(L, R || [], 'display: flex; align-items: center; min-width: 0; overflow: ' + (closed ? 'hidden' : 'visible') + ';', 'display: flex; align-items: center; gap: 0;', BAR + 'padding: 0 4px 0 8px; gap: 4px;' + (o.head ? 'background: ' + t.chrome + ';' : '')); };
    k.item = function (L, R, o) { o = o || {}; return row(L, R || [], 'display: flex; align-items: center; gap: 6px; overflow: hidden; min-width: 0;', 'display: flex; align-items: center; gap: 6px;', 'align-items: center; height: 26px; padding: 0 10px 0 ' + (o.pad || 8) + 'px; margin: 0 6px; border-radius: 6px;' + (o.sel ? 'background: ' + t.sel + ';' : '')); };
    k.note = function (x, o) { o = o || {}; return row([S(x, c(o.col || t.mutedFg, (o.f || m12)))], o.r || [], 'white-space: normal;', 'display: flex; align-items: center; gap: 6px;', 'padding: ' + (o.pad || '8px 14px') + ';'); };

    /* Database (workspace.rs render_sidebar + explorer lib.rs render). */
    k.dbTree = function (o) {
      o = o || {};
      var pick = [k.fix('shop', t.mutedFg, 'font: 500 13px/20px ' + t.sans + ';'), k.icon('chevron-down', 12)];
      var tabs = [['customers', '≈ 20k'], ['jnana_sessions', '≈ 2'], ['jnana_tt', '≈ 1'], ['orders', '≈ 100k']];
      if (o.q) tabs = tabs.filter(function (x) { return x[0].indexOf(o.q) >= 0; });
      var cnt = o.q ? (o.narrow ? tabs.length + '/4' : tabs.length + ' of 4') : (o.narrow ? '4' : '4 objects');
      var rows = [row(k.tagged(pick.slice(0, 1), 2, o.tags).concat(pick.slice(1)), [k.fix(cnt, t.mutedFg)], 'display: flex; align-items: center; gap: 4px;', 'display: flex;', 'align-items: center; padding: 10px 12px 4px 14px;')];
      tabs.forEach(function (x) {
        /* o.leaf (the user's comment, 14 Dec: "Tables should not be expandable"): no caret; the
           caret's 12 px column stays empty, as the tree draws a leaf, so the icons keep their place. */
        rows.push(k.item([o.leaf ? S('', 'display: inline-block; flex: none; width: 12px;') : k.icon('chevron-right', 12), k.icon('table', 14), k.txt(x[0], t.fg, m13)], [k.fix(x[1], t.mutedFg)]));
      });
      return rows;
    };
    k.dbBefore = function (o) {
      o = o || {};
      var title = [k.fix('Database', t.fg, 'font: 500 14px/20px ' + t.sans + ';')].concat(k.tagged([seal(t, 12, 'align-self: center;'), k.txt('Maria', t.mutedFg)], 1, o.tags));
      return [k.titleBar(title, [k.ib('rotate-cw')]), k.filterRow(o.narrow ? 'Filter, or ? to se…' : 'Filter, or ? to search', [k.ib('arrow-down-wide-narrow')])].concat(k.dbTree(o));
    };
    k.dbAfter = function (o) {
      o = o || {};
      return [k.filterRow(o.narrow ? 'Filter tables' : 'Filter, or ? to search', [k.ib('arrow-down-wide-narrow'), k.ib('rotate-cw')], { label: 'Database', open: o.open, blur: o.blur, head: o.head !== false })].concat(k.dbTree({ narrow: o.narrow, q: o.open, leaf: true }));
    };

    /* Scripts (scripts view.rs render_header, render_filter, render_root). */
    k.scTree = function (o, after) {
      o = o || {};
      var lab = after ? 'q2docs' : 'Maria', path = after ? (o.narrow ? '…/p21' : '/private/tm…d/p21') : (o.narrow ? '…/q2docs' : '/private/tm…d/p21/q2docs');
      var L = k.tagged([k.fix(lab, t.mutedFg, 'font: 500 13px/20px ' + t.sans + ';')], 3, o.tags && !after).concat([k.icon('chevron-down', 12)]);
      var rows = [row(L, [k.txt(path, t.mutedFg)], 'display: flex; align-items: center; gap: 4px; flex: 1;', 'display: flex; flex: 0 1 auto; justify-content: flex-end; min-width: 0; overflow: hidden;', 'align-items: center; padding: 10px 12px 4px 14px;')];
      rows.push(k.item([k.icon('chevron-right', 12), k.icon('file-text', 14, P.khue(t, 'file', true)), k.txt('Query 3.sql', t.fg, m13)], [S('', 'display: inline-block; width: 7px; height: 7px; border-radius: 50%; background: ' + t.primary + ';')], { sel: true }));
      return rows;
    };
    k.scBefore = function (o) {
      o = o || {};
      var title = [k.fix('Scripts', t.fg, 'font: 500 14px/20px ' + t.sans + ';')].concat(k.tagged([k.txt('Maria', t.mutedFg)], 1, o.tags));
      return [k.titleBar(title, [k.ib('plus'), k.ib('rotate-cw')]), k.filterRow(o.narrow ? 'Filter files and q…' : 'Filter files and queries')].concat(k.scTree(o, false));
    };
    k.scAfter = function (o) {
      o = o || {};
      return [k.filterRow(o.narrow ? 'Filter scripts' : 'Filter files and queries', [k.ib('plus'), k.ib('rotate-cw')], { label: 'Scripts', open: o.open, blur: o.blur, head: true })].concat(k.scTree(o, true));
    };

    /* Connections (explorer connections.rs render_header, its filter, the Open and All sections). */
    k.cnList = function (o) {
      o = o || {};
      var sec = function (x, n) { return row([k.fix(x, t.fg, 'font: 600 12px/18px ' + t.sans + ';')], [k.fix(n, t.mutedFg)], 'display: flex;', 'display: flex; align-items: center; gap: 2px;', 'align-items: center; padding: 10px 12px 4px 14px;'); };
      var pg = P.ico('postgres', 14, P.PG(t)), orc = S('', 'display: inline-block; flex: none; width: 14px; height: 9px; box-sizing: border-box; border: 1.75px solid ' + t.red + '; border-radius: 50%;');
      var dot = S('', 'display: inline-block; flex: none; width: 5px; height: 5px; border-radius: 50%; background: ' + t.green + ';');
      var conn = function (mark, name, word, right, cur) { var L = [mark, k.txt(name, t.fg, m13)]; if (cur) L.unshift(dot); if (word) L.push(k.fix(word, t.ochre)); return k.item(L, right || [], { pad: 18 }); };
      /* Filtered ("mar"): only the matching connection, under each section, the counts as "1 of 4". */
      if (o.q) return [sec('Open', o.narrow ? '1/2' : '1 of 2'),
        conn(seal(t, 14), 'Maria', o.narrow ? 'Stg' : 'Staging', o.narrow ? [k.fix('3', t.mutedFg)] : [k.fix('this tab', t.primary), k.fix('3 tabs', t.mutedFg)], true),
        sec('All connections', o.narrow ? '1/4' : '1 of 4'), conn(seal(t, 14), 'Maria', o.narrow ? 'Stg' : 'Staging', [], true)];
      return [sec('Open', o.narrow ? '5' : '5 tabs'),
        conn(pg, 'Shop', null, [k.fix(o.narrow ? '2' : '2 tabs', t.mutedFg)]),
        conn(seal(t, 14), 'Maria', o.narrow ? 'Stg' : 'Staging', o.narrow ? [k.fix('3', t.mutedFg)] : [k.fix('this tab', t.primary), k.fix('3 tabs', t.mutedFg)], true),
        sec('All connections', '4'),
        conn(pg, 'Shop'), conn(seal(t, 14), 'Maria', o.narrow ? 'Stg' : 'Staging', [], true), conn(orc, 'Orcl')];
    };
    k.cnBefore = function (o) {
      o = o || {};
      var title = [k.fix('Connections', t.fg, 'font: 600 14px/20px ' + t.sans + ';')].concat(k.tagged([k.fix('4', t.mutedFg)], 7, o.tags));
      return [k.titleBar(title, [k.ib('plus'), k.ib('folder-plus'), k.ib('rotate-cw')]), k.filterRow(o.narrow ? 'Filter connecti…' : 'Filter connections and groups')].concat(k.cnList(o));
    };
    k.cnAfter = function (o) {
      o = o || {};
      return [k.filterRow(o.narrow ? 'Filter' : 'Filter connections and groups', [k.ib('plus'), k.ib('folder-plus'), k.ib('rotate-cw')], { label: 'Connections', open: o.open, blur: o.blur, head: true })].concat(k.cnList({ narrow: o.narrow, q: o.open }));
    };

    /* Agent (agent_status_ui.rs render_agent_header, agent_ui.rs render_agent_page). o: { wait, txn, narrow, tags, after } */
    k.agent = function (o) {
      o = o || {};
      var A = o.after, tg = o.tags && !A, rows = [];
      var name = [k.icon('bot', 16, t.primary), k.fix('Qa3Bot', t.fg, 'font: 600 14px/20px ' + t.sans + ';')];
      var word;
      if (o.wait) { var b = X.pause(t); b.s += 'margin-right: 0;'; word = A ? [] : k.tagged([b, k.fix(o.narrow ? 'Waiting' : 'Waiting for you', t.ochre, 'font: 500 12px/18px ' + t.sans + ';')], 4, tg); }
      else word = [S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; background: ' + t.green + ';'), k.fix('Active', t.fg)];
      /* After (the user's comments, 14 Dec): the hold folds into the title, as a muted next line,
         "since 16:02 · 1 terminal"; Release… moves into the title's ⋯ menu. No Holds row. */
      var more = P.ib(t, 'ellipsis', { size: 16, box: 24, col: t.fg });
      if (A && o.menuOpen) more.s += 'background: ' + HOV + '; border-radius: 5px;';
      /* o.head: the H1 header treatment (chrome surface) over the title section, as the list panels. */
      var HB = (A && o.head !== false) ?'background: ' + t.chrome + ';' : '';
      rows.push(row(k.tagged(name, 3, tg).concat(word), [more], 'display: flex; align-items: center; gap: 6px; overflow: hidden; min-width: 0;', 'display: flex; align-items: center;', 'align-items: center; height: 34px; box-sizing: border-box; padding: 0 6px 0 12px;' + HB));
      /* The hold, on the next line under the name (the user's comment, 14 Dec), muted. */
      /* The list's Filter sits at the hold line's right end (the user's comment, 14 Dec: "a new line
         is not required"): a 20 px ghost xsmall button (14 px icon), so the line stays 20 px. Open
         (o.q, Filter or ⌘F): a 20 px xsmall field takes the hold text's place on the same line (the
         hold text hides until Esc or clearing; with text it stays), and the line's end says how many
         steps match, muted, where the button was. */
      var fN = o.wait ? 4 : 3;
      var evAll = [o.narrow ? 'Allow Qa3Bot' : 'Waiting for you to allow Qa3Bot', 'Qa3Bot connected', o.narrow ? 'QA: panel headers' : 'QA: panel headers with an agent'];
      var fM = o.q ? evAll.filter(function (x) { return x.toLowerCase().indexOf(o.q.toLowerCase()) >= 0; }).length : 0;
      var fBtn = P.ib(t, 'list-filter', { size: 14, box: 20, col: t.fg });
      var holdL = o.q != null ? [k.field(o.narrow ? 'Filter steps' : 'Filter steps, SQL, status', { val: o.q, focus: !o.blur, xs: true })] : [S(o.narrow ? 'since 16:02' : 'since 16:02 · 1 terminal', c(t.mutedFg, m12 + 'line-height: 20px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0;'))];
      var holdR = o.q ? [k.fix(o.narrow ? fM + '/' + fN : fM + ' of ' + fN, t.mutedFg, m12 + 'line-height: 20px;')] : o.q != null ? [] : [fBtn];
      if (A) rows.push(row(holdL, holdR, 'display: flex; align-items: center; flex: 1; min-width: 0; overflow: ' + (o.q != null ? 'visible' : 'hidden') + ';', 'display: flex; align-items: center; gap: 4px; margin-left: 6px;', 'align-items: center; height: 20px; box-sizing: content-box; padding: 0 8px ' + (o.txn ? '4px' : '6px') + ' 34px; margin-top: -6px;' + HB));
      /* A transaction open: what it changed stays in the same section, one muted line under the name
         (line 2 keeps how long: "Transaction open 2:14"). */
      if (A && o.txn) rows.push(row([S('Holds a transaction open: UPDATE, 14 rows', c(t.ochre, m12 + 'white-space: normal; min-width: 0;'))], [], 'display: flex; min-width: 0;', 'display: none;', 'padding: 0 10px 8px 34px; margin-top: -6px;' + HB));
      var subTxt = o.txn ? '1 terminal, a transaction open (UPDATE, 14 rows)' : '1 terminal';
      if (!A) {
        rows.push(row([k.icon('link', 14, t.mutedFg, 'margin: 0 4px 0 2px;')].concat(k.tagged([k.txt(o.narrow ? 'Holds Ma…' : 'Holds Maria', t.fg, m13 + 'font-size: 14px;')], 5, tg)), k.tagged([k.outline('Release…')], 6, tg), 'display: flex; align-items: center; gap: 6px; overflow: hidden; min-width: 0;', 'display: flex; align-items: center; gap: 2px;', 'align-items: center; padding: 8px 10px 0 12px; border-top: 1px solid ' + t.border + '; margin: 0 8px 0 0;'));
        rows.push(k.note('since 16:02 · ' + subTxt, { pad: '0 10px 10px 36px' }));
      }
      /* The run line goes in the after (the user, 14 Dec: Stop code run is not required here; the
         words repeat line 2 and the tab's prompt). Before: the words tagged 8, Stop tagged 9. */
      if (o.wait && !o.after) { var b2 = X.pause(t); b2.s += 'margin-right: 0;'; var rw = k.txt(o.narrow ? 'Your OK · c5' : 'Waiting for your OK · c5', t.ochre, 'font: 500 12px/18px ' + t.sans + ';'), rs = k.outline(o.narrow ? 'Stop' : 'Stop code run'); var t8 = k.tag(8); rows.push(row(o.tags ? [t8, b2, k.rep(rw)] : [b2, rw], o.tags ? [k.rep(rs), k.tag(9)] : [rs], 'display: flex; align-items: center; gap: 6px; overflow: hidden; min-width: 0;', 'display: flex; align-items: center;', 'align-items: center; height: 32px; box-sizing: border-box; padding: 0 10px 0 12px;')); }
      var segs = [];
      var pill = function (x, on, n, col) { var sp = S(x + (n ? '  ' : ''), c(on ? t.fg : t.mutedFg, m12 + 'font-weight: ' + (on ? 600 : 400) + '; flex: none; padding: 3px 8px; border-radius: 5px;' + (on ? 'background: ' + HOV + ';' : ''))); if (n) sp.inner = S(n, c(col || t.mutedFg, 'font-weight: 600;')); return sp; };
      segs.push(pill('All', true, o.wait ? '4' : '3'), pill('Needs you', false, o.wait ? '1' : '', t.ochre));
      if (o.narrow) segs.push(k.icon('chevron-down', 12)); else segs.push(pill('Changes'), pill('Problems'));
      /* The filter tabs go in the after (the user's comment, 14 Dec: "no need for these filter tabs");
         the list follows the title section under one hairline, always All. */
      if (!A) rows.push(row(segs, [], 'display: flex; align-items: center; gap: 2px;', 'display: none;', 'align-items: center; padding: 6px 8px 8px 8px; border-top: 1px solid ' + t.border + '; border-bottom: 1px solid ' + t.border + ';'));
      /* The list's filter lives on the hold line (above); the list follows under one hairline. */
      var ev = function (icon, x, at, dim, first) { return row([icon, k.txt(x, dim ? t.mutedFg : t.fg, 'font: ' + (dim ? 400 : 600) + ' 13px/20px ' + t.sans + ';')], [k.fix(at, t.mutedFg)], 'display: flex; align-items: center; gap: 6px; overflow: hidden; min-width: 0;', 'display: flex;', 'align-items: center; padding: 8px 10px 8px 12px; border-bottom: 1px solid ' + t.border + ';' + (first ? 'border-top: 1px solid ' + t.border + ';' : '')); };
      var evs = [[k.icon('bot', 14, t.primary), o.narrow ? 'Allow Qa3Bot' : 'Waiting for you to allow Qa3Bot', '16:02:42'],
        [k.icon('bot', 14, t.primary), 'Qa3Bot connected', '16:02:54', true],
        [X.codeMark(t, 14), o.narrow ? 'QA: panel headers' : 'QA: panel headers with an agent', '16:02:42']];
      if (A && o.q) evs = evs.filter(function (e) { return e[1].toLowerCase().indexOf(o.q.toLowerCase()) >= 0; });
      evs.forEach(function (e, i) { rows.push(ev(e[0], e[1], e[2], e[3], A && i === 0)); });
      return rows;
    };

    /* Connection problems in the Database panel's body (explorer lib.rs render_body, render_connection_problem). */
    k.dbDown = function (A) {
      var rows = A ? [k.filterRow('Filter, or ? to search', [k.ib('arrow-down-wide-narrow', t.mutedFg)], { off: true, label: 'Database', head: true })] : [k.titleBar([k.fix('Database', t.fg, 'font: 500 14px/20px ' + t.sans + ';'), seal(t, 12, 'align-self: center;'), k.txt('Maria', t.mutedFg)], []), k.filterRow('Filter, or ? to search', [k.ib('arrow-down-wide-narrow')])];
      if (A) rows.push(k.note('Tables show here once connected.', { pad: '12px 14px' }));
      else { rows.push(k.note('Not connected', { pad: '12px 14px 6px', f: m13 })); rows.push(row([k.outline('Connect')], [], '', '', 'padding: 0 14px;')); }
      return rows;
    };
    k.dbFailed = function (A) {
      var rows = A ? [k.filterRow('Filter, or ? to search', [k.ib('arrow-down-wide-narrow', t.mutedFg)], { off: true, label: 'Database', head: true })] : [k.titleBar([k.fix('Database', t.fg, 'font: 500 14px/20px ' + t.sans + ';'), seal(t, 12, 'align-self: center;'), k.txt('Maria', t.mutedFg)], []), k.filterRow('Filter, or ? to search', [k.ib('arrow-down-wide-narrow')])];
      if (!A) rows.push(row([S('', 'display: inline-block; flex: none; width: 8px; height: 8px; border-radius: 50%; background: ' + t.red + ';'), k.fix('Can’t connect', t.red, m13)], [], 'display: flex; align-items: center; gap: 8px;', '', 'padding: 12px 14px 2px;'));
      rows.push(k.note('Access denied: the server refused the password.', { pad: (A ? '12px' : '4px') + ' 14px 2px', col: t.fg, f: m13 }));
      rows.push(k.note('Tried 127.0.0.1:3306, 16:01', { pad: '0 14px 8px' }));
      rows.push(row([k.outline('Try again'), k.outline('Enter password…')], [], 'display: flex; gap: 6px;', '', 'padding: 0 14px 6px;'));
      rows.push(row([k.outline('Edit connection…')], [], 'display: flex;', '', 'padding: 0 14px 8px;'));
      rows.push(k.note('Check the user’s password in the connection, or ask for a new one.', { pad: '0 14px 10px' }));
      return rows;
    };

    /* ---------- a whole window: the one bar, the rail, the left panel under the header, the status bar ---------- */
    k.tabs = function (o) {
      o = o || {};
      return [{ kind: 'scratch', title: 'Maria scratch', close: 'none', iconOnly: true, c: 'stg' },
        { kind: 'file', title: 'Query 3.sql', c: 'stg', active: o.front !== 'term', tw: 120 },
        /* o.noBot (AGL5: no agent has connected): the terminal is yours, Terminal 1. */
        o.noBot ? { kind: 'terminal', title: 'Terminal 1', c: 'stg', active: false, tw: 110 }
        : { kind: 'terminal', title: 'Qa3Bot · Terminal', agent: true, c: 'stg', active: o.front === 'term', state: o.wait ? 'wait' : undefined, tw: 130, iconOnly: o.narrow && o.front !== 'term' }];
    };
    k.win = function (o) {
      var TOP = 39, panW = o.panW || 320, SB = 26;
      var top = [P.oneBar(t, k.tabs(o), { count: 3, compact: o.compact !== false })];
      /* o.noBot: no Agent icon on the rail; o.botCol: its colour (AGL: grey once no agent is connected). */
      var icons = o.noBot ? ['plug', 'database', 'file-text'] : ['plug', 'database', 'file-text', 'bot'];
      var rail = { s: 'position: absolute; left: 0; top: ' + TOP + 'px; bottom: ' + SB + 'px; width: 44px; box-sizing: border-box; padding-top: 6px; background: ' + t.chrome + '; box-shadow: inset -1px 0 0 ' + t.border + ';',
        rows: icons.map(function (n, i) { var on = i === o.railSel; return row([P.ico(n, 18, n === 'bot' ? (o.botCol || t.primary) : (on ? t.fg : t.mutedFg), { s: 'padding: 9px; border-radius: 6px;' + (on ? 'background: ' + HOV + ';' : '') })], [], 'display: flex; justify-content: center;', 'display: none;', 'gap: 0; justify-content: center; margin-bottom: 2px;'); }) };
      var pan = { s: 'position: absolute; left: 44px; top: ' + TOP + 'px; bottom: ' + SB + 'px; width: ' + panW + 'px; box-sizing: border-box; background: ' + P.WASH(t) + '; border-right: 1px solid ' + t.border + '; overflow: hidden;', rows: k.header(o.st).concat(o.panel) };
      /* o.sbR: the status bar's right end (the agent pill); o.sbLine: its top line in the accent while an agent is connected. */
      var sb = { s: 'position: absolute; left: 0; right: 0; bottom: 0; height: 26px; box-sizing: border-box; padding: 0 12px; background: ' + t.chrome + '; border-top: 1px solid ' + (o.sbLine ? t.primary : t.border) + '; display: flex; align-items: center;', rows: [row([S('MariaDB · Maria · shop', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))], o.sbR || [], '', 'display: flex; align-items: center; gap: 6px;', 'flex: 1; align-items: center;')] };
      var M = 'font: 400 12.5px/21px ' + t.mono + '; white-space: pre;';
      var body = (o.front === 'term'
        ? [['maria> ', 'UPDATE orders SET status = \'shipped\''], ['    -> ', 'WHERE id IN (10482, 10485);'], ['', 'Query OK, 2 rows affected']]
        : [['', 'SELECT id, status, total'], ['', 'FROM orders'], ['', 'WHERE status = \'pending\';']]).map(function (x) { return row([S(x[0], c(t.mutedFg, M)), S(x[1], c(t.fg, M))], [], 'display: flex;', 'display: none;', 'gap: 0;'); });
      var items = [{ s: 'padding: 18px 20px 18px ' + (44 + panW + 22) + 'px;', ms: 'display: none;', m: [], bs: 'flex: 1;', rows: body }];
      return X.frame(t, { w: o.w || W2, h: o.h || 470, noTab: true, cap: o.cap, note: o.note, top: top, items: items, ov: [rail, pan, sb] });
    };
    /* The left panel alone, magnified: the header and the panel's rows on the sidebar ground. */
    k.zoom = function (o) {
      var w = o.panW || 300, z = o.z || 1.45;
      return X.sheet(t, { w: o.w || W3, h: o.h || 440, noTab: true, cap: o.cap, note: o.note, items: [{ s: 'padding: 16px;', ms: 'display: none;', m: [], bs: 'width: ' + w + 'px; zoom: ' + z + '; background: ' + P.WASH(t) + '; border: 1px solid ' + t.border + '; border-radius: 4px; overflow: hidden;', rows: k.header(o.st).concat(o.panel) }] });
    };
    return k;
  }

  /* ---------- boards ---------- */
  var MAKE = {};

  MAKE.plan = function (t) {
    var k = K(t), hd = P.heading, pa = P.para;
    var items = [
      hd(t, 'The ask'),
      pa(t, 'The user, 14 Dec: “Current connection details are getting repeated in the Database panel header and Files panel header too. The same thing is happening with the Agent activity panel. Much of the information at the top is redundant. Can we optimise? Collect the existing style and show before and after with mocks.”', { col: t.fg }),
      pa(t, 'Phase 21 put a persistent connection header at the top of the left panel (PHASE21 decisions 5 and 18; boards PN1–PN8). Below it, each panel kept the header it had before phase 21, which named the connection because nothing else did. Now the top of every panel says the connection twice, and the Agent panel says the agent, its state and Release twice.'),
      hd(t, 'The principle', { rule: true }),
      pa(t, 'The connection header is the only place that names the current connection and its state. A panel’s top carries only what is the panel’s own: its filter, its actions, its counts, and for the Agent panel the agent it is about. Nothing a panel drops is lost: every action it had stays in the panel or is one click away in the header (EP board).', { col: t.fg }),
      hd(t, 'Plan (frontend-design process)', { rule: true }),
      pa(t, '• Colour: Jnana’s tokens only, as phase 21 (title_bar, sidebar, background; foreground and muted_foreground; border hairline). State colours keep their meanings: ochre waits and Staging, green connected, red errors, lapis the agent. No new colour.\n• Type: as built. Panel titles move from 14 px 500 on their own row to 14 px 600 at the start of the PanelBar row, on the chrome surface (H1, DB8); the header keeps 13 px 600; rows 13 px; meta 12 px.\n• Layout: one 32 px row at the top of Connections, Database and Scripts: the panel’s name, then at the row’s end a Filter button and the panel’s own buttons (New connection and New group; Group and sort; Add folder; Refresh). The filter field shows only when asked for (the user, 14 Dec): Filter or ⌘F opens it over the name, focused; Esc or clearing it folds it back; while it holds text it stays open, so a filtered list always shows its filter. Same at every width. The Agent panel keeps its title (the agent; its bot mark is the rail’s Agent icon, so it names the panel too), with the hold on the next line, and puts Release… in its ⋯. The panel is named in words (the user, 14 Dec), not only by the rail’s selected icon; the connection is not.\n• The one bold idea: one place names the connection (the header), and every panel opens with the same one-row header of its own; the frames carry no tags or markers, they show the app as it will look. Restraint everywhere else: no new component styles, no new colours; one new shortcut scope, ⌘F in a left panel (below).\n• ⌘F, scoped (code of 14 Dec): today ⌘F is Find in results only while a result grid has focus (FindInResults, context QueryResults, crates/ui actions.rs), and the kit Input’s own Search wherever a kit Input has focus (the SQL editor’s find; gpui-base input state.rs). The terminal binds no ⌘F (its search is Ctrl+R). New: with focus anywhere in the Connections, Database, Scripts or Agent panel (contexts ConnectionsPage, ExplorerTree, ScriptsTree, and a new one for the Agent panel, which today takes its keys with on_key_down and has no key context), ⌘F opens that panel’s filter and focuses it; with the field already open, ⌘F selects its text (an app binding on the field, ahead of the kit Input’s Search). Everywhere else ⌘F keeps its meaning. No clash: none of those contexts binds ⌘F today.\n• The blue line, one rule (the user, 14 Dec): it is the kit Input’s focus ring (primary border) and shows only on a filter field with keyboard focus, just opened by Filter or ⌘F, or being typed in. A field that still holds text after focus moves to the list has the plain border; a closed filter (the name and the Filter button) never has one; the header row itself never carries a blue line. Lapis elsewhere is not a line: the agent’s bot mark, a selected row’s tint, “this tab”.'),
      hd(t, 'Checked against the brief and against generic defaults', { rule: true }),
      pa(t, '• Brief: the principle (here); the approved design for Database, Scripts, Agent and Connections (Connections had no repeat of the connection, but the same title-over-filter pattern, so it takes the same row), full window and the panel alone, dark and light, normal and narrow (DB, SC, AG, CN); what moves where (MV); entry points (EP); space saved (MV2).\n• Defaults avoided: no filter that hides a filtered list (a field holding text never folds), no hamburger for the panel actions, no second header style, no banner for the agent.\n• Data: QA’s capture of 14 Dec (Maria, Staging, Qa3Bot, shop); the transaction state from the code.\n• Decisions (the user, 14 Dec): the connection header stays over the panel only, beside the full-height rail; the panel’s name opens the PanelBar row (no title row of its own); the filter field behind a Filter button and ⌘F at every width; the row as a header (H1: chrome surface, 14 px 600 name, hairline, no icon) on every panel; tables and views as leaf rows; the Agent filter tabs go, a Filter button at the hold line’s end. Only the chosen designs are drawn.'),
      hd(t, 'Waiting for review: pieces this adds to the design system', { rule: true }),
      pa(t, '1. PanelBar (crates/ui: to build). The top row of a list panel, on the chrome surface (title_bar) with a hairline under it: the panel’s name (14 px 600 foreground, so which panel is open never rests on the rail icon alone; the user, 14 Dec), then kit ghost small icon buttons, Filter first. Filter or ⌘F shows a kit Input (small, cleanable, Filter prefix) over the name, focused; Esc or clearing it hides it; it stays shown while it holds text. Same at every width. Replaces two hand-made rows in each of Connections (connections.rs render_header + its filter), Database (workspace.rs sidebar-header + explorer filter row) and Scripts (render_header + render_filter). Props: name, placeholder, actions, open (with its text).\n2. HoldLine folds into the agent title (crates/ui: change; the user’s comment, 14 Dec). Today its own two-line row (“Holds Maria” over “since 16:02 · 1 terminal”, Release…); proposed: no row of its own; the title reads “Qa3Bot ● Active … ⋯” with “since 16:02 · 1 terminal” muted on the next line, a transaction adds one ochre line under that, and Release… is the first item in the title’s ⋯ menu, opening the same confirmation.\n3. Connection header line 2, a rule (behaviour, header_ui.rs): while the Agent panel is open, line 2 leaves the agent (bot, name, Release…) to the panel right below it, where Release… is in the title’s ⋯; with the Agent panel closed, line 2 shows the agent and Release… as today.\n4. The Agent panel’s list filter (the user, 14 Dec): the filter tabs (All · Needs you · Changes · Problems) go, and no line replaces them: PanelBar’s Filter button, xsmall (20 px), sits at the hold line’s end, and its field (kit Input, xsmall) opens over the hold text on the same line, filtering the list by text; the line’s end shows the match count while open.\n5. Explorer tree: tables and views as leaf rows (the user, 14 Dec; crates/explorer lib.rs, explorer-owner, not only the headers): no caret, the caret’s column left empty; schemas and groups still expand; columns move to Table details only, where each column has Copy name (button or right-click; inspector.rs), so nothing becomes unreachable.\n6. Name row as a header: H1, chosen (the user, 14 Dec: “follow the same for files, connections, queries and agent panel”; DB8): the PanelBar row on the chrome surface, the name at 14 px 600 foreground, the hairline, the bar’s 16 px buttons, the filter behind its button; on Database, Scripts (“files”; its named queries live inside it, no separate queries panel exists), Connections and the Agent title section; no panel icon before the name. Height unchanged.', { col: t.fg })
    ];
    var f = X.sheet(t, { w: W1, h: 1180, noTab: true, items: items });
    return { kicker: 'Phase 21b · plan', title: 'Panel headers: one place names the connection', sub: 'The approved design (the user, 14 Dec); only the chosen design is drawn. Built on phase 21’s approved bar, header and rail (Jnana phase 21: tabs, PN boards). Boards: plan and principle (PL), Database (DB), Scripts (SC), Agent (AG), Connections (CN), what moves where and space saved (MV), entry points (EP).', frames: [f] };
  };

  MAKE.database = function (t) {
    var k = K(t);
    var f = [
      k.zoom({ cap: 'The panel', st: {}, panel: k.dbAfter({}), note: 'One row: the panel’s name, then Filter, Group and sort, Refresh. The field shows only when asked for (Filter or ⌘F; DB6, DB7). 33 px back for the tree.' }),
      k.win({ railSel: 1, st: {}, panel: k.dbAfter({}), cap: 'In the window' }),
      k.win({ railSel: 1, panW: 188, narrow: true, st: { narrow: true }, panel: k.dbAfter({ narrow: true }), cap: 'Narrowest panel (188 px): the same row, the name fits' }),
      k.zoom({ w: W2, z: 1.3, h: 300, cap: 'Not connected', st: { down: true }, panel: k.dbDown(true), note: 'The state and Connect live in line 2 only; the panel says what it will show. The Filter button rests disabled.' })
    ];
    var fb = [k.zoom({ w: W2, z: 1.3, h: 470, cap: 'Can’t connect', st: { failed: true }, panel: k.dbFailed(true), note: 'Line 2 says it, with Retry; the panel keeps the cause, Try again, Enter password… and Edit connection….' })];
    /* The user's choices, 14 Dec: the name in the PanelBar row, the field shown only after Filter (or ⌘F)
       at every width, the row as a header (H1). Rejected variants are not drawn (the user, 14 Dec). */
    var fv = [];
    fv.push(k.win({ railSel: 1, st: {}, panel: k.dbAfter({ open: 'ord' }), cap: 'The filter open (Filter or ⌘F), holding “ord”, focused (typing): the field covers the name, the list shows what matches', note: 'Filter, or ⌘F with focus anywhere in the panel, opens the field over “Database”, focused. Esc, or clearing it, folds it back to the name and Filter. While it holds text it stays open, even when focus leaves, so a filtered list always shows its filter; the count says “1 of 4”.' }));
    fv.push(k.win({ railSel: 1, panW: 188, narrow: true, st: { narrow: true }, panel: k.dbAfter({ open: 'ord', narrow: true, blur: true }), cap: 'Narrowest panel, the filter holding “ord”, focus in the list: the plain border', note: 'Focus moved to the list (↓ or a click), so the field keeps its text and its plain border; the blue focus ring returns when the field is focused again. The rail’s selected icon names the panel while the field covers the name.' }));
    fv.push(k.win({ railSel: 1, st: {}, panel: k.dbAfter({ head: true }), cap: 'The header (H1, chosen by the user, 14 Dec), as on every frame of Database, Scripts, Connections and Agent', note: 'The row on the chrome surface (title_bar, the tab bar’s and the rail’s token), so it reads as the panel’s own bar and not as a list row; the name a step up from the rows (14 px 600 foreground; rows are 13 px); the hairline under it; the bar’s 16 px icon buttons; the filter behind its button. Height unchanged: 32 px + hairline = 33 px.' }));
    fb = fb.concat(fv);
    return { kicker: 'Phase 21b · Database', title: 'Database: the filter row becomes the panel’s only row', sub: 'One PanelBar row: the panel’s name “Database”, then a Filter button and the panel’s buttons (the user, 14 Dec: which panel is open must not rest on the rail icon alone; the field shows only after Filter or ⌘F). The connection and its state are in the connection header only, never repeated in the panel. The database picker (“shop ⌄ · 4 objects”) stays: it is how you change database. Tables and views are leaf rows (the user, 14 Dec: “Tables should not be expandable”); their columns are in Table details. The row is the header (H1, chosen by the user, 14 Dec: chrome surface, 14 px 600 name, hairline) here and on Scripts, Connections and Agent (DB8).', frames: f.concat(fb) };
  };

  MAKE.scripts = function (t) {
    var k = K(t);
    var f = [
      k.zoom({ cap: 'The panel', st: {}, panel: k.scAfter({}), h: 372, note: 'One row: the panel’s name, then Filter, Add folder…, Refresh; the connection’s folder named by its folder.' }),
      k.win({ railSel: 2, st: {}, panel: k.scAfter({}), cap: 'In the window' }),
      k.win({ railSel: 2, panW: 188, narrow: true, st: { narrow: true }, panel: k.scAfter({ narrow: true }), cap: 'Narrowest panel (188 px)' }),
      k.win({ railSel: 2, st: {}, panel: k.scAfter({ open: 'query' }), cap: 'The filter open (Filter or ⌘F), holding “query”, focused (typing)', note: 'As Database: the field covers “Scripts” while open; Esc or clearing it folds it back; with text it stays.' }),
      k.win({ railSel: 2, panW: 188, narrow: true, st: { narrow: true }, panel: k.scAfter({ open: '', narrow: true }), cap: 'Narrowest panel, just opened (empty, focused)', note: 'Opened and still empty: Esc, or focus leaving, folds it back to “Scripts”.' })
    ];
    return { kicker: 'Phase 21b · Scripts', title: 'Scripts: no name twice, the actions beside the filter', sub: 'One PanelBar row (“Scripts”, then Filter, Add folder…, Refresh; the field shows after Filter or ⌘F), and the connection’s folder row named by its folder, not by the connection. The row is the H1 header (DB8, chosen): chrome surface, 14 px 600 name, hairline. This is the user’s “files” and “queries”: a script’s named queries open under it in this tree (“Filter files and queries”); Jnana has no separate queries panel (the rail: Connections, Database, Scripts, Agent; History is a tab).', frames: f };
  };

  MAKE.agent = function (t) {
    var k = K(t);
    var f = [
      k.zoom({ cap: 'Active', st: { agent: true, panelAgent: true }, panel: k.agent({ after: true }), h: 480, note: 'Qa21Bot (the registered name) and its state, then the hold on the next line, muted (“since 16:02 · 1 terminal”). Release… is in ⋯ (AG9). Line 2 shows the connection (host). No “Agent” word before the name: the title’s bot mark is the rail’s Agent icon and the row is the agent, so “Agent Qa3Bot” would read as a label on a label; with no agent the title says “No agent”.' }),
      k.zoom({ cap: 'Waiting', st: { agent: true, wait: true, panelAgent: true }, panel: k.agent({ wait: true, after: true }), h: 530, note: '“Waiting for you” once, in line 2 (as on every panel; a click selects the waiting step). The title row carries the hold; Release… is in ⋯. No run line and no Stop code run here: the run’s tab shows the prompt and keeps its own Stop code run.' }),
      k.win({ railSel: 3, front: 'term', wait: true, st: { agent: true, wait: true, panelAgent: true }, panel: k.agent({ wait: true, after: true }), h: 560, cap: 'Waiting, in the window' }),
      k.win({ railSel: 3, front: 'term', st: { agent: true, panelAgent: true }, panel: k.agent({ after: true }), h: 520, cap: 'Active, in the window' }),
      k.win({ railSel: 3, front: 'term', wait: true, narrow: true, panW: 188, st: { agent: true, wait: true, narrow: true, panelAgent: true }, panel: k.agent({ wait: true, narrow: true, after: true }), h: 560, cap: 'Waiting, narrowest panel (188 px)' }),
      k.zoom({ w: W2, z: 1.25, h: 330, cap: 'A transaction open: line 2 says how long, one ochre line under the name says what', st: { agent: true, txn: true, panelAgent: true }, panel: k.agent({ txn: true, after: true }).slice(0, 4), note: 'The transaction stays in the same section, under the title row; Release… (in ⋯) opens the same confirmation as today, which says what becomes yours.' }),
      k.zoom({ w: W2, z: 1.25, h: 140, cap: 'Line 2 on any other panel (Database here): with the Agent panel closed, the agent and Release… live here, as today', st: { agent: true }, panel: [] }),
      k.zoom({ w: W2, z: 1.25, h: 140, cap: 'Line 2 while the Agent panel is open: the connection only; Release… is in the panel’s ⋯ only', st: { agent: true, panelAgent: true }, panel: [] })
    ];
    /* The title's ⋯, open (agent_status_ui.rs "agent-more": today one item, Close finished agent
       terminals, disabled when none finished). Release… joins it, first. */
    var mf = k.zoom({ w: W2, z: 1.25, h: 300, cap: 'The title’s ⋯, open: Release… first, then Close finished agent terminals', st: { agent: true, panelAgent: true }, panel: k.agent({ after: true, menuOpen: true }).slice(0, 3), note: 'Release… opens today’s confirmation (ConfirmPopover), anchored to ⋯. Close finished agent terminals stays disabled while none has finished.' });
    mf.ov = [P.menu(t, [{ label: 'Release…' }, '-', { label: 'Close finished agent terminals', dim: true }], { pos: 'top: 132px; left: 96px; zoom: 1.25;', w: 250 })];
    f.push(mf);
    /* The user's comments, 14 Dec: the filter tabs go; a Filter button below the hold filters the list. */
    f.push(k.win({ railSel: 3, front: 'term', st: { agent: true, panelAgent: true }, panel: k.agent({ after: true, q: 'panel' }), h: 520, cap: 'The list’s filter open (Filter or ⌘F), holding “panel”, focused (typing): the list shows what matches', note: 'Filter (at the hold line’s end), or ⌘F with focus anywhere in the Agent panel, opens a 20 px field on the hold line, focused; the hold text hides meanwhile and the line’s end says how many steps match (“1 of 3”, muted). It matches a step’s words, its SQL and its status words (waiting, failed, refused, didn’t run). Esc or ✕ restores the hold text and Filter; while it holds text it stays open, so a filtered list always shows its filter. No new line: the section keeps its height.' }));
    f.push(k.win({ railSel: 3, front: 'term', wait: true, narrow: true, panW: 188, st: { agent: true, wait: true, narrow: true, panelAgent: true }, panel: k.agent({ wait: true, narrow: true, after: true, q: 'panel', blur: true }), h: 560, cap: 'Waiting, narrowest panel, the filter holding “panel”, focus in the list: the plain border', note: 'The same at 188 px; the placeholder shortens to “Filter steps”, the count to “1/4”; focus in the list, no ring.' }));
    f.push(k.win({ railSel: 3, front: 'term', st: { agent: true, panelAgent: true }, panel: k.agent({ after: true, head: true }), h: 520, cap: 'The header (H1, DB8) on the Agent panel: the title section on the same header surface as the list panels’ name row (as every Agent frame above)', note: 'Title and hold line on chrome (title_bar), the hairline under them, then the list. The title already uses 14 px 600; no icon change (its bot mark is the agent’s). Height unchanged: 54 px.' }));
    return { kicker: 'Phase 21b · Agent', title: 'Agent: the agent once, Release once, waiting once', sub: 'While the Agent panel is open, line 2 names the connection only; the panel names the agent once, with the hold muted on the next line (“since 16:02 · 1 terminal”), Release… in its ⋯ (the user, 14 Dec), and leaves “waiting” to line 2, so each is said once. No run line and no Stop code run in the panel (the user, 14 Dec: “Stop code run button is not required”); the run’s tab keeps its prompt and its own Stop code run. No filter tabs and no extra line for them: a Filter button at the hold line’s end (the user, 14 Dec) filters the list by text (AG10, AG11). The title section (title, hold line, any transaction line) is the H1 header in every frame (DB8, chosen by the user, 14 Dec): chrome surface, hairline under it.', frames: f };
  };

  MAKE.connections = function (t) {
    var k = K(t);
    var f = [
      k.zoom({ cap: 'The panel', st: {}, panel: k.cnAfter({}), h: 500, note: 'The same PanelBar as Database and Scripts: the panel’s name, then Filter, New connection, New group, Look for databases.' }),
      k.win({ railSel: 0, st: {}, panel: k.cnAfter({}), cap: 'In the window' }),
      k.win({ railSel: 0, panW: 188, narrow: true, st: { narrow: true }, panel: k.cnAfter({ narrow: true }), cap: 'Narrowest panel (188 px): beside four buttons the name ends in “…” (full name in its tooltip); at normal width it fits' }),
      k.win({ railSel: 0, st: {}, panel: k.cnAfter({ open: 'mar' }), cap: 'The filter open (Filter or ⌘F), holding “mar”, focused (typing)', note: 'As Database: the field covers “Connections”; the sections count what matches (“1 of 4”).' }),
      k.win({ railSel: 0, panW: 188, narrow: true, st: { narrow: true }, panel: k.cnAfter({ open: 'mar', narrow: true, blur: true }), cap: 'Narrowest panel, the filter holding “mar”, focus in the list: the plain border' })
    ];
    var note = X.sheet(t, { w: W1, h: 64, noTab: true, cap: 'A wording note, outside this proposal', items: [P.para(t, 'The current row reads “this tab” under Open (and its dot repeats under All). Phase 21 removed connection tabs, so the words name something that no longer exists. Not changed here; for a later pass: “current”, under Open only.', { col: t.fg, pad: '16px 20px' })] });
    return { kicker: 'Phase 21b · Connections', title: 'Connections: the same one row', sub: 'One PanelBar row, as Database and Scripts, so every list panel opens the same way: “Connections”, then Filter, New connection, New group, Look for databases. No count beside the name (the list’s “All connections 4” has it). The row is the H1 header (DB8, chosen by the user, 14 Dec): chrome surface, 14 px 600 name, hairline.', frames: f.concat([note]) };
  };

  MAKE.moves = function (t) {
    var mv = [
      ['Database', 'Title row: “Database”, seal, Maria, state words', 'The row goes. The connection and its state: the header (line 1, line 2). The panel’s name: “Database” opens the filter row (and the rail’s selected icon, as today)'],
      ['Database', 'Refresh ⟳ (title row)', 'Filter row, last button. F5, ⌘R and the palette’s “Refresh sidebar view” as today'],
      ['Database', 'Body “Not connected” + Connect', 'Connect: line 2’s Connect button; the switcher’s Reconnect. The body says “Tables show here once connected.”'],
      ['Database (tree, explorer)', 'Expanding a table or view: its columns inline (name, type, “PK”), loaded on expand; the caret and ←/→ on a table row; Copy name on a column row (explorer lib.rs: Node::Column, Columns)', 'Removed (the user, 14 Dec): tables and views are leaf rows; schemas and groups (Favorites, Often used, kind groups) still expand. Still reachable: columns, indexes, constraints and DDL in Table details (the row’s context menu “Table details”, ⌘I, the bar’s Table details button); rows in the table tab (double-click, Enter, Preview rows). Copy name on a column moves to Table details: each column row’s Copy name button, or its right-click menu (Copy name, Copy all names; explorer inspector.rs). Nothing becomes unreachable; only the columns of several tables side by side in the tree go'],
      ['Database', 'Body “● Can’t connect” line', 'Line 2 (“Can’t connect: …”, Retry). The body keeps the cause, Try again, Enter password…, Edit connection…'],
      ['Scripts', 'Title row: “Scripts”, Maria', 'The row goes, as Database; “Scripts” opens the filter row'],
      ['All panels (Database, Scripts, Connections, Agent)', 'Title in 14 px 500 on the panel surface', 'The H1 header (DB8, the user, 14 Dec): the PanelBar row (Agent: its title section) on chrome (title_bar), name 14 px 600 foreground, hairline under it; no height change, nothing moves'],
      ['All list panels, any width', 'The filter field, always shown', 'A Filter button at the row’s end; Filter or ⌘F (focus in the panel) shows the field over the name; Esc or clearing hides it; it stays shown while it holds text'],
      ['Scripts', 'Add folder… (+), Refresh ⟳', 'Filter row, its two buttons. F5, ⌘R as today'],
      ['Scripts', 'Folder row label “Maria”', 'The folder’s name (“q2docs”), its parent path as meta; tooltip “Jnana’s scripts for this connection”'],
      ['Agent', 'Line 2’s bot, name and Release… (Agent panel open)', 'The panel below: its title (bot, name, state) and the title’s ⋯ › Release…. On every other panel (Agent panel closed) line 2 keeps them'],
      ['Agent', 'The Holds row: “Holds Maria” / “since … · 1 terminal”, Release… button', 'The title’s muted second line, “since 16:02 · 1 terminal”; Release… in the title’s ⋯ menu, first item. A transaction open: one ochre line under the title, “Holds a transaction open: UPDATE, 14 rows”'],
      ['Connections', 'Title row: “Connections 4”, New connection, New group, Look for databases', 'The PanelBar row: “Connections”, then Filter, +, New group, ⟳. The count: the list’s “All connections 4”'],
      ['Agent', 'Title “Waiting for you”', 'Line 2’s “Waiting for you” (a click selects the waiting step)'],
      ['Agent', 'Run line “Waiting for your OK · c5” (a click selects the waiting step)', 'Removed, the whole row. Line 2’s “Waiting for you” selects the same step; the run’s tab shows the prompt itself'],
      ['Agent', 'Filter tabs All · Needs you · Changes · Problems, their counts, ←/→ on the list (agent_log.rs Filter; agent_ui.rs render_agent_filters)', 'Removed (the user, 14 Dec), row and all. A Filter button at the hold line’s end (“since 16:02 · 1 terminal … Filter”); Filter or ⌘F opens a text filter on that line (step words, SQL, status words), as on the other panels. What is lost: one-click kinds and their counts (Needs you’s ochre count). Still reachable: a waiting step, from line 2’s ochre “Waiting for you” (selects it) and the run’s tab, which shows the prompt; changes and problems, as rows in the list with their own marks, or by typing “failed”, “refused”, “UPDATE”… in the filter; every statement the agent ran, in Activity (⌘J)'],
      ['Agent', 'Stop code run on the run line (the user, 14 Dec: not required here)', 'Removed from the panel. Still one click on the run’s own tab: the terminal strip’s Stop code run (terminal view.rs, 17c) and the query tab strip’s (query agent_ui.rs, 17l), both stop the whole run. A single statement: the step row’s hover Stop on the Agent page (ST22)'],
      ['Agent', 'Run line while running, “Running code · c85 · step 11” + Stop code run', 'Not drawn here. The same rule: its Stop goes; the words stay only if nothing else says them (to settle with the build)']
    ];
    var a = X.sheet(t, { w: W1, h: 1010, noTab: true, cap: 'What moves where: nothing that acts is lost', items: P.table(t, [['Panel', 150], ['Removed from the panel’s top', 520], ['Where it is now', 794]], mv) });
    var sp = [
      ['Database', 'Title 32 + filter 32 + hairlines = 66 px', 'PanelBar row 33 px (open or not)', '−33 px', 'The name and the field share the row: no height. One more table row and a quarter at 26 px'],
      ['Scripts', 'Title 32 + filter 32 + hairlines = 66 px', 'PanelBar row 33 px', '−33 px', 'As Database'],
      ['Agent, active', 'Title 31 + hold 54 + filter tabs 33 = 118 px', 'Title 34 + hold line 20 (with Filter) = 54 px', '−64 px', 'The hold folded into the title as its next line; Release… in ⋯; Filter at the hold line’s end'],
      ['Agent, waiting', 'Title 31 + hold 48 + run line 33 + filter tabs 33 = 145 px', 'Title 34 + hold line 20 (with Filter) = 54 px', '−91 px', '“Waiting” said once (line 2); no Holds row, no run line, no tabs'],
      ['Agent, transaction open', 'Title 31 + hold 3 lines ≈ 70 + filter tabs 33 = 134 px', 'Title 34 + hold line 18 (with Filter) + ochre 20 = 72 px', '−62 px', 'How long in line 2, what in the panel'],
      ['Agent, the tabs’ row alone', 'Tabs: py 6 + tab 20 + py 6 + hairline = 33 px; 57 px where the four wrap (the panel’s opening width, ~247 px)', 'None: Filter is a 20 px ghost xsmall button (14 px icon) on the hold line, and the open field the kit’s 20 px xsmall Input, so the line stays 20 px', '−33 px (−57 px wrapped)', 'agent_ui.rs render_agent_filters; included in the three rows above'],
      ['Connections', 'Title 32 + filter 32 + hairlines = 66 px', 'PanelBar row 33 px', '−33 px', 'As Database'],
      ['Connection header', '56 px', '56 px', '0', 'Unchanged'],
      ['H1 header (DB8, chosen)', 'Panel surface', 'Chrome surface, name 14 px 600, hairline', '0', 'A surface and a type step, no height: every figure above holds']
    ];
    var b = X.sheet(t, { w: W1, h: 470, noTab: true, cap: 'Vertical space saved, measured on QA’s 2× shots (1× px) and the code (BAR_HEIGHT 32 px)', items: P.table(t, [['Panel', 180], ['Before', 380], ['After', 380], ['Saved', 120], ['', 404]], sp) });
    return { kicker: 'Phase 21b · what moves where', title: 'Removed from the panels, and where it lives now', sub: 'Every action a panel’s top had stays in the panel or is one click away in the header.', frames: [a, b] };
  };

  MAKE.entry = function (t) {
    var stc = function (x) { var col = x === 'new' ? t.primary : x === 'same' ? t.mutedFg : t.ochre; return [S(x, c(col, 'font: 600 13px/20px ' + t.sans + ';'))]; };
    var rows = [
      ['All panels', 'Rail icon; ⌘B; the palette’s sidebar views (opening a panel)', 'The same: the panel opens with its H1 header (DB8, chosen): chrome row, 14 px 600 name, hairline. No new action', stc('same')],
      ['Database', 'Refresh ⟳ in the title row; F5; ⌘R; palette “Refresh sidebar view”', 'Refresh ⟳ at the filter row’s end; F5; ⌘R; palette', stc('moved')],
      ['Database', 'Group and sort (filter row)', 'Same place', stc('same')],
      ['Database', 'Filter field (“Filter, or ? to search”), always shown', 'Behind the row’s Filter button: it shows over “Database”, focused, and stays shown while it holds text; Esc or clearing hides it', stc('changed')],
      ['Database, Scripts, Connections, Agent', '⌘F with focus in the panel: nothing', 'Opens the panel’s filter and focuses it (contexts ExplorerTree, ScriptsTree, ConnectionsPage; the Agent panel’s new one); in the open field, selects its text', stc('new')],
      ['Database', 'Database picker “shop ⌄”', 'Same place', stc('same')],
      ['Database (tree)', 'Table or view row: caret ▸ (columns inline), ←/→ to expand; column rows (Copy name)', 'Gone: tables and views are leaf rows. Columns: Table details (row menu, ⌘I, the bar’s button); a column’s Copy name: its button or right-click menu there', stc('removed')],
      ['Database (tree)', 'Table or view row: click selects; double-click or Enter opens its table tab; menu Preview rows, Table details, New query on …, Copy name, Copy qualified name', 'Same', stc('same')],
      ['Database', 'Connect (body, when not connected)', 'Line 2’s Connect; the switcher (▾) Reconnect', stc('moved')],
      ['Database', 'Try again, Enter password…, Edit connection… (body, can’t connect)', 'Same place; Retry in line 2; Edit Maria… in the switcher', stc('same')],
      ['Database', 'Reconnect (session ended notice)', 'Same place', stc('same')],
      ['Scripts', 'Add folder… (+) in the title row', 'Filter row, first button', stc('moved')],
      ['Scripts', 'Refresh ⟳ in the title row; F5; ⌘R', 'Filter row, last button; F5; ⌘R', stc('moved')],
      ['Scripts', 'Filter field, always shown', 'Behind the Filter button and ⌘F, as Database', stc('changed')],
      ['Scripts', 'Folder row menus (Refresh folder, ⋯)', 'Same place', stc('same')],
      ['Agent', 'Release… in line 2 (when nothing waits)', 'Hidden while the Agent panel is open (Release… is in the panel’s ⋯). Panel closed: line 2’s, as today', stc('changed')],
      ['Agent', 'Release… button in the Holds row', 'The title’s ⋯ menu, first item; opens the same confirmation', stc('moved')],
      ['Agent', '⋯ (Close finished agent terminals)', 'Same place; now also holds Release…, first', stc('same')],
      ['Agent', 'Waiting for you in line 2 (selects the waiting step)', 'Same', stc('same')],
      ['Agent', 'Run line “Waiting for your OK · c5” (selects the waiting step)', 'Gone; line 2’s Waiting for you selects the same step', stc('removed')],
      ['Agent', 'Stop code run on the panel’s run line', 'Gone from the panel. On the run’s tab: the terminal strip’s Stop code run (17c), the query tab strip’s (17l); a statement: the Agent page step row’s hover Stop (ST22)', stc('removed')],
      ['Agent', 'Always allowed chip ▾, Revoke', 'Same', stc('same')],
      ['Agent', 'Filter tabs All, Needs you, Changes, Problems; ←/→ on the list steps between them', 'Gone. Waiting: line 2’s Waiting for you and the run’s tab. Changes and problems: their rows in the list, or the text filter. Statements: Activity (⌘J). ←/→ on the list: free', stc('removed')],
      ['Agent', 'Filter on the list: none', 'A Filter button at the hold line’s end (“since 16:02 · 1 terminal … Filter”); Filter or ⌘F with focus in the panel opens a text filter on that line; Esc or ✕ folds it; it stays while it holds text', stc('new')],
      ['Connections', '+ New connection (⌘N), New group, Look for databases ⟳ in the title row', 'The filter row’s three buttons; ⌘N as today', stc('moved')],
      ['Connections', 'Filter field, always shown', 'Behind the Filter button and ⌘F, as Database', stc('changed')],
      ['Connections', 'The list’s rows (click to switch)', 'Same', stc('same')],
      ['Header', 'Switcher ▾: Edit Maria…, New terminal here, Reconnect, End session keep tabs, Duplicate, Disconnect…', 'Same', stc('same')]
    ];
    var a = X.sheet(t, { w: W1, h: 1230, noTab: true, cap: 'Every action at the top of the left panels, today and after', items: P.table(t, [['Panel', 140], ['Today', 560], ['After', 640], ['Status', 124]], rows) });
    var clash = X.sheet(t, { w: W1, h: 170, noTab: true, cap: 'New entry points and shortcuts', items: [P.para(t, 'New: ⌘F in a left panel (Connections, Database, Scripts, Agent) opens its filter; the Filter button is new in each PanelBar row and at the end of the agent’s hold line. The Agent panel needs a key context for it (today its list takes keys with on_key_down; ←/→, which stepped the removed tabs, become free). ⌘F today, checked in the code of 14 Dec: Find in results while a result grid has focus (FindInResults, context QueryResults, crates/ui actions.rs:209); the kit Input’s Search wherever a kit Input has focus, the SQL editor included (gpui-base input state.rs:336); the terminal binds none (Ctrl+R searches). No clash: the panel contexts (ExplorerTree, ScriptsTree, ConnectionsPage) bind no ⌘F, and the grid and editor keep theirs. One catch for the build: inside the open filter field the kit Input’s Search answers ⌘F first, so the field needs its own binding to select its text. F5 and ⌘R (RefreshSidebar) keep refreshing whichever panel is open. Status words: same = unchanged; moved = the same control in another row; changed = shown differently or in fewer places; removed = gone from the panel, still reachable where the row says; new = not there today.', { col: t.fg, pad: '16px 20px' })] });
    return { kicker: 'Phase 21b · entry points', title: 'Every action in the panel headers, before and after', sub: 'Code as of 14 Dec: workspace.rs render_sidebar, explorer lib.rs, scripts view.rs, agent_status_ui.rs, header_ui.rs, connections.rs.', frames: [a, clash] };
  };

  /* =====================================================================================================================
     16 Dec: the user's requests (TB, AC, WC, AL, LK, AF). Decided 16 Dec and being built; the boards record the decisions.
     Today's look is QA's Run 6 (2x shots r6-*, r5b-*): the terminal margin, blocks, cards, Commit bar, line 2, status bar.
     ===================================================================================================================== */
  Object.assign(window.JNICONS, {
    'triangle-alert': 'M21.73 18l-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3 M12 9v4 M12 17h.01'
  });
  var DEC = 'Decided 16 Dec, building.';

  /* The terminal as QA's Run 6 shows it: a 132 px margin (who, clock and run time, status), the body (name and reason, the SQL,
     the result surface, cards, notes), the prompt; and a whole window around it for the line 2 and status bar frames. */
  function TK(t) {
    var z = {}, F = X.fonts(t), TIME = P.TIME(t), MW = 132, k = K(t);
    var ROSE = t.dark ? '#E79BB8' : '#A1366A', HOV = t.dark ? '#262A32' : '#E2E2DB';
    var mm = 'font: 400 12px/18px ' + t.sans + ';', s13 = 'font: 400 13px/20px ' + t.sans + ';';
    z.F = F; z.TIME = TIME; z.mm = mm; z.s13 = s13; z.ROSE = ROSE;
    z.who = function (by) {
      if (by === 'agent') return [X.glyph('bot', t.primary, 14), S('Qa21Bot', c(t.fg, 'font-weight: 500; text-decoration: underline; text-decoration-color: ' + J.alpha(t.mutedFg, 0.6) + '; text-underline-offset: 3px;'))];
      return [X.youMark(t, 14), S('You', c(t.fg, 'font-weight: 500;'))];
    };
    z.when = function (at, ms, run) {
      var a = [S(at, c(t.mutedFg, 'margin-right: 8px; font-variant-numeric: tabular-nums;'))];
      if (run) { var sp = X.spinner(t, TIME); sp.s += 'margin-right: 5px;'; a.push(sp); } else a.push(S('◷', c(TIME, 'font-weight: 600; margin-right: 4px;')));
      a.push(S(ms, c(TIME, 'font-variant-numeric: tabular-nums;')));
      return a;
    };
    var ic = function (ch, col) { return S(ch, c(col, 'display: inline-block; flex: none; width: 16.75px; font-weight: 600;')); };
    z.ring = function () { return S('', 'display: inline-block; flex: none; width: 9px; height: 9px; box-sizing: border-box; border-radius: 50%; border: 1.75px solid ' + t.ochre + '; margin-right: 7.75px;'); };
    z.st = function (x) {
      if (x === 'auto') return X.ticks(t, 'auto', { word: true });
      if (x === 'committed') return X.ticks(t, 'saved', { word: true });
      if (x === 'wait') { var p = X.pause(t); p.s += 'margin-right: 8.75px;'; return [p, S('Waiting for you', c(t.ochre, 'font-weight: 500;'))]; }
      if (x === 'failed') return [ic('×', t.red), S('Failed', c(t.red, 'font-weight: 500;'))];
      if (x === 'rolled') return [ic('↺', ROSE), S('Rolled back', c(ROSE, 'font-weight: 500;'))];
      if (x === 'unc') return [z.ring(), S('Uncommitted', c(t.ochre, 'font-weight: 500;'))];
      if (x === 'dry') return [X.tag(t, 'Dry run', t.mutedFg, true)];
      return [];
    };
    var LS = 'flex: none; width: ' + MW + 'px; display: flex; align-items: center; gap: 0; min-height: 20px; overflow: hidden; white-space: nowrap; color: ' + t.mutedFg + ';' + mm;
    var RS = 'flex: 1; min-width: 0; display: flex; align-items: center; gap: 0; justify-content: flex-start; white-space: pre; overflow: hidden;';
    /* One line of a block: margin spans | body spans. */
    z.line = function (m, b, bs, s) { return row(m || [], b || [], LS, RS + (bs || ''), 'gap: 12px; align-items: flex-start;' + (s || '')); };
    z.sql = function (text, o) {
      o = o || {};
      return text.split('\n').map(function (ln, i) {
        var lead = S(i === 0 ? '❯ ' : '  ', c(o.live ? t.fg : t.lineNo, F.q + (o.live ? 'font-weight: 600;' : '')));
        return [lead].concat(o.strike ? [S(ln, c(t.mutedFg, F.q + 'text-decoration: line-through;'))] : X.sqlSpans(ln, t.syn, F.q));
      });
    };
    /* Jnana's faded line under the SQL: a comment, or Jnana's own COMMIT with its comment. */
    z.faded = function (x) { return [S('  ' + x, c(t.lineNo, F.q))]; };
    z.box = function (text, tone) {
      var red = tone === 'red', bg = red ? J.alpha(t.red, t.dark ? 0.1 : 0.07) : t.chrome, ln = red ? J.alpha(t.red, 0.5) : t.border;
      return [S(text, c(red ? t.red : t.fg, F.res + 'flex: 1; min-width: 0; display: block; white-space: pre; box-sizing: border-box; padding: 7px 12px; margin: 6px 0 2px; background: ' + bg + '; border: 1px solid ' + ln + '; border-radius: 6px;'))];
    };
    z.chose = function (x) { return [S('✓', c(t.green, 'display: inline-block; flex: none; width: 20px; font: 600 12px/20px ' + t.sans + ';')), S(x, c(t.fg, s13))]; };
    /* The write card (one, ochre), the Code block card (cyan), the Commit bar: a box of rows in the body column. */
    z.boxRows = function (lines, o) {
      o = o || {};
      var bd = o.bd || t.border, w = o.w || 760, n = lines.length;
      return lines.map(function (b, i) {
        var first = i === 0, last = i === n - 1;
        var seg = 'flex: none; width: ' + w + 'px; box-sizing: border-box; background: ' + (o.bg || t.bg) + '; border-left: 1px solid ' + bd + '; border-right: 1px solid ' + bd + '; padding: ' + (first ? '11px' : '0') + ' 14px ' + (last ? '11px' : '0') + ';' +
          (first ? 'border-top: 1px solid ' + bd + '; border-radius: 8px 8px 0 0; margin-top: 8px;' : '') + (last ? 'border-bottom: 1px solid ' + bd + '; border-radius: 0 0 8px 8px;' : '') + (first && last ? 'border-radius: 8px;' : '') +
          (o.rule === i ? 'margin-top: 0; padding-top: 10px; background-image: linear-gradient(' + t.border + ', ' + t.border + '); background-size: calc(100% - 28px) 1px; background-position: 14px 0; background-repeat: no-repeat;' : '') + (o.rule === i + 1 ? 'padding-bottom: 10px;' : '');
        return z.line(first && o.m ? o.m : [], b, seg + 'white-space: normal;');
      });
    };
    var btnDeny = function () { return X.btn(t, 'Deny', 'outline', 'border-color: ' + J.alpha(t.red, 0.6) + '; color: ' + t.red + ';'); };
    var CODEC = X.codeCol(t);
    /* The write card (the user, 16 Dec: “merge the allow button with always allow button … a drop down button with allow as
       default … Enter for allow, command enter for always allow, escape for deny”): Deny (Esc), then one kit DropdownButton
       (gpui_kit::component::button::DropdownButton, warning variant): Allow (↵) with a ▾ trigger whose menu holds
       “Always allow writes ⌘↵”. o.menu draws the menu open, o.hover the ▾ hovered. */
    var kb = function (k) { return S(k, 'margin-left: 7px; opacity: 0.72; font: 500 11px/1 ' + t.sans + ';'); };
    /* The Autocommit tick on a waiting card's tag row, top right (the user, 16 Dec): the terminal's checkbox (view.rs
       render_autocommit: kit Checkbox, small, “Autocommit”). Not on Production (no tick) or a read-only connection. */
    var tickSpans = function (on) {
      return [S('', 'flex: 1;'),
        on ? S('✓', 'display: inline-flex; flex: none; align-items: center; justify-content: center; width: 14px; height: 14px; border-radius: 3px; background: ' + t.primary + '; color: ' + t.onPrimary + '; font: 700 10px/1 ' + t.sans + '; margin-right: 8px;')
          : S('', 'display: inline-block; flex: none; width: 14px; height: 14px; box-sizing: border-box; border-radius: 3px; border: 1px solid ' + t.mutedFg + '; margin-right: 8px;'),
        S('Autocommit', c(t.fg, mm + 'white-space: nowrap;'))];
    };
    z.writeCard = function (o) {
      o = o || {};
      var deny = btnDeny(); deny.inner = kb('Esc');
      var allow = X.btn(t, 'Allow', 'warning', 'border-radius: 6px 0 0 6px;'); allow.inner = kb('↵');
      var caret = X.btn(t, '▾', 'warning', 'margin-left: 1px; padding: 0 7px; border-radius: 0 6px 6px 0;' + (o.menu || o.hover ? 'filter: brightness(' + (t.dark ? 1.12 : 0.92) + ');' : ''));
      var rows = z.boxRows([
        /* The tick starts at what this write would do now (the agent's mode in this terminal); what it shows when you
           allow decides whether this write commits at once (your choice wins for it; the agent is told which applied). */
        [X.tag(t, 'Write', t.ochre, false, true), S('Qa21Bot wants to write in Shop', c(t.fg, 'font: 500 13px/20px ' + t.sans + ';'))].concat(o.tick === null ? [] : tickSpans(o.tick !== false)),
        /* Crisp (the user, 16 Dec): one title, at most one short line (the agent's reason, truncated), the actions. */
        [S(o.reason || '', c(t.mutedFg, mm + 'flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;')), deny, allow, caret]
      ], { bd: J.alpha(t.ochre, 0.55), rule: 1, w: o.w });
      /* The kit PopupMenu under the ▾, open: one item with its key binding. */
      if (o.menu) {
        var item = S('Always allow writes', c(t.fg, mm + 'flex: none; display: inline-flex; align-items: center; justify-content: space-between; width: 220px; box-sizing: border-box; padding: 9px 14px; border-radius: 6px; background: ' + t.popover + '; border: 1px solid ' + t.border + '; box-shadow: 0 6px 16px ' + J.alpha('#000000', t.dark ? 0.45 : 0.14) + '; background-image: linear-gradient(' + HOV + ', ' + HOV + '); background-size: calc(100% - 8px) calc(100% - 8px); background-position: 4px 4px; background-repeat: no-repeat;'));
        item.inner = S('⌘↵', c(t.mutedFg, 'font: 500 11px/1 ' + t.sans + ';'));
        rows.push(z.line([], [S('', 'flex: none; width: ' + ((o.w || 760) - 220) + 'px;'), item], 'margin-top: 4px; overflow: visible;'));
      }
      return rows;
    };
    /* ask_to_run's request in the write card's own box (the user, 16 Dec: “the style of the prompt box need not be changed …
       Only different buttons here with different prompt”): the same ochre box, tag row, hairline and foot, under the
       statement as the write card is; only the words and the button change. */
    z.runCard = function (o) {
      o = o || {};
      /* Only while it waits (the user, 16 Dec: “The prompt should not appear once the query is run or cancelled”): once
         answered or ended the box goes; the outcome is the block's own state, and the cursor line comes back. */
      var right = [X.btn(t, 'Run ↵', 'warning')];
      return z.boxRows([
        [X.tag(t, 'Run', t.ochre, false, true), S('Qa21Bot asks you to run this', c(t.fg, 'font: 500 13px/20px ' + t.sans + ';'))].concat(o.tick == null ? [] : tickSpans(o.tick)),
        [S(o.reason || '', c(t.mutedFg, mm + 'flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;'))].concat(right)
      ], { bd: J.alpha(t.ochre, 0.55), rule: 1, w: o.w, m: o.m });
    };
    /* A block. o: { by, at, ms, run, st: [..], title, reason, sql, strike, after: [body lines], rows: [full rows], edge, first, ml } */
    z.block = function (o) {
      var M = [z.who(o.by)];
      if (o.at) M.push(z.when(o.at, o.ms, o.run));
      (o.st || []).forEach(function (x) { M.push(typeof x === 'string' ? z.st(x) : x); });
      var B = [];
      if (o.title) B.push([S(o.title, c(t.fg, 'font: 600 13px/20px ' + t.sans + '; margin-right: 10px;'))].concat(o.reason ? [S(o.reason, c(t.mutedFg, s13))] : []));
      B = B.concat(z.sql(o.sql, o)).concat(o.after || []);
      var rows = [];
      for (var i = 0; i < Math.max(M.length, B.length); i++) rows.push(z.line(M[i], B[i]));
      rows = rows.concat(o.rows || []);
      var edge = { ochre: t.ochre, red: t.red, rose: ROSE }[o.edge];
      return { s: (o.ml ? 'margin-left: ' + o.ml + 'px;' : '') + 'padding: 10px 16px 12px;' + (o.first ? '' : 'border-top: 1px solid ' + t.border + ';') + (edge ? 'box-shadow: inset 2px 0 0 ' + edge + ';' : ''), ms: 'display: none;', m: [], bs: 'flex: 1; min-width: 0;', rows: rows };
    };
    z.prompt = function (o) {
      o = o || {};
      var box = o.auto ? S('✓', 'display: inline-flex; flex: none; align-items: center; justify-content: center; width: 14px; height: 14px; border-radius: 3px; background: ' + t.primary + '; color: ' + t.onPrimary + '; font: 700 10px/1 ' + t.sans + '; margin: 0 8px 0 16px;')
        : S('', 'display: inline-block; flex: none; width: 14px; height: 14px; box-sizing: border-box; border-radius: 3px; border: 1px solid ' + t.mutedFg + '; margin: 0 8px 0 16px;');
      var b1 = [S('❯ ', c(t.fg, F.q + 'font-weight: 600;')), S('Type SQL, or \\? for commands', c(t.mutedFg, F.q)), S('', 'flex: 1;'), S('✓ ', c(t.green, mm + 'font-weight: 600;')), S(o.ms || '2 ms', c(t.mutedFg, mm)), box, S('Autocommit', c(t.fg, F.q))];
      var rows = [z.line([S('pg 16', '')], b1), z.line([S('postgres@postgres', '')], [])];
      if (o.txn) rows.push(z.line([S('txn 1', c(t.ochre, 'font: 500 11px/16px ' + t.sans + '; padding: 0 5px; border-radius: 4px; background: ' + J.alpha(t.ochre, 0.16) + ';'))], []));
      return { s: (o.ml ? 'margin-left: ' + o.ml + 'px;' : '') + 'padding: 10px 16px 12px; border-top: 1px solid ' + t.border + ';', ms: 'display: none;', m: [], bs: 'flex: 1; min-width: 0;', rows: rows };
    };
    /* A transcript on its own (no window chrome): the blocks, then the prompt. */
    z.term = function (o) { return X.sheet(t, { w: o.w || W1, h: o.h || 300, noTab: true, cap: o.cap, note: o.note, items: o.items }); };

    /* ---------- a whole window: the one bar, the rail, the Database panel under the connection header, the tab, the status bar ---------- */
    z.tabs = function (front, agentState, t1State) {
      return [{ kind: 'scratch', title: 'Shop scratch', c: 'shop' },
        { kind: 'terminal', title: 'Terminal 1', c: 'shop', active: front === 1, state: t1State === undefined ? 'open' : t1State, tw: 120 },
        { kind: 'terminal', title: 'Qa21Bot · Terminal 2', agent: true, c: 'shop', active: front === 2, state: agentState, tw: 180 }];
    };
    z.win = function (o) {
      var TOP = 39, panW = 300, SB = 26, ML = 44 + panW;
      var hr = P.headerRows(t, 'shop', {});
      hr[1] = row(o.l2, [], 'display: flex; align-items: center; overflow: hidden;', 'display: none;', 'align-items: center; padding: 2px 12px 10px 14px; border-bottom: 1px solid ' + t.border + ';');
      var m13 = 'font: 400 13px/20px ' + t.sans + ';';
      var tree = [['customers', '≈ 20k'], ['jnana_tt', '3'], ['orders', '≈ 100k']].map(function (x) { return k.item([S('', 'display: inline-block; flex: none; width: 12px;'), k.icon('table', 14), k.txt(x[0], t.fg, m13)], [k.fix(x[1], t.mutedFg)]); });
      var panel = hr.concat([k.filterRow('Filter, or ? to search', [k.ib('arrow-down-wide-narrow'), k.ib('rotate-cw')], { label: 'Database', head: true }),
        row([k.fix('public', t.mutedFg, 'font: 500 13px/20px ' + t.sans + ';'), k.icon('chevron-down', 12)], [k.fix('3 objects', t.mutedFg)], 'display: flex; align-items: center; gap: 4px;', 'display: flex;', 'align-items: center; padding: 10px 12px 4px 14px;')]).concat(tree);
      var rail = { s: 'position: absolute; left: 0; top: ' + TOP + 'px; bottom: ' + SB + 'px; width: 44px; box-sizing: border-box; padding-top: 6px; background: ' + t.chrome + '; box-shadow: inset -1px 0 0 ' + t.border + ';',
        rows: ['plug', 'database', 'file-text', 'bot'].map(function (n, i) { var on = i === 1; return row([P.ico(n, 18, n === 'bot' ? t.primary : (on ? t.fg : t.mutedFg), { s: 'padding: 9px; border-radius: 6px;' + (on ? 'background: ' + HOV + ';' : '') })], [], 'display: flex; justify-content: center;', 'display: none;', 'gap: 0; justify-content: center; margin-bottom: 2px;'); }) };
      var pan = { s: 'position: absolute; left: 44px; top: ' + TOP + 'px; bottom: ' + SB + 'px; width: ' + panW + 'px; box-sizing: border-box; background: ' + P.WASH(t) + '; border-right: 1px solid ' + t.border + '; overflow: hidden;', rows: panel };
      var sbL = ['PostgreSQL 16.14', 'postgres', 'public', o.auto ? 'Auto-commit' : 'Confirm commits', 'Connections 1 · 1 idle'].map(function (x, i) { return S(x, c(i === 0 ? t.fg : t.mutedFg, 'font: 400 12px/24px ' + t.sans + '; margin-right: 14px; white-space: nowrap;')); });
      var sb = { s: 'position: absolute; left: 0; right: 0; bottom: 0; height: 26px; box-sizing: border-box; padding: 0 12px; background: ' + t.chrome + '; border-top: 1px solid ' + t.border + '; display: flex; align-items: center;',
        rows: [row(sbL, o.sb || [], 'display: flex; align-items: center;', 'display: flex; align-items: center; gap: 0;', 'flex: 1; align-items: center;')] };
      /* The tab's strip (Connected, pid; for an agent's tab its line), under the bar, right of the panel. */
      var strip = [row([S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; background: ' + t.green + '; margin-right: 6px;'), S('Connected', c(t.fg, 'font: 500 12px/18px ' + t.sans + '; margin-right: 10px;')), S('127.0.0.1:5432   pid ' + (o.front === 2 ? '50321' : '50319') + ', own connection', c(t.mutedFg, mm))],
        o.txnWord ? [S(o.txnWord, c(t.ochre, mm)), S('Settings', c(t.fg, mm))] : [S('Settings', c(t.fg, mm))], 'display: flex; align-items: center;', '', 'align-items: center; height: 30px; padding: 0 14px 0 ' + (ML + 16) + 'px; border-bottom: 1px solid ' + t.border + ';')];
      if (o.front === 2) strip.push(row([X.glyph('bot', t.primary, 14), S(o.manual ? 'Manual commit' : 'Autocommit', c(t.mutedFg, mm + 'margin-right: 10px;')), S('Qa21Bot is working in this tab. Watch it here, and type at your prompt too.', c(t.fg, mm))],
        [S('Running code · step 1', c(t.fg, mm)), X.btn(t, 'Stop code run', 'outline', 'height: 22px;')], 'display: flex; align-items: center;', '', 'align-items: center; height: 30px; padding: 0 14px 0 ' + (ML + 16) + 'px; border-bottom: 1px solid ' + t.border + ';'));
      var top = [P.oneBar(t, z.tabs(o.front, o.agentState, o.t1State),{ count: 3, compact: true })].concat(strip);
      var items = o.items.map(function (it) { it.s = 'margin-left: ' + ML + 'px;' + it.s; return it; });
      return X.frame(t, { w: o.w || W1, h: o.h || 560, noTab: true, cap: o.cap, note: o.note, top: top, items: items, ov: [rail, pan, sb], align: 'end', bodyPad: 'padding-bottom: ' + SB + 'px;' });
    };
    /* Line 2's left end, by form (LN board's words). */
    z.l2 = function (form) {
      var B = 'font: 500 12px/18px ' + t.sans + ';';
      var och = function (x) { return S(x, c(t.ochre, B + 'white-space: nowrap;')); };
      var bot = [P.ico('bot', 14, t.primary, { s: 'margin-right: 4px; flex: none;' }), S('Qa21Bot', c(t.primary, 'font: 600 12px/18px ' + t.sans + '; flex: none; margin-right: 4px;'))];
      if (form === 'txn') return [S('', 'display: inline-block; flex: none; width: 9px; height: 9px; box-sizing: border-box; border-radius: 50%; border: 1.75px solid ' + t.ochre + '; margin-right: 6px;'), och('Transaction open 3:02 · 1 write')];
      if (form === 'commit') return [X.pause(t)].concat(bot, [och('waits for your Commit')]);
      if (form === 'agentTxn') return [S('', 'display: inline-block; flex: none; width: 9px; height: 9px; box-sizing: border-box; border-radius: 50%; border: 1.75px solid ' + t.ochre + '; margin-right: 6px;')].concat(bot, [S('·', c(t.mutedFg, 'font: 400 12px/18px ' + t.sans + '; margin: 0 6px 0 2px;')), och('Transaction open 0:12')]);
      return [];
    };
    return z;
  }

  /* A board's plan sheet: the ask, the plan (frontend-design process), checked against the brief and defaults. */
  function planSheet(t, h, ask, plan, check, cap) {
    var it = [P.heading(t, 'The ask (the user, 16 Dec)'), P.para(t, ask, { col: t.fg }), P.heading(t, 'Plan (frontend-design process)', { rule: true }), P.para(t, plan, { col: t.fg })];
    if (check) it.push(P.heading(t, 'Checked against the brief and against generic defaults', { rule: true }), P.para(t, check, { col: t.fg }));
    return X.sheet(t, { w: W1, h: h, noTab: true, cap: cap || DEC, items: it });
  }
  var stc = function (t, x) { var col = x === 'new' ? t.primary : x === 'same' ? t.mutedFg : x === 'removed' ? t.red : t.ochre; return [S(x, c(col, 'font: 600 13px/20px ' + t.sans + ';'))]; };

  /* ---------- TB: tabs in the order you open them ---------- */
  MAKE.tabs = function (t) {
    var T = {
      s: { kind: 'scratch', title: 'Shop scratch', c: 'shop' },
      q1: { kind: 'query', title: 'Query 1', c: 'shop', tw: 100 },
      t1: { kind: 'terminal', title: 'Terminal 1', c: 'shop', tw: 100 },
      or: { kind: 'table', title: 'orders', c: 'shop', tw: 100 },
      q2: { kind: 'query', title: 'Query 2', c: 'shop', tw: 100 },
      t2: { kind: 'terminal', title: 'Qa21Bot · Terminal 2', agent: true, c: 'shop', tw: 170 },
      q3: { kind: 'query', title: 'Query 3', c: 'shop', tw: 100 }
    };
    var tb = function (keys, front, extra) { return keys.map(function (x) { return Object.assign({}, T[x], x === front ? { active: true } : {}, (extra || {})[x] || {}); }); };
    var bar = function (keys, front, o) { o = o || {}; return P.oneBar(t, tb(keys, front, o.extra), { count: keys.length, compact: true, listOn: o.listOn, plusOn: o.plusOn }); };
    var lab = function (x) { return row([S(x, c(t.mutedFg, 'font: 500 12px/18px ' + t.sans + ';'))], [], 'white-space: normal;', '', 'padding: 12px 20px 6px;'); };
    var strip = function (cap, note, bars, h) {
      var items = [];
      bars.forEach(function (b) { items.push({ s: 'padding: 0;', ms: 'display: none;', m: [], bs: '', rows: [lab(b[0]), Object.assign(b[1], { s: b[1].s + 'margin: 0 20px; border: 1px solid ' + t.border + '; border-radius: 6px; overflow: hidden;' })] }); });
      return X.sheet(t, { w: W1, h: h || (16 + bars.length * 80), noTab: true, cap: cap, note: note, items: items });
    };
    var plan = planSheet(t, 280, '“The terminal tabs are sticking to the right. Make them behave like regular tabs.” Only the scratch tab stays pinned first.',
      '• Colour, type, tab anatomy: the approved one bar (phase 21) exactly; nothing new is drawn. The kinds keep their hues (terminal violet, query magenta, table olive), the agent its bare bot.\n• Layout: one list per connection after the pinned scratch tab, in the order the tabs opened. A new tab of any kind goes after the last; select, ⌘⇧[ ⌘⇧], ⌘W, drag, the tab list and ⌘⇧T read that one list.\n• The one bold idea: order means one thing, when you opened it, so a terminal sits where you opened it. Restraint: no new control, shortcut or mark.',
      '• Every behaviour in the request is drawn (TB2–TB6) and listed (TB7); entry points (TB8). Only the decided design is drawn (the user, 16 Dec: no before mocks).\n• Defaults avoided: no kind grouping, no pinned terminals, no “terminals” section; the agent’s tabs follow the same rule as yours.');
    /* The user, 16 Dec: “get rid of the before mocks”: today's kind-sorted strip is gone; only the decided design is drawn. */
    var after = strip('One list in opening order; only scratch is pinned', 'Opened in this order: Query 1, Terminal 1, orders, Query 2, Qa21Bot · Terminal 2; the bar shows them where they opened. Scratch stays first, can’t be dragged or closed (⌘W on it says “The scratch tab stays open.”).',
      [['Opening order', bar(['s', 'q1', 't1', 'or', 'q2', 't2'], 't1')]]);
    var add = strip('A new tab goes after the last, whatever its kind', '+ or ⌘T (a Query tab), + ▾ Terminal (⌃`), ⌘⌥T (Table or view), ⌘O (a file), Result history, and an agent’s open_terminal, open_file or open_table: all go after Qa21Bot · Terminal 2.',
      [['⌘T: Query 3 opens at the end, in front', bar(['s', 'q1', 't1', 'or', 'q2', 't2', 'q3'], 'q3', { plusOn: true })]]);
    var drag = strip('Any tab drags, terminals included', 'Terminal 1 lifted and dropped between orders and Query 2; the gap opens where it will land. Nothing drops before scratch.',
      [['Dragging Terminal 1', bar(['s', 'q1', 'or', 't1', 'q2', 't2'], 't1', { extra: { t1: { drag: true } } })], ['Dropped', bar(['s', 'q1', 'or', 't1', 'q2', 't2'], 't1')]], 190);
    var close = strip('⌘W, then ⌘⇧T: the same for every kind', 'Closing the front tab brings its right-hand neighbour forward (the left one when it was last; scratch when nothing else is left), as browsers do. ⌘⇧T reopens it in the place it had, in front. Close tabs to the right also follows this order.',
      [['Terminal 1 in front', bar(['s', 'q1', 't1', 'or', 'q2', 't2'], 't1')], ['⌘W: orders, its right-hand neighbour, comes forward', bar(['s', 'q1', 'or', 'q2', 't2'], 'or')], ['⌘⇧T: Terminal 1 back between Query 1 and orders', bar(['s', 'q1', 't1', 'or', 'q2', 't2'], 't1')]], 268);
    var list = X.sheet(t, { w: W1, h: 330, noTab: true, cap: 'The tab list (≡ at the bar’s right) in the bar’s order; ⌘⇧[ ⌘⇧] step through it the same way', top: [bar(['s', 'q1', 't1', 'or', 'q2', 't2'], 'q2', { listOn: true })], items: [],
      ov: [P.menu(t, [{ icon: 'notebook-pen', label: 'Shop scratch' }, { icon: 'file-code', label: 'Query 1' }, { icon: 'square-terminal', label: 'Terminal 1' }, { icon: 'table', label: 'orders' }, { icon: 'file-code', label: 'Query 2', sel: true }, { icon: 'square-terminal', label: 'Qa21Bot · Terminal 2' }, '-', { head: 'Recently closed' }, { icon: 'file-code', label: 'Query 4', dim: true, key: '⌘⇧T' }], { pos: 'top: 42px; right: 96px;', w: 280 })] });
    var rules = X.sheet(t, { w: W1, h: 372, noTab: true, cap: 'Every behaviour, today and after', items: P.table(t, [['', 300], ['Today', 520], ['After', 644]], [
      ['Order in the bar', 'By kind: query, file, table; then terminals; then Result history', 'Opening order, one list per connection after scratch'],
      ['A new tab', 'After the last of its kind', 'After the bar’s last tab, any kind, yours or an agent’s'],
      ['Click, ⌘⇧[ ⌘⇧]', 'By kind order', 'By the bar’s order'],
      ['⌘W', 'Neighbour within the kind groups', 'Right-hand neighbour; the left when last; scratch when none'],
      ['Drag', 'Within a kind group; terminals together', 'Anywhere after scratch, any kind'],
      ['Tab list ≡', 'Grouped by kind', 'The bar’s order; recently closed below'],
      ['⌘⇧T', 'Reopens at its kind group’s end', 'Reopens in its place, in front'],
      ['Scratch', 'First, never closes', 'Same: the only pinned tab'],
      ['Restore (session.txt)', 'Kind groups', 'The bar’s order, as it was']
    ]) });
    var ep = X.sheet(t, { w: W1, h: 236, noTab: true, cap: 'Entry points: nothing new opens; every door now places its tab at the end', items: P.table(t, [['Entry point', 420], ['Opens', 760], ['Status', 284]], [
      ['⌘T · + · palette “New query tab” · ⌘O · Scripts panel', 'Query or file tab, at the end', stc(t, 'changed')],
      ['+ ▾ Terminal · ⌃` · header ▾ New terminal here', 'Terminal, at the end (no longer right of every other kind)', stc(t, 'changed')],
      ['⌘⌥T · Database panel (↵, double-click)', 'Table tab, at the end; an open one comes forward where it is', stc(t, 'changed')],
      ['Agent open_terminal · open_file · open_table', 'Its tab, at the end', stc(t, 'changed')],
      ['Tab list ≡ · ⌘⇧[ ⌘⇧] · ⌘W · ⌘⇧T · drag', 'As TB7; no new shortcut, no clash', stc(t, 'changed')]
    ]) });
    return { kicker: 'Phase 21 · tabs · ' + DEC, title: 'TB · Tabs in the order you open them', sub: 'The user, 16 Dec: terminal tabs stick to the right; make them behave like regular tabs. One list per connection in opening order; only the scratch tab is pinned first and never closes. The tab anatomy is phase 21’s, unchanged.', frames: [plan, after, add, drag, close, list, rules, ep] };
  };

  /* ---------- AC: no access levels ---------- */
  /* PF: Preferences › Agents drawn at the dialog's real size (940×712: nav 188, content 752 with 20 padding, Done footer 52),
     before (as built) and after (controls first). Labels left, controls on one right spine, sections as bordered row groups. */
  function PF(t) {
    var z = TK(t), B = t.border, sans = t.sans;
    var F13 = 'font: 400 13px/20px ' + sans + ';', F13m = 'font: 500 13px/20px ' + sans + ';', F12 = 'font: 400 12px/18px ' + sans + ';';
    var p = {};
    p.F13 = F13; p.F12 = F12;
    p.sw = function (on, small) {
      var w = small ? 26 : 30, h = small ? 16 : 18, k = h - 4;
      var x = S('', 'position: relative; display: inline-block; flex: none; width: ' + w + 'px; height: ' + h + 'px; border-radius: ' + (h / 2) + 'px; background: ' + (on ? t.primary : t.muted) + ';' + (on ? '' : 'box-shadow: inset 0 0 0 1px ' + B + ';'));
      x.inner = S('', 'position: absolute; top: 2px; left: ' + (on ? w - k - 2 : 2) + 'px; width: ' + k + 'px; height: ' + k + 'px; border-radius: 50%; background: ' + (on ? t.onPrimary : t.mutedFg) + ';');
      return x;
    };
    p.lab = function (x, s) { return S(x, c(t.fg, F13 + (s || ''))); };
    p.labM = function (x, s) { return S(x, c(t.fg, F13m + (s || ''))); };
    p.hint = function (x, s) { return S(x, c(t.mutedFg, F12 + 'white-space: normal;' + (s || ''))); };
    p.title = function (x) { return S(x, c(t.fg, 'font: 600 15px/22px ' + sans + ';')); };
    p.sec = function (x) { return S(x, c(t.fg, 'font: 600 13px/20px ' + sans + ';')); };
    p.dd = function (x, w) { var d = S(x, c(t.fg, 'position: relative; display: inline-flex; flex: none; align-items: center; height: 28px; box-sizing: border-box; padding: 0 28px 0 10px; white-space: nowrap; width: ' + (w || 200) + 'px; border: 1px solid ' + B + '; border-radius: 6px; font: 400 13px/1 ' + sans + '; background: ' + t.bg + ';')); d.inner = S('⌄', c(t.mutedFg, 'position: absolute; right: 10px; top: 3px; font: 400 13px/16px ' + sans + ';')); return d; };
    p.num = function (v, w) { var d = S(v, c(t.fg, 'position: relative; display: inline-flex; flex: none; align-items: center; height: 28px; box-sizing: border-box; padding: 0 10px; width: ' + (w || 96) + 'px; border: 1px solid ' + B + '; border-radius: 6px; font: 400 13px/1 ' + sans + '; font-variant-numeric: tabular-nums; background: ' + t.bg + ';')); d.inner = S('−   +', c(t.mutedFg, 'position: absolute; right: 9px; top: 5px; font: 400 13px/16px ' + sans + '; white-space: pre;')); return d; };
    p.unit = function (u) { return S(u, c(t.mutedFg, F12 + 'flex: none; width: 36px;')); };
    p.btn = function (x, kind, extra) { return X.btn(t, x, kind || 'outline', extra); };
    p.info = function () { return S('i', c(t.mutedFg, 'display: inline-flex; flex: none; align-items: center; justify-content: center; width: 13px; height: 13px; box-sizing: border-box; border: 1px solid ' + J.alpha(t.mutedFg, 0.7) + '; border-radius: 50%; font: 600 9px/1 ' + sans + '; margin-left: 4px;')); };
    p.R = function (l, r, s, ls) { return row(l, r || [], 'display: flex; align-items: center; gap: 8px; white-space: normal;' + (ls || ''), 'display: flex; align-items: center; gap: 8px;', 'align-items: center;' + (s || '')); };
    /* A setting row: label (and an optional one-line hint under it) at the left, controls on the right spine. */
    p.set = function (label, hint, ctrls, s) {
      return row([p.lab(label)].concat(hint ? [p.hint(hint)] : []), ctrls || [], 'display: flex; flex-direction: column; justify-content: center; white-space: normal;', 'display: flex; align-items: center; gap: 8px;', 'align-items: center; min-height: 44px; box-sizing: border-box; padding: 7px 14px;' + (s || ''));
    };
    /* A section title with an optional one-line muted lead on the same baseline. */
    p.head = function (x, lead, first) { return p.R([p.sec(x)].concat(lead ? [p.hint(lead)] : []), [], 'margin: ' + (first ? 18 : 28) + 'px 0 8px;', 'align-items: baseline; gap: 10px;'); };
    /* A group: rows inside one hairline box, divided by hairlines. */
    p.group = function (rows) {
      var n = rows.length;
      return rows.map(function (r, i) {
        var rr = Object.assign({}, r);
        rr.s = r.s + 'border-left: 1px solid ' + B + '; border-right: 1px solid ' + B + '; border-top: 1px solid ' + B + ';' + (i === n - 1 ? 'border-bottom: 1px solid ' + B + ';' : '') +
          'border-radius: ' + (n === 1 ? '8px' : i === 0 ? '8px 8px 0 0' : i === n - 1 ? '0 0 8px 8px' : '0') + ';';
        return rr;
      });
    };
    /* Table parts: a row is a grid (one template per table, so every column lands on the same x in every row); spans take
       'grid-column: span n' through p.span. The trailing action lane is a fixed 72 px. */
    p.span = function (x, n) { var y = Object.assign({}, x); y.s = (y.s || '') + 'grid-column: span ' + n + ';'; return y; };
    p.trow = function (tpl, spans, lane, s) { return row(spans, lane || [], 'display: grid; grid-template-columns: ' + tpl + '; align-items: center; white-space: nowrap; column-gap: 0;', 'display: flex; align-items: center; justify-content: flex-end; gap: 8px; width: 72px;', 'align-items: center; min-height: 44px; box-sizing: border-box; padding: 6px 14px; gap: 12px;' + (s || '')); };
    p.hd = function (x, info) { var y = S(x, c(t.mutedFg, 'font: 500 12px/16px ' + sans + '; display: inline-flex; align-items: center; white-space: normal;')); if (info) y.inner = p.info(); return y; };
    p.th = function (tpl, spans) { return p.trow(tpl, spans, [], 'min-height: 30px; padding: 6px 14px; background: ' + t.chrome + ';'); };
    p.two = function (a, b, mono) { var y = S(a, c(t.fg, F13 + 'overflow: hidden; text-overflow: ellipsis;')); y.inner = S(b, c(t.mutedFg, (mono ? 'font: 400 11px/16px ' + t.mono : F12) + '; margin-left: 8px;')); return y; };
    p.tip = function (left, top, lines, w) { return { s: 'position: absolute; left: ' + left + 'px; top: ' + top + 'px; width: ' + (w || 300) + 'px; box-sizing: border-box; padding: 8px 10px; background: ' + t.popover + '; border: 1px solid ' + B + '; border-radius: 6px; box-shadow: 0 8px 20px ' + J.alpha('#000000', t.dark ? 0.5 : 0.16) + '; display: flex; flex-direction: column; gap: 3px;', rows: lines.map(function (x) { return p.R([S(x, c(t.fg, F12 + 'white-space: normal;'))]); }) }; };
    p.bot = function (name) { return [X.glyph('bot', t.primary, 14), S(name || 'Qa21Bot', c(t.fg, F13))]; };
    /* The dialog: content ovs (already placed), nav, Done footer, a scrollbar, and the notes panel beyond the dialog's right edge. */
    p.dialog = function (o) {
      var navNames = ['General', 'Editor', 'Results', 'History', 'Terminal', 'Agents', 'Scripts', 'Keyboard shortcuts', 'About'];
      var nav = { s: 'position: absolute; left: 0; top: 0; height: 712px; width: 188px; box-sizing: border-box; background: ' + t.chrome + '; border-right: 1px solid ' + B + '; padding-top: 10px;',
        rows: [p.R([p.sec('Preferences')], [], 'padding: 8px 16px 10px;')].concat(navNames.map(function (n) { return p.R([S(n, c(t.fg, 'font: 400 13px/30px ' + sans + ';'))], [], 'margin: 0 8px; padding: 0 8px; border-radius: 6px;' + (n === 'Agents' ? 'background: ' + t.sel + ';' : '')); })) };
      var foot = { s: 'position: absolute; left: 188px; top: 660px; width: 752px; height: 52px; box-sizing: border-box; padding: 0 12px; background: ' + t.bg + '; display: flex; align-items: center; justify-content: flex-end;', rows: [p.R([], [p.btn('Done', 'primary')])] };
      var th = Math.round(660 * 660 / o.total), ty = Math.round((o.scroll || 0) / o.total * 660);
      var bar = { s: 'position: absolute; left: 932px; top: ' + (ty + 2) + 'px; width: 5px; height: ' + (th - 4) + 'px; border-radius: 3px; background: ' + J.alpha(t.mutedFg, 0.4) + ';', rows: [] };
      var edge = { s: 'position: absolute; left: 940px; top: 0; height: 712px; right: 0; box-sizing: border-box; padding: 22px 26px; background: ' + t.chrome + '; border-left: 1px dashed ' + B + '; display: flex; flex-direction: column; gap: 10px;',
        rows: [p.R([S(o.side || 'Notes', c(t.mutedFg, 'font: 500 11px/16px ' + sans + '; letter-spacing: 0.06em; text-transform: uppercase;'))])].concat((o.notes || []).map(function (x) { return p.R([S(x, c(t.fg, F12 + 'white-space: normal;'))]); }))
          /* Hover states drawn here, beside the page, so the page itself stays unobscured. */
          .concat([].concat.apply([], (o.tips || []).map(function (tp) {
            var n = tp.lines.length;
            return [p.R([S(tp.label, c(t.mutedFg, F12 + 'white-space: normal;'))], [], 'margin-top: 8px;')].concat(tp.lines.map(function (x, i) {
              return p.R([S(x, c(t.fg, F12 + 'white-space: normal;'))], [], 'margin-top: ' + (i ? -10 : 0) + 'px; padding: ' + (i ? 2 : 8) + 'px 12px ' + (i === n - 1 ? 8 : 2) + 'px; background: ' + t.popover + '; border: 1px solid ' + B + ';' + (i ? 'border-top: none;' : '') + (i < n - 1 ? 'border-bottom: none;' : '') + 'border-radius: ' + (n === 1 ? '6px' : i === 0 ? '6px 6px 0 0' : i === n - 1 ? '0 0 6px 6px' : '0') + '; max-width: 380px;');
            }));
          }))) };
      return X.sheet(t, { w: W1, h: 712, noTab: true, cap: o.cap, note: o.note, items: [], ov: o.ov.concat([foot, nav, bar, edge]).concat(o.over || []) });
    };
    return p;
  }

  MAKE.access = function (t) {
    var z = TK(t), mm = z.mm, s13 = z.s13;
    var sw = function (on) { var x = S('', 'position: relative; display: inline-block; flex: none; width: 30px; height: 18px; border-radius: 9px; background: ' + (on ? t.primary : t.muted) + ';' + (on ? '' : 'box-shadow: inset 0 0 0 1px ' + t.border + ';')); x.inner = S('', 'position: absolute; top: 2px; left: ' + (on ? 14 : 2) + 'px; width: 14px; height: 14px; border-radius: 50%; background: ' + (on ? t.onPrimary : t.mutedFg) + ';'); return x; };
    var hd = function (x, size) { return S(x, c(t.fg, 'font: 600 ' + (size || 13) + 'px/20px ' + t.sans + ';')); };
    var nt = function (x) { return S(x, c(t.mutedFg, s13 + 'white-space: normal;')); };
    var R = function (l, r, s) { return row(l, r || [], 'display: flex; align-items: center; gap: 8px; white-space: normal;', 'display: flex; align-items: center; gap: 8px;', 'align-items: center;' + (s || '')); };
    var dd = function (x, w) { return S(x + '  ⌄', c(t.fg, 'display: inline-flex; flex: none; align-items: center; height: 24px; box-sizing: border-box; padding: 0 10px; width: ' + (w || 180) + 'px; border: 1px solid ' + t.border + '; border-radius: 6px; font: 500 12px/1 ' + t.sans + '; background: ' + t.bg + ';')); };
    var nav = function (names, sel, title) {
      var rows = title ? [R([hd(title, 13)], [], 'padding: 18px 16px 10px;')] : [];
      return { s: 'position: absolute; left: 0; top: 0; bottom: 0; width: 190px; box-sizing: border-box; background: ' + t.chrome + '; border-right: 1px solid ' + t.border + '; padding-top: ' + (title ? 0 : 14) + 'px;',
        rows: rows.concat(names.map(function (n) { return R([S(n, c(t.fg, 'font: 400 13px/30px ' + t.sans + ';'))], [], 'margin: 0 8px; padding: 0 8px; border-radius: 6px;' + (n === sel ? 'background: ' + t.sel + ';' : '')); })) };
    };
    var col = function (pos, rows) { return { s: 'position: absolute; ' + pos + ' display: flex; flex-direction: column; gap: 6px;', rows: rows }; };
    /* AC2: Preferences › Agents as built today, without Access by environment (and with WC's Always allow table). */
    var th = function (cells) { return R(cells.map(function (x) { return S(x[0], c(t.mutedFg, 'font: 500 12px/16px ' + t.sans + '; flex: none; width: ' + x[1] + 'px; white-space: normal;')); }), [], 'padding: 8px 12px; background: ' + t.chrome + '; border: 1px solid ' + t.border + '; border-radius: 8px 8px 0 0;'); };
    var trow = function (cells, last) { return R(cells, [], 'padding: 8px 12px; border: 1px solid ' + t.border + '; border-top: none;' + (last ? 'border-radius: 0 0 8px 8px;' : '')); };
    var cellW = function (sp, w) { return Object.assign(sp, { s: sp.s + 'flex: none; width: ' + w + 'px;' }); };
    var grant = function (on, word, w) { var a = S(word, c(on ? t.primary : t.mutedFg, mm)); a.s += 'flex: none; width: ' + w + 'px; display: inline-flex; align-items: center;'; return [sw(on), a]; };
    var agentRow = function () {
      return trow([S('›', c(t.mutedFg, s13 + 'flex: none; width: 14px;')), S('Qa21Bot', c(t.primary, s13 + 'flex: none; width: 62px;')), S('Shop · Development', c(t.mutedFg, mm + 'flex: none; width: 126px;'))]
        .concat(grant(true, 'Since 16 Dec', 382)).concat([S('', 'flex: 1;'), X.btn(t, 'Revoke', 'xs')]), true);
    };
    var top = col('left: 218px; right: 28px; top: 18px;', [
      R([hd('Agents', 15)], [S('Let agents connect', c(t.fg, 'font: 500 13px/20px ' + t.sans + ';')), sw(true)]),
      R([nt('Let AI agents such as Claude Code use Jnana over MCP. An agent works in its own terminal tab, so you can watch every statement, and everything it sends is in Activity and Result history.')], [], 'max-width: 640px;'),
      R([hd('Always allow')], [], 'margin-top: 10px;'),
      R([nt('What runs without asking, per connection. Yours and each agent’s are separate. An agent’s apply on every connection, Production included; yours never apply on Production: your commits there ask every time.')]),
      R([hd('Yours', 13), nt('Set with Always allow on your own Commit bar or Jnana’s questions.')], [], 'margin-top: 4px;'),
      R([nt('Nothing yet: your commits and Jnana’s questions ask every time.')]),
      R([hd('Agents', 13), nt('One agent on one connection. Always allow writes also covers the agent’s COMMIT: its writes and its commits run without asking.')], [], 'margin-top: 4px;'),
      th([['', 14], ['Agent, connection', 196], ['Writes · UPDATE, INSERT, MERGE, DELETE, TRUNCATE, CREATE, ALTER, DROP, …, and its COMMIT', 420]]),
      agentRow()
    ]);
    var left = col('left: 218px; width: 470px; top: 400px;', [
      R([hd('Bring Jnana to the front')]), R([nt('When an agent asks you to run something. Never while you have a dialog open.')]), R([dd('When an agent needs you', 210)], [], 'margin-bottom: 12px;'),
      R([hd('Notify me when an agent waits for me')], [sw(true)]), R([nt('Only while Jnana is in the background. On by default.')], [], 'margin-bottom: 12px;'),
      R([hd('Terminals per agent per connection')], [dd('2', 64)], 'margin-bottom: 12px;'),
      R([hd('What an agent can do')]),
      R([nt('• See connection names, schemas and tables')]),
      R([nt('• Open terminal tabs and run statements: reads run at once; each write asks with its card, unless you chose Always allow. A connection’s Read-only switch keeps it to reads. Each statement comes with the agent’s reason.')]),
      R([nt('• Read results and Result history')])
    ]);
    var right = col('left: 726px; right: 28px; top: 400px;', [
      R([hd('Connect Claude Code')]), R([nt('Run this once in a shell. Other MCP clients start the same command over stdio.')]),
      R([S('claude mcp add jnana -- jnana mcp', c(t.fg, z.F.res + 'flex: 1;'))], [X.btn(t, 'Copy', 'ghost')], 'padding: 8px 12px; background: ' + t.chrome + '; border: 1px solid ' + t.border + '; border-radius: 6px; margin-bottom: 12px;'),
      R([hd('Allowed clients')]),
      R([S('●', c(t.green, 'font-size: 8px;')), hd('Claude Code'), nt('Connected now. Allowed 14 December.')], [X.btn(t, 'Remove', 'xs')], 'padding: 10px 12px; border: 1px solid ' + t.border + '; border-radius: 8px;')
    ]);
    var done = { s: 'position: absolute; right: 20px; bottom: 16px;', rows: [R([], [X.btn(t, 'Done', 'primary')])] };
    var prefs = X.sheet(t, { w: W1, h: 760, noTab: true, cap: 'Preferences › Agents: the page as built, without “Access by environment”', note: 'Gone: the Access by environment section (Production No access, Staging and Development Ask before writes, Local Read and write, No environment set). Its column now starts at Bring Jnana to the front. The Always allow note loses “Production never appears here”: an agent’s Always allow applies on Production too; yours still never does. The table is WC’s: one Writes toggle per agent, which also covers its COMMIT; no Commits column.',
      items: [], ov: [nav(['General', 'Editor', 'Results', 'History', 'Terminal', 'Agents', 'Scripts', 'Keyboard shortcuts', 'About'], 'Agents', 'Preferences'), top, left, right, done] });
    /* AC3: the connection dialog, Safety and agents page, without its Agents field. */
    var seg = function (opts, on) { return opts.map(function (x, i) { return S(x, c(i === on ? t.fg : t.mutedFg, 'display: inline-flex; flex: none; align-items: center; height: 24px; padding: 0 12px; font: 500 12px/1 ' + t.sans + ';' + (i === on ? 'background: ' + t.bg + '; border-radius: 5px; box-shadow: 0 0 0 1px ' + t.border + ';' : ''))); }); };
    var tog = function (name, help, on, line) { return [R([hd(name)], [sw(on)], 'margin-top: 6px;'), R([nt(help)], [], line ? 'padding-bottom: 12px; border-bottom: 1px solid ' + t.border + ';' : '')]; };
    var input = function (x, w) { return S(x, c(t.fg, z.F.res + 'display: inline-flex; align-items: center; flex: none; width: ' + w + 'px; height: 28px; box-sizing: border-box; padding: 0 10px; border: 1px solid ' + t.border + '; border-radius: 6px; background: ' + t.bg + ';')); };
    var page = col('left: 218px; right: 28px; top: 18px;', [
      R([hd('Safety and agents', 15)]), R([nt('Commits, lost sessions, big results, and what agents may do.')], [], 'margin-bottom: 8px;')]
      .concat(tog('Read-only', 'Only statements that read run here. Writes are blocked.', false))
      .concat(tog('Confirm commits', 'Writes run in a transaction and wait for Commit or Roll back.', true, true))
      .concat([R([hd('Reconnect')], [], 'margin-top: 6px;'), R(seg(['Automatic', 'Manual'], 0), [],'gap: 0; padding: 2px; background: ' + t.muted + '; border-radius: 7px; align-self: flex-start;'),
        R([nt('Manual: after a lost session nothing runs until you choose Reconnect, and you see what was lost first. Automatic: the next statement reconnects. Production connections start on Manual.')]),
        R([S('Row limit', c(t.fg, s13 + 'flex: none; width: 260px;')), S('Statement timeout (optional)', c(t.fg, s13))], [], 'margin-top: 6px;'),
        R([input('10000', 248), S('', 'flex: none; width: 4px;'), input('', 248)])])
      .concat(tog('Keep results', 'History keeps small read results of this connection on this machine. Run records are kept either way; turning it off keeps no new rows.', true))
    );
    var foot = { s: 'position: absolute; left: 190px; right: 0; bottom: 0; height: 52px; box-sizing: border-box; padding: 0 20px; border-top: 1px solid ' + t.border + '; display: flex; align-items: center;', rows: [R([nt('Editing Shop.')], [X.btn(t, 'Cancel', 'outline'), X.btn(t, 'Save', 'primary')], 'flex: 1;')] };
    var dlg = X.sheet(t, { w: W1, h: 620, noTab: true, cap: 'The connection dialog, Safety and agents: no Agents field', note: 'Gone from the end of the page: the Agents field (“As its environment (Ask before writes)” ▾, its per-connection choices, “Was:” and the Production note). What limits agents here is the Read-only switch, the same switch that limits you. The rest of the page is unchanged.',
      items: [], ov: [nav(['Connection', 'Safety and agents', 'SSH tunnel', 'TLS', 'PostgreSQL session', 'Connections'], 'Safety and agents'), page, foot] });
    var rule = X.sheet(t, { w: W1, h: 356, noTab: true, cap: 'The rule: the same on every connection, Production included', items: P.table(t, [['Environment', 210], ['An agent’s reads', 200], ['An agent’s writes', 270], ['Always allow writes (an agent’s)', 260], ['Your own commits', 270], ['Read-only switch on', 254]], [
      ['Production', 'Run at once', 'Each asks with the write card', 'Run without asking (the grant covers every connection)', 'Always confirm (no Autocommit tick)', 'Reads only, agents and you'],
      ['Staging', 'Run at once', 'Each asks with the write card', 'Run without asking', 'The Autocommit tick', 'Reads only, agents and you'],
      ['Development', 'Run at once', 'Each asks with the write card', 'Run without asking', 'The Autocommit tick', 'Reads only, agents and you'],
      ['Local', 'Run at once', 'Each asks with the write card', 'Run without asking', 'The Autocommit tick', 'Reads only, agents and you'],
      ['No environment set', 'Run at once', 'Each asks with the write card', 'Run without asking', 'The Autocommit tick', 'Reads only, agents and you']
    ]).concat([P.para(t, 'Until today: Production gave agents no access, Staging and Development asked before writes, Local let them read and write, and each connection could override its environment in the dialog. All of that goes (“keep it uniform”, the user, 16 Dec): no levels, no override, no special treatment of Production writes. Agent permissions are Jnana’s, not a connection’s (the user, 16 Dec): an agent’s Always allow writes is one switch in Preferences › Agents and covers its writes on every connection. The only per-connection limit is the connection’s Read-only switch, which applies to everyone. An agent’s statements get no safety questions from Jnana (the user, 16 Dec): the write card or Always allow writes decides. The environment still colours the header and the bar. Jnana never asks you Allow or Always allow; your own commits follow the Autocommit tick in the terminal and editor (the user, 16 Dec: the dialog’s Confirm commits switch goes). Production has no Autocommit checkbox, so it always confirms.', { pad: '12px 20px', col: t.fg })]) });
    var ep = X.sheet(t, { w: W1, h: 584, noTab: true, cap: 'What goes, and the entry points', items: P.table(t, [['Where', 420], ['Today', 520], ['After', 400], ['Status', 124]], [
      ['Preferences › Agents (⌘, › Agents)', 'Access by environment, five rows with a level each', 'No section', stc(t, 'removed')],
      ['Connection dialog › Safety and agents (⌘N, header ▾ Edit Shop…)', 'Agents field ▾ (as its environment, or a level)', 'No agent settings at all; the page is “Safety”: Read-only (as today), then Sessions and results', stc(t, 'removed')],
      ['Connection dialog › Safety › Confirm commits', 'A switch (locked on for Production)', 'Gone: your commits follow the Autocommit tick; Production has no Autocommit checkbox, so it always confirms', stc(t, 'removed')],
      ['Preferences › Agents › Agents table', 'Allowed clients and Always allow (per connection), two sections', 'One table, one row per agent; one Always allow writes switch per agent, Jnana-wide; Add to Claude Code its foot row; Let agents connect top right', stc(t, 'changed')],
      ['Jnana’s questions on an agent’s statement (› on its row; the question before a statement runs)', 'Safety questions per agent: commit-by-themselves, every-row UPDATE or DELETE, DROP', 'Gone: no safety questions on an agent’s statements; the write card or Always allow writes decides', stc(t, 'removed')],
      ['Revoke an agent’s Always allow', 'Revoke per connection', 'Turn the agent’s switch off (everywhere at once)', stc(t, 'changed')],
      ['An agent’s terminal strip', '“Ask before writes” (the level’s word)', 'No word; “Read-only” on a read-only connection', stc(t, 'changed')],
      ['Preferences › Agents › Always allow note', '“Production never appears here”', 'An agent’s grants apply everywhere; there is no Always allow of yours (Jnana never asks you)', stc(t, 'changed')],
      ['Preferences › Agents › Yours (your own Always allow)', 'My commits, Statements that commit by themselves, Every-row UPDATE or DELETE, DROP, per connection', 'Gone: Jnana never asks you Allow or Always allow; your commits follow the Autocommit tick', stc(t, 'removed')],
      ['Agent told it can’t write (no access)', 'Refused on Production and on read-only connections', 'Refused only on read-only connections, with that reason', stc(t, 'changed')],
      ['Shortcuts', 'None', 'None added; no clash', stc(t, 'same')]
    ]) });
    /* ---- Preferences › Agents, before and after, at 940×712 ---- */
    var p = PF(t), B = t.border;
    var m13 = function (x, s) { return S(x, c(t.mutedFg, p.F13 + 'white-space: normal;' + (s || ''))); };
    var at = function (left, width, top, rows) { return { s: 'position: absolute; left: ' + left + 'px; width: ' + width + 'px; top: ' + top + 'px; display: flex; flex-direction: column;', rows: rows }; };
    /* Before: today's page (agents.rs + always_allow.rs), header, Always allow, then two columns. */
    var beforeOv = function (sc) {
      var TOPY = 20 - sc, COLY = TOPY + 376;
      var top = at(208, 712, TOPY, [
        row([p.title('Agents'), m13('Let AI agents such as Claude Code use Jnana over MCP. An agent works in its own terminal tab, so you can watch every statement, and everything it sends is in Activity and Result history.')], [p.labM('Let agents connect'), p.sw(true)], 'display: flex; flex-direction: column; gap: 4px; white-space: normal;', 'display: flex; align-items: center; gap: 8px; padding-top: 2px;', 'gap: 24px;'),
        row([p.sec('Always allow'), m13('What runs without asking, per connection. Yours and each agent’s are separate. Yours never apply on Production; an agent’s do.')], [], 'display: flex; flex-direction: column; gap: 2px; white-space: normal;', '', 'margin-top: 20px;'),
        p.R([p.labM('Yours'), m13('Set with Always allow on your own Commit bar or Jnana’s questions.')], [], 'margin-top: 12px;'),
        p.R([m13('Nothing yet: your commits and Jnana’s questions ask every time.')], [], 'margin-top: 8px;'),
        p.R([p.labM('Agents', 'flex: none;'), m13('One agent on one connection. A write allowed carries its commit: the agent never asks to commit.')], [], 'margin-top: 12px; margin-bottom: 8px; align-items: flex-start;')
      ].concat(p.group([
        p.th('158px 1fr', [p.hd('Agent, connection'), p.hd('Writes · INSERT, UPDATE, MERGE, DELETE, TRUNCATE, CREATE, ALTER, DROP, and committing them')]),
        p.trow('14px 144px 34px 1fr', [S('›', c(t.mutedFg, p.F13)), S('Qa21Bot', c(t.primary, p.F13)), p.sw(true, true), S('Since 16 Dec', c(t.primary, p.F12))], [p.btn('Revoke', 'xs')])
      ])));
      var L = at(208, 340, COLY, [
        p.R([p.labM('Bring Jnana to the front')]), p.R([m13('When an agent asks you to run something. Never while you have a dialog open.')], [], 'margin-top: 2px;'), p.R([p.dd('When an agent needs you', 196)], [], 'margin-top: 8px;'),
        row([p.labM('Notify me when an agent waits for me'), m13('Only while Jnana is in the background. On by default.')], [p.sw(true)], 'display: flex; flex-direction: column; gap: 2px; white-space: normal;', '', 'margin-top: 20px;'),
        p.R([p.labM('Terminals per agent per connection')], [p.num('2', 90)], 'margin-top: 20px; padding: 10px 12px; border: 1px solid ' + B + '; border-radius: 8px;'),
        p.R([p.sec('Code runs')], [], 'margin-top: 20px;'), p.R([m13('An agent’s code run stops when it reaches one of these. Waiting for you doesn’t count.')], [], 'margin-top: 8px;')
      ].concat([['Code time', '30', 's', 'Default 30 s.'], ['Whole run', '30', 'min', 'Default 30 min.'], ['Memory', '96', 'MB', 'Default 64 MB.'], ['Steps', '200', 'steps', 'Default 200 steps.']].map(function (x, i) {
        return row([p.lab(x[0]), S(x[3], c(t.mutedFg, 'font: 400 11px/16px ' + t.sans + ';'))], [p.num(x[1], 84), p.unit(x[2]), p.btn('Reset to default', 'xs', x[1] === '96' ? '' : 'color: ' + J.alpha(t.mutedFg, 0.6) + ';')], 'display: flex; flex-direction: column; white-space: normal;', '', 'margin-top: 12px; align-items: center;');
      })).concat([
        p.R([m13('Agents saved 4 pieces of code for reuse ·', 'flex: none;'), p.btn('Clear', 'ghost', 'height: 20px; padding: 0 4px; margin-left: 0;')], [], 'margin-top: 8px;'),
        p.R([p.sec('What an agent can do')], [], 'margin-top: 20px;'),
        p.R([p.lab('• See connection names, schemas and tables')], [], 'margin-top: 6px;'),
        p.R([p.lab('• Open terminal tabs and run statements. Reads run; each write waits for your Allow unless you always allow it there, and a read-only connection refuses it. Each statement comes with the agent’s reason, shown above it in the tab and in Activity.', 'white-space: normal;')], [], 'margin-top: 4px;'),
        p.R([p.lab('• Read results and Result history')], [], 'margin-top: 4px;'),
        p.R([m13('It never sees passwords, changes connections or preferences, or uses the rest of the app.')], [], 'margin-top: 6px;')
      ]));
      var Rc = at(580, 340, COLY, [
        p.R([p.sec('Connect Claude Code')]), p.R([m13('Run this once in a shell. Other MCP clients start the same command over stdio.')], [], 'margin-top: 8px;'),
        p.R([S('claude mcp add jnana -- /Applications/Jnana.app/Contents/MacOS/jnana --mcp', c(t.fg, 'font: 400 11px/16px ' + t.mono + '; white-space: normal; word-break: break-all;'))], [p.btn('Copy', 'xs')], 'margin-top: 8px; align-items: flex-start; padding: 6px 6px 6px 12px; background: ' + t.muted + '; border: 1px solid ' + B + '; border-radius: 6px;'),
        p.R([p.sec('Allowed clients')], [], 'margin-top: 20px;'),
        row([(function () { var d = S('Claude Code', c(t.fg, p.F13 + 'font-weight: 500; display: inline-flex; flex-direction: row-reverse; justify-content: flex-end; align-items: center; gap: 6px;')); d.inner = S('', 'display: inline-block; width: 6px; height: 6px; border-radius: 50%; background: ' + t.primary + ';'); return d; })(), S('/usr/local/bin/claude', c(t.mutedFg, 'font: 400 11px/16px ' + t.mono + ';')), m13('Connected now. Allowed today at 09:12.')], [p.btn('Remove', 'outline')], 'display: flex; flex-direction: column; gap: 2px; white-space: normal;', '', 'margin-top: 8px; padding: 8px 8px 8px 14px; border: 1px solid ' + B + '; border-bottom: none; border-radius: 8px 8px 0 0; align-items: flex-start;'),
        row([p.labM('Agent mode without asking'), S('Turns agent mode on for it on every connection except Production, after restarts too. What it may run without asking is set in Always allow.', c(t.mutedFg, 'font: 400 11px/16px ' + t.sans + '; white-space: normal;'))], [p.sw(false)], 'display: flex; flex-direction: column; white-space: normal; padding: 8px 0 8px 10px; border: 1px solid ' + B + '; border-right: none; border-radius: 6px 0 0 6px;', 'align-self: stretch; align-items: flex-start; padding: 10px 10px 0 0; border: 1px solid ' + B + '; border-left: none; border-radius: 0 6px 6px 0;', 'gap: 0; padding: 0 8px 8px 14px; border: 1px solid ' + B + '; border-top: none; border-radius: 0 0 8px 8px;'),
        p.R([m13('A client you remove has to ask again next time it connects.')], [], 'margin-top: 8px;')
      ]);
      return [top, L, Rc];
    };
    var BEFORE_TOTAL = 1220;
    var bOpen = p.dialog({ total: BEFORE_TOTAL, scroll: 0, ov: beforeOv(0), side: 'Before · what reads as documentation',
      cap: 'Before: Preferences › Agents as built, at open (940×712)',
      notes: ['Opens on paragraphs: the header lead is three lines, Always allow adds a rule sentence, Yours and Agents each carry a sentence beside their titles.', 'The Writes column header is a 90-character keyword list.', 'Two columns with unequal content: the left runs far past the right, so the eye zig-zags and the bottom is one-sided.', 'Controls sit in four different places: switch at the top right, dropdown under its label, a number in its own box, Reset buttons squeezed in a 340 px column.', 'Mixed widths: the Terminals box, the command box and the client box each have their own frame and padding.'] });
    var bEnd = p.dialog({ total: BEFORE_TOTAL, scroll: 560, ov: beforeOv(560), side: 'Before · scrolled to the end',
      cap: 'Before: the same page scrolled to the end',
      notes: ['“What an agent can do” is a description, not a setting: three bullets (one of them five lines) and a closing sentence.', 'The client’s “Agent mode without asking” is a box inside a box, with a two-sentence note.', 'Code runs: four number fields, each with “Reset to default”, between paragraphs.', 'Nothing on the page groups related settings: titles, notes and controls all share one weight of spacing.'] });

    /* After: controls first; one column; four short sections. */
    var cmd = 'claude mcp add jnana -- /Applications/Jnana.app/Contents/MacOS/jnana --mcp';
    var AAT = '18px 22px 128px 180px 34px 1fr';
    /* The merged Agents table (one row per allowed client): agent and program, status, and its Always allow writes: one
       switch per agent, Jnana-wide (the user, 16 Dec: agent permissions are not tied to connections), with Since; turning it
       off takes the grant back. Remove. No › row (no safety questions on an agent's statements) and no Agent mode column
       (the user, 16 Dec: there is no agent mode; allowing the agent once is the permission). */
    var AGT = '22px 1fr 120px 34px 108px';
    var who = function (open, name, path) { return [X.glyph('bot', t.primary, 14), p.two(name, path, true)]; };
    var agentsTable = function () {
      return [
        p.th(AGT, [p.span(p.hd('Agent'), 2), p.hd('Status'), p.span(p.hd('Always allow writes', true), 2)]),
        p.trow(AGT, who(false, 'Qa21Bot', '/usr/local/bin/claude').concat([p.hint('Connected now'), p.sw(true, true), p.hint('Since 16 Dec')]), [p.btn('Remove', 'xs')]),
        p.trow(AGT, who(false, 'Claude Code', '/opt/claude').concat([p.hint('Last 14 Dec'), p.sw(true, true), p.hint('Since 14 Dec')]), [p.btn('Remove', 'xs')]),
        p.trow(AGT, who(false, 'Cursor', '/Applications/Cursor.app').concat([p.hint('Allowed today'), p.sw(false, true), p.hint('Asks')]), [p.btn('Remove', 'xs')])
      ];
    };
    var afterRows = function () {
      var lim = function (name, v, u, d, off) { return p.set(name, 'Default ' + d, [p.num(v, 96), p.unit(u), p.btn('Reset', 'ghost', off ? '' : 'color: ' + J.alpha(t.mutedFg, 0.55) + ';')]); };
      return [
        /* The user, 16 Dec: Let agents connect belongs in the header's top-right corner, as today; no Connecting section. */
        p.R([p.title('Agents'), p.info()], [p.lab('Let agents connect'), p.sw(true)], '', 'gap: 4px;'),
        p.R([p.hint('AI agents such as Claude Code, over MCP')], [], 'margin-top: 2px;')
      /* The user, 16 Dec (on AC): Always allow “should not be in the last”, and “Allowed clients and always allowed table can be
         merged”: one Agents table, first; Add to Claude Code is its foot row. */
      ].concat([p.head('Agents', 'Allowed clients, and what each may run without asking')]).concat(p.group(agentsTable().concat([
        row([p.lab('Add to Claude Code'), S(cmd, c(t.mutedFg, 'font: 400 11px/16px ' + t.mono + '; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;'))], [p.btn('Copy command')], 'display: flex; flex-direction: column; justify-content: center; white-space: normal;', 'display: flex; align-items: center; gap: 8px;', 'align-items: center; min-height: 44px; box-sizing: border-box; padding: 7px 14px; background: ' + t.chrome + ';')
      /* The user, 16 Dec: no Yours table; Jnana never asks you Allow or Always allow. */
      ]))).concat([p.head('While agents work')]).concat(p.group([
        p.set('Notify me when an agent waits', 'Only while Jnana is in the background', [p.sw(true)]),
        p.set('Bring Jnana to the front', 'Never while a dialog is open', [p.dd('When an agent needs you', 210)]),
        p.set('Terminals per agent per connection', '1 to 5', [p.num('2', 96)])
      ])).concat([p.head('Code runs', 'A run stops at the first limit it reaches')]).concat(p.group([
        lim('Code time', '30', 's', '30 s'), lim('Whole run', '30', 'min', '30 min'), lim('Memory', '96', 'MB', '64 MB', true), lim('Steps', '200', 'steps', '200'),
        p.set('Saved code', '4 pieces kept for reuse', [p.btn('Clear…')])
      ])).concat([p.R([], [], 'height: 20px;')]);
    };
    var AFTER_TOTAL = 960;
    var aOpen = p.dialog({ total: AFTER_TOTAL, scroll: 0, ov: [at(208, 712, 20, afterRows())], side: 'Approved · controls first',
      tips: [{ label: 'Tooltip of the ⓘ beside “Agents” (hovered):', lines: ['What agents can do', '✓  See connection names, schemas and tables', '✓  Work in any tab, yours included: reads run, each write asks', '✓  Read results and Result history', '✕  Never see passwords or change connections or preferences'] },
        { label: 'Tooltip of Always allow writes ⓘ:', lines: ['INSERT, UPDATE, MERGE, DELETE, TRUNCATE, CREATE, ALTER, DROP, code blocks, and committing them, on every connection. A read-only connection still refuses them.'] }],
      cap: 'Preferences › Agents at open (940×712)',
      notes: ['One column, one spine: labels left, controls right. Each row: label, at most one muted hint, control.', 'Let agents connect sits in the header’s top-right corner, as today. Sections: Agents (first, not last), While agents work, Code runs. No Yours table: Jnana never asks you Allow or Always allow. Add to Claude Code is the Agents table’s foot row.', 'Agents merges Allowed clients and the agents’ Always allow: one row per client with program, status, and one Always allow writes switch with Since. No Agent mode column: there is no agent mode (the user, 16 Dec); allowing the agent once is the permission. The grant is per agent, Jnana-wide, on every connection (the user, 16 Dec: agent permissions are not tied to connections). Turning the switch off takes it back. No › row: Jnana asks no safety questions on an agent’s statements (the user, 16 Dec).', 'Remove’s tooltip: “Disconnects it and drops its Always allow. It asks again next time.”'] });
    var aEnd = p.dialog({ total: AFTER_TOTAL, scroll: 300, ov: [at(208, 712, 20 - 300, afterRows())], side: 'Approved · scrolled to the end',
      tips: [{ label: 'Remove (hovered):', lines: ['Disconnects it and drops its Always allow. It asks again next time.'] }],
      cap: 'Preferences › Agents scrolled to the end',
      notes: ['Your own commits follow the Autocommit tick in the terminal and editor (Production has none, so it always confirms); there is no Always allow of yours anywhere.', 'While agents work: Notify me, Bring Jnana to the front, Terminals per agent per connection.', 'Code runs: one row per limit (number, unit, Reset, enabled only off the default); the hint names the default. Saved code is a row with Clear…, which asks inline.', 'Nothing functional removed; only words moved.'] });

    /* ---- The connection dialog, Safety and agents, at its real size (880×540: header 56, nav 220, body 424, footer 60) ---- */
    var inp = function (v, w, ph) { return S(v || ph, c(v ? t.fg : t.mutedFg, 'display: inline-flex; flex: none; align-items: center; height: 28px; box-sizing: border-box; padding: 0 10px; width: ' + w + 'px; border: 1px solid ' + B + '; border-radius: 6px; background: ' + t.bg + '; font: 400 12px/1 ' + t.mono + ';')); };
    var seg = function (opts, on) { return opts.map(function (x, i) { return S(x, c(i === on ? t.fg : t.mutedFg, 'display: inline-flex; flex: none; align-items: center; height: 22px; padding: 0 12px; font: 500 12px/1 ' + t.sans + '; margin: 0 -8px 0 0;' + (i === on ? 'background: ' + t.bg + '; border-radius: 5px; box-shadow: 0 0 0 1px ' + B + ';' : ''))); }); };
    var segBox = function (opts, on) { var x = seg(opts, on); x[0] = Object.assign({}, x[0]); return [S('', 'display: none;')].concat(x); };
    var cdialog = function (o) {
      var PT = o.pt || 'Safety and agents';
      var navs = [['Connection', 'postgres@localhost:5432/shop'], [PT, o.sum || 'Confirm commits · Automatic reconnect'], ['SSH tunnel', 'Off'], ['TLS', 'Preferred'], ['PostgreSQL session', 'Default'], ['Connections', 'Up to 4 for queries']];
      var nav = { s: 'position: absolute; left: 0; top: 56px; width: 220px; height: 424px; box-sizing: border-box; padding: 10px; background: ' + t.chrome + '; border-right: 1px solid ' + B + '; display: flex; flex-direction: column; gap: 2px;',
        rows: navs.map(function (n) { return row([S(n[0], c(t.fg, p.F13)), S(n[1], c(t.mutedFg, p.F12 + 'white-space: nowrap; overflow: hidden; text-overflow: ellipsis;'))], [], 'display: flex; flex-direction: column; white-space: normal; min-width: 0;', '', 'padding: 6px 10px; border-radius: 6px;' + (n[0] === PT ? 'background: ' + t.sel + ';' : '')); }) };
      var head = { s: 'position: absolute; left: 0; top: 0; width: 880px; height: 56px; box-sizing: border-box; padding: 0 16px 0 20px; background: ' + t.bg + '; border-bottom: 1px solid ' + B + '; display: flex; align-items: center;', rows: [p.R([p.sec('Edit Shop'), p.hint('PostgreSQL · Development')], [S('×', c(t.mutedFg, 'font: 400 18px/1 ' + t.sans + ';'))], 'flex: 1;', 'align-items: baseline; gap: 10px;')] };
      var foot = { s: 'position: absolute; left: 0; top: 480px; width: 880px; height: 60px; box-sizing: border-box; padding: 0 20px; background: ' + t.bg + '; border-top: 1px solid ' + B + '; display: flex; align-items: center;', rows: [p.R([p.hint('Editing Shop.')], [p.btn('Cancel', 'outline'), p.btn('Save', 'primary')], 'flex: 1;')] };
      var th = Math.round(424 * 424 / o.total), ty = Math.round((o.scroll || 0) / o.total * 424);
      var bar = o.total > 424 ? [{ s: 'position: absolute; left: 872px; top: ' + (56 + ty + 2) + 'px; width: 5px; height: ' + (th - 4) + 'px; border-radius: 3px; background: ' + J.alpha(t.mutedFg, 0.4) + ';', rows: [] }] : [];
      var edge = { s: 'position: absolute; left: 880px; top: 0; height: 540px; right: 0; box-sizing: border-box; padding: 22px 26px; background: ' + t.chrome + '; border-left: 1px dashed ' + B + '; display: flex; flex-direction: column; gap: 10px;',
        rows: [p.R([S(o.side, c(t.mutedFg, 'font: 500 11px/16px ' + t.sans + '; letter-spacing: 0.06em; text-transform: uppercase;'))])].concat(o.notes.map(function (x) { return p.R([S(x, c(t.fg, p.F12 + 'white-space: normal;'))]); })) };
      return X.sheet(t, { w: W1, h: 540, noTab: true, cap: o.cap, items: [], ov: [at(246, 608, 76 - (o.scroll || 0), o.rows)].concat([nav, head, foot]).concat(bar).concat([edge]) });
    };
    /* Before: today's page (render.rs, SectionKey::Safety), without the Agents field removed on 16 Dec. */
    var oldTog = function (name, help, on, rule) { return row([S(name, c(t.fg, p.F13)), p.hint(help)], [p.sw(on)], 'display: flex; flex-direction: column; gap: 2px; white-space: normal;', '', 'margin-top: 14px; padding-bottom: 12px;' + (rule ? 'border-bottom: 1px solid ' + B + ';' : 'border-bottom: 1px solid ' + B + ';')); };
    var cBefore = cdialog({ total: 560, scroll: 0, side: 'Before · the same page as before',
      cap: 'Before: connection dialog › Safety and agents as built (880×540)',
      notes: ['Nothing about agents is left on a page still titled “Safety and agents”, and nothing on it looks like Preferences › Agents.', 'Its own row pattern: name, a sentence under it, switch far right, a rule under each; Reconnect is a label, a segmented control and a three-sentence paragraph; Row limit and timeout sit side by side as form fields.', 'The intro still promises “what agents may do”.'],
      rows: [p.R([p.sec('Safety and agents')]), p.R([p.hint('Commits, lost sessions, big results, and what agents may do.', 'font-size: 13px;')], [], 'margin-top: 2px;'),
        oldTog('Read-only', 'Only statements that read run here. Writes are blocked.', false), oldTog('Confirm commits', 'Writes run in a transaction and wait for Commit or Roll back.', true),
        p.R([S('Reconnect after a lost session', c(t.fg, p.F13))], [], 'margin-top: 14px;'),
        p.R(seg(['Automatic', 'Manual'], 0), [], 'margin-top: 6px; align-self: flex-start; gap: 8px; padding: 2px 10px 2px 2px; background: ' + t.muted + '; border-radius: 7px;'),
        p.R([p.hint('Manual: after a lost session nothing runs until you choose Reconnect, and you see what was lost first. Automatic: the next statement reconnects. Production connections start on Manual.')], [], 'margin-top: 6px;'),
        p.R([S('Row limit', c(t.fg, p.F13 + 'flex: none; width: 304px;')), S('Statement timeout (optional)', c(t.fg, p.F13))], [], 'margin-top: 14px;'),
        p.R([inp('10000', 295), S('', 'flex: none; width: 1px;'), inp('', 295, '')], [], 'margin-top: 6px;'),
        oldTog('Keep results', 'History keeps small read results of this connection on this machine. Run records are kept either way; turning it off keeps no new rows.', true)] });
    /* After: the Preferences system; no agent settings at all (the user, 16 Dec: agent permissions are managed by Jnana,
       not tied to the connection's configuration). The page keeps only the connection's own settings. */
    var cAfterRows = function () {
      /* The user, 16 Dec: Confirm commits is not needed (commits follow the Autocommit tick), so Read-only alone would be a
         one-row Writes group: it folds into one group with the session settings, under the page title. */
      return [p.R([p.title('Safety')]), p.R([p.hint('Read-only, sessions and results on this connection')], [], 'margin-top: 2px; margin-bottom: 16px;')].concat(p.group([
        p.set('Read-only', 'Reads only, for you and agents', [p.sw(false)]),
        row([p.lab('Reconnect after a lost session'), (function () { var h = p.hint('Production starts on Manual', 'display: inline-flex; align-items: center;'); h.inner = p.info(); return h; })()], seg(['Automatic', 'Manual'], 0), 'display: flex; flex-direction: column; justify-content: center; white-space: normal;', 'display: flex; align-items: center; gap: 8px; padding: 2px 10px 2px 2px; background: ' + t.muted + '; border-radius: 7px;', 'align-items: center; min-height: 44px; box-sizing: border-box; padding: 7px 14px;'),
        p.set('Row limit', null, [inp('10000', 140)]),
        p.set('Statement timeout', 'Optional', [inp('', 140, 'None')]),
        p.set('Keep results', 'Small read results, on this machine', [p.sw(true)])
      ])).concat([p.R([], [], 'height: 24px;')]);
    };
    var cOpen = cdialog({ total: 400, scroll: 0, pt: 'Safety', sum: 'Read-only off · Automatic reconnect', rows: cAfterRows(), side: 'Approved · connection settings only',
      cap: 'Connection dialog › Safety (880×540): no agent settings, no Confirm commits; the whole page fits',
      notes: ['No Agents section and no Always allow table: agent permissions are managed by Jnana in Preferences › Agents, not tied to a connection’s configuration (the user, 16 Dec).', 'No Confirm commits: your commits follow the Autocommit tick in the terminal and editor; Production has no Autocommit checkbox, so it always confirms (the user, 16 Dec).', 'What is left is one hairline group under the page title, in the Preferences row system: Read-only, Reconnect, Row limit, Statement timeout, Keep results. A one-row Writes section would be noise. The page is titled “Safety” (was “Safety and agents”); Read-only still limits everyone, agents included: the one per-connection limit.', 'Reconnect’s ⓘ holds its three sentences; on Production the hint reads “Production default” in red. Keep results’ ⓘ: “Run records are kept either way; off keeps no new rows.” Read-only’s “enforced” line, Oracle grant advice and “Was: …” on Edit show under their rows, as today.'] });
    /* AC8: where agent permissions live (replaces the side-by-side tables and the shared-elements table). */
    var fam = X.sheet(t, { w: W1, h: 160, noTab: true, cap: 'Agent permissions live only in Preferences › Agents', items: [
      P.para(t, '“Agent permissions are managed at Jnana level by Jnana; they should not be bound or tightly coupled to the connection configuration at all.” (the user, 16 Dec)', { pad: '14px 20px 4px', col: t.fg }),
      P.para(t, '• Preferences › Agents holds every agent setting: each agent’s one Always allow writes switch (Jnana-wide, every connection), Remove.\n• The connection dialog holds no agent setting. Its one setting that touches agents is Read-only, which limits everyone on that connection.\n• Both pages use the same parts: section head with a one-line lead, setting rows in hairline groups, one-line hints, ⓘ for description.', { col: t.fg })] });
    var copy = X.sheet(t, { w: W1, h: 960, noTab: true, cap: 'The copy: old text → new text (for the builder)', items: P.table(t, [['Where', 300], ['Old', 620], ['New', 544]], [
      ['Prefs › Agents lead', 'Let AI agents such as Claude Code use Jnana over MCP. An agent works in its own terminal tab, …', 'AI agents such as Claude Code, over MCP (+ ⓘ “What agents can do”)'],
      ['Prefs › Always allow + Allowed clients', 'Always allow / What runs without asking, per connection. … ; Allowed clients (separate)', 'Agents / Allowed clients, and what each may run without asking (one table)'],
      ['Prefs › Agents table note', 'One agent on one connection. A write allowed carries its commit: …', '(gone; the table says it)'],
      ['Writes column header', 'Writes · INSERT, UPDATE, MERGE, DELETE, TRUNCATE, CREATE, ALTER, DROP, and committing them', 'Always allow writes ⓘ (tooltip: the list, code blocks, and committing them, on every connection); cell: switch + “Since 16 Dec”, or “Asks” when off'],
      ['Yours note / empty', 'Set with Always allow on your own Commit bar … / Nothing yet: your commits and Jnana’s questions ask every time.', '(gone with the Yours table: Jnana never asks you Allow or Always allow)'],
      ['Jnana’s questions (› on an agent row)', 'Per-agent safety questions on its statements (Statements that commit by themselves, Every-row UPDATE or DELETE, DROP …)', '(gone: an agent’s statements get no safety questions; the write card or Always allow writes decides)'],
      ['Agents empty state', 'Nothing yet. An agent’s write card offers Always allow.', '(gone: the agent’s row shows “Asks” with the switch off; a write card’s Always allow turns it on)'],
      ['Bring Jnana to the front', 'When an agent asks you to run something. Never while you have a dialog open.', 'Never while a dialog is open'],
      ['Notify me …', 'Notify me when an agent waits for me / Only while Jnana is in the background. On by default.', 'Notify me when an agent waits / Only while Jnana is in the background'],
      ['Terminals per agent per connection', '(no hint)', '1 to 5'],
      ['Code runs lead', 'An agent’s code run stops when it reaches one of these. Waiting for you doesn’t count.', 'A run stops at the first limit it reaches'],
      ['Limit hint / Reset', 'Default 30 s. / Reset to default', 'Default 30 s / Reset'],
      ['Saved code', 'Agents saved 4 pieces of code for reuse · Clear', 'Saved code / 4 pieces kept for reuse / Clear…'],
      ['Connect Claude Code', 'Connect Claude Code / Run this once in a shell. Other MCP clients start the same command over stdio. / Copy', 'Add to Claude Code / (the command, one line) / Copy command'],
      ['Allowed clients', 'None yet. A client shows here once you allow it … / A client you remove has to ask again …', 'None yet. A client appears when you allow it. / Remove’s tooltip: “Disconnects it and drops its Always allow. It asks again next time.”'],
      ['Agent mode without asking', 'Turns agent mode on for it on every connection except Production, after restarts too. What it may run …', '(gone: there is no agent mode; allowing the agent once is the permission, and each later connect shows “{agent} connected”. See AN)'],
      ['What an agent can do', 'Three bullets and a closing sentence', '(the title’s ⓘ)'],
      ['Dialog page title / intro', 'Safety and agents / Commits, lost sessions, big results, and what agents may do.', 'Safety / Read-only, sessions and results on this connection'],
      ['Read-only / Confirm commits', 'Only statements that read run here. Writes are blocked. / Writes run in a transaction and wait for Commit or Roll back.', 'Reads only, for you and agents / (gone: your commits follow the Autocommit tick; Production has no Autocommit checkbox, so it always confirms)'],
      ['Reconnect', 'Manual: after a lost session nothing runs until … Production connections start on Manual.', 'Production starts on Manual (+ ⓘ with the rest)'],
      ['Statement timeout / Keep results', 'Statement timeout (optional) / History keeps small read results of this connection on this machine. …', 'Statement timeout, hint Optional / Small read results, on this machine (+ ⓘ)']
    ]) });
    var plan = planSheet(t, 336, 'Remove the access-by-environment section (“keep it uniform”); then, on AC: “Long text sections in the agents preferences are looking bad, overall composition is bad” and “looks more like documentation than controls”.',
      '• Colour and type: Jnana’s tokens only; 15 px page title, 13 px section titles and labels, 12 px muted hints. No new colour: primary only on switches that are on.\n• Layout: the real dialog (940×712). One column, one spine: labels on the left edge, controls on the right edge; Let agents connect in the header’s top-right corner (as today); three short sections (Agents: Allowed clients and Always allow merged, first, not last; While agents work; Code runs; no Yours table: Jnana never asks you Allow or Always allow, your commits follow the Autocommit tick), each a hairline group of rows; tables are the same group with a header row. Always allow writes is one switch per agent, Jnana-wide. The connection dialog holds no agent settings (the user, 16 Dec: agent permissions are managed by Jnana, not tied to connections); its page, now “Safety”, uses the same rows.\n• The one bold idea: controls first. Every row is a label, at most one short hint, and its control; description (what agents can do, keyword lists, the Production rule) moves into ⓘ tooltips. Restraint: no cards, no accents, no new controls.',
      '• Preferences › Agents at open and at the end (AC2, AC3); the connection dialog’s Safety page, its own settings only, no Confirm commits (AC4); where agent permissions live (AC5); copy old → new (AC6); the rule (AC7); entry points (AC8). Agent controls kept; per-connection grants become one per agent. Only the approved design is drawn (the user, 16 Dec: no before mocks).\n• Defaults avoided: no two-column settings page, no paragraphs under titles, no box inside a box, no 90-character column header.', 'Approved 16 Dec, building.');
    return { kicker: 'Phase 21 · agents · Approved 16 Dec, building.', title: 'AC · No access levels', sub: 'On every connection, Production included, an agent’s reads run at once and each write asks with the card; an agent’s Always allow writes is one switch per agent in Preferences and covers its writes on every connection; the connection dialog has no agent settings; only a connection’s own Read-only switch limits agents (and you) to reads. Jnana never asks you Allow or Always allow: your own commits follow the Autocommit tick in the terminal and editor (the dialog has no Confirm commits switch); Production has no Autocommit checkbox, so it always confirms.', frames: [plan, aOpen, aEnd, cOpen, fam, copy, rule, ep] };
  };

  /* ---------- WC: one write card ---------- */
  MAKE.card = function (t) {
    var z = TK(t);
    var blk = function (title, reason, sql, extra) { return z.block(Object.assign({ by: 'agent', st: ['wait'], title: title, sql: sql, live: true, first: true, rows: z.writeCard(Object.assign({ reason: reason }, extra || {})) }, {})); };
    var f1 = z.term({ h: 160, cap: 'An UPDATE: the write card: Deny, and one Allow dropdown button', note: 'One card for every write. Its tag and Allow are ochre (writes, as the margin’s uncommitted ring); Deny keeps its red outline. Always allow is no longer a button of its own: it is the Allow button’s ▾ menu (the kit DropdownButton), Allow the default. Key hints on the buttons: Esc Deny, ↵ Allow; ⌘↵ Always allow writes (shown in the menu). The Autocommit tick, top right, starts at what this write would do now (the agent’s mode in this terminal); what it shows when you allow decides whether this write commits at once: your choice wins for this write, and the agent is told which applied. None on Production or a read-only connection.', items: [blk('QA6 agent write', 'QA6 agent write autocommit', 'update jnana_tt set amount = amount + 1 where id = 2;')] });
    var fMenu = z.term({ h: 200, cap: 'The ▾ open: “Always allow writes ⌘↵”', note: 'The kit DropdownButton’s menu (a PopupMenu): one item, with its binding. Choosing it, or ⌘↵ while the card waits, allows this write and every later write of Qa21Bot’s, on every connection (Preferences › Agents).', items: [blk('QA6 agent write', 'QA6 agent write autocommit', 'update jnana_tt set amount = amount + 1 where id = 2;', { menu: true })] });
    var f2 = z.term({ h: 160, cap: 'A DELETE: the same card (was the red Delete card)', items: [blk('Delete nothing', 'Run 5 C4 · C4 delete card', 'delete from jnana_tt where id = 99;')] });
    var f3 = z.term({ h: 160, cap: 'A CREATE TABLE: the same card (was the violet Schema change card)', items: [blk('Temp table', 'Run 5 C5 · C5 schema card', 'create table jnana_tt_tmp (id int);')] });
    /* The user, 16 Dec (on WC): “Separate type is not needed for code block. This should also be covered under write.” */
    var f4 = z.term({ h: 160, cap: 'A DO block: the same write card, with Always allow (was the cyan Code block card)', note: 'A code block is a write like any other: the ochre card, Deny · Allow ▾ (Always allow writes), and Always allow writes covers it.', items: [blk('Do block', 'Run 5 C6 · C6 code block', 'do $$ begin perform 1; end $$;')] });
    /* After a choice the card goes (the user, 16 Dec: “The prompt should not appear once the query is run or cancelled …
       the cursor appears back”): the outcome is the block's own margin words, and the prompt line returns. */
    var mw = function (x, col) { return [S(x, c(col || t.mutedFg, 'font-weight: 500;'))]; };
    var f5 = z.term({ h: 420, cap: 'After a choice: the card is gone; the block’s margin says what was decided; the cursor is back', note: 'Allowed, Always allowed or Denied, in the margin under the run’s own state; no line or box is kept under the block. Always allowed covers the agent’s writes on every connection (Jnana-wide). A denied write does not run (struck through); the agent hears “denied”.', items: [
      z.block({ by: 'agent', at: '18:40:46', ms: '3 ms', st: ['auto', mw('Allowed · 18:40')], title: 'Bump row 1', reason: 'Run 5 C2b', sql: 'update jnana_tt set amount = amount + 1 where id = 1;', edge: 'ochre', first: true, after: [z.faded('-- committed by Autocommit · 18:40:46'), z.box('UPDATE 1')] }),
      z.block({ by: 'agent', at: '18:41:10', ms: '2 ms', st: ['auto', mw('Always allowed · 18:41')], title: 'Delete nothing', reason: 'Run 5 C4', sql: 'delete from jnana_tt where id = 99;', edge: 'ochre', after: [z.faded('-- committed by Autocommit · 18:41:10'), z.box('DELETE 0')] }),
      z.block({ by: 'agent', st: [[S('⊘', c(t.red, 'display: inline-block; flex: none; width: 16.75px; font-weight: 600;')), S('Denied · 18:42', c(t.red, 'font-weight: 500;'))]], title: 'Temp table', reason: 'Run 5 C5', sql: 'create table jnana_tt_tmp (id int);', strike: true }),
      z.prompt({ auto: true, ms: '2 ms' })] });
    var R = function (l, r, s) { return row(l, r || [], 'display: flex; align-items: center; gap: 8px; white-space: normal;', 'display: flex; align-items: center; gap: 8px;', 'align-items: center;' + (s || '')); };
    var sw = function (on) { var x = S('', 'position: relative; display: inline-block; flex: none; width: 30px; height: 18px; border-radius: 9px; background: ' + (on ? t.primary : t.muted) + ';' + (on ? '' : 'box-shadow: inset 0 0 0 1px ' + t.border + ';')); x.inner = S('', 'position: absolute; top: 2px; left: ' + (on ? 14 : 2) + 'px; width: 14px; height: 14px; border-radius: 50%; background: ' + (on ? t.onPrimary : t.mutedFg) + ';'); return x; };
    var w = function (x, n, col, f) { return S(x, c(col || t.fg, (f || z.s13) + 'flex: none; width: ' + n + 'px; white-space: normal;')); };
    var hdc = function (x, n) { return w(x, n, t.mutedFg, 'font: 500 12px/16px ' + t.sans + ';'); };
    /* The user, 16 Dec (on WC): “the commit toggle for asking is not required in agent preferences.” One Writes toggle per
       agent; Always allow writes also covers the agent's COMMIT. */
    var prefs = X.sheet(t, { w: W1, h: 214, noTab: true, cap: 'Preferences › Agents: one Always allow writes switch per agent, on every connection; it also covers the agent’s COMMIT (no Commits column; the full page is AC4)', items: [{ s: 'padding: 16px 20px;', ms: 'display: none;', m: [], bs: 'display: flex; flex-direction: column; gap: 6px;', rows: [
      R([S('Agents', c(t.fg, 'font: 600 13px/20px ' + t.sans + ';')), S('Always allow writes is per agent, Jnana-wide; it also covers the agent’s COMMIT.', c(t.mutedFg, z.s13))]),
      R([P.ico('triangle-alert', 14, t.ochre), S('Jnana updated: Always allow now covers all writes and the agent’s COMMIT, so the earlier Edits, Deletes, Schema and Commits grants were dropped. Grant writes again from a write card’s Always allow, or here.', c(t.fg, z.s13))], [], 'padding: 8px 12px; border: 1px solid ' + J.alpha(t.ochre, 0.5) + '; border-radius: 8px; background: ' + J.alpha(t.ochre, t.dark ? 0.08 : 0.06) + ';'),
      R([hdc('', 14), hdc('Agent', 196), hdc('Always allow writes · on every connection', 480)], [], 'margin-top: 6px; padding: 8px 12px; background: ' + t.chrome + '; border: 1px solid ' + t.border + '; border-radius: 8px 8px 0 0;'),
      R([w('', 14, t.mutedFg), S('Qa21Bot', c(t.primary, z.s13 + 'flex: none; width: 196px;')), sw(true), w('Since 16 Dec', 434, t.primary, z.mm), S('', 'flex: 1;')], [], 'padding: 8px 12px; border: 1px solid ' + t.border + '; border-top: none; border-radius: 0 0 8px 8px;')
    ] }] });
    /* WC9: the agent's own open transaction (Run 5 C8/C9): no Commit bar at all; nobody waits, the agent ends it with its COMMIT.
       Line 2 is LN6's form, the status bar LN6's words. */
    var aBegin = z.block({ by: 'agent', at: '13:45:20', ms: '1 ms', title: 'Begin transaction', reason: 'QA8 own transaction', sql: 'begin;', edge: 'ochre', first: true, after: [z.box('BEGIN')] });
    var aUpd = z.block({ by: 'agent', at: '13:45:22', ms: '2 ms', st: ['unc', [S('Allowed · 13:45', c(t.mutedFg, 'font-weight: 500;'))]], title: 'QA8 bump', reason: 'QA8 own transaction', sql: 'update jnana_tt set amount = amount + 5 where id = 1;', edge: 'ochre', after: [z.box('UPDATE 1')] });
    aUpd.s = aUpd.s.replace('padding', 'border-top: 1px solid ' + t.border + '; padding');
    var own = z.win({ h: 440, front: 2, agentState: 'open', t1State: null, manual: true, l2: z.l2('agentTxn'),
      sb: [S('', 'display: inline-block; flex: none; width: 9px; height: 9px; box-sizing: border-box; border-radius: 50%; border: 1.75px solid ' + t.ochre + '; margin-right: 6px;'), S('Qa21Bot has a transaction open on Shop', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + '; margin-right: 18px; white-space: nowrap;')), S('Limit 10,000 rows', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))],
      cap: 'Qa21Bot’s own open transaction: no Commit bar', note: 'Nobody waits: Qa21Bot ends its transaction with its own COMMIT, which its allowed write already permits. Line 2 is LN6’s “Qa21Bot · Transaction open 0:12”; the status bar says “Qa21Bot has a transaction open on Shop”. No bar, no button, no question about the commit.',
      items: [aBegin, aUpd, z.prompt({ auto: false, ms: '2 ms' })] });
    /* WC10: the Commit bar on your own transaction while the agent waits on it (LN4, LK): Roll back · timer · Commit only. */
    var cbar = z.boxRows([
      [P.ico('triangle-alert', 14, t.ochre, { s: 'margin-right: 8px;' }), S('Open transaction · 1 write · 1 row · uncommitted in Shop', c(t.fg, 'font: 500 13px/20px ' + t.sans + '; flex: 1; min-width: 0;')), X.btn(t, 'Roll back · 4:36', 'outline', 'border-color: ' + J.alpha(t.red, 0.6) + '; color: ' + t.red + ';'), X.btn(t, 'Commit', 'warning')],
      [S('', 'display: inline-block; flex: none; width: 22px;'), S('Keep running reads and writes; Commit commits them all. Or type COMMIT; or ROLLBACK;', c(t.mutedFg, z.mm))],
      [S('', 'display: inline-block; flex: none; width: 22px;'), X.glyph('bot', t.primary, 14), S('Qa21Bot is waiting for your Commit or Roll back · Bump row 1', c(t.fg, z.s13))]
    ], { bd: J.alpha(t.ochre, 0.55), w: 900 });
    var held = z.term({ h: 220, cap: 'The Commit bar on your transaction, while the agent waits on it: no “Always allow … commits”', note: 'The bar is yours (LN4, LK): Roll back with its timer, and Commit. It offers no commit grant to anyone; the agent’s held write runs once you end your transaction.', items: [
      z.block({ by: 'you', at: '13:45:02', ms: '2 ms', st: ['unc'], title: 'Update amount on jnana tt 1', sql: 'update jnana_tt set amount = amount + 5 where id = 1;', edge: 'ochre', first: true, after: [z.box('UPDATE 1')], rows: cbar })] });
    var words = X.sheet(t, { w: W1, h: 640, noTab: true, cap: 'The words, and the entry points', items: P.table(t, [['', 260], ['Today', 560], ['After', 520], ['Status', 124]], [
      ['Card for an UPDATE, INSERT, MERGE', 'Edit (ochre) · “Qa21Bot wants to edit rows in Shop”', 'Write (ochre) · “Qa21Bot wants to write in Shop”', stc(t, 'changed')],
      ['Card for a DELETE, TRUNCATE', 'Delete (red) · “… wants to delete rows in Shop”', 'The same write card', stc(t, 'changed')],
      ['Card for CREATE, ALTER, DROP', 'Schema change (violet)', 'The same write card', stc(t, 'changed')],
      ['Always allow (card)', 'Its own button; grants the card’s kind', 'Merged into Allow: one kit DropdownButton, Allow by default, its ▾ menu “Always allow writes ⌘↵”; grants writes', stc(t, 'changed')],
      ['Keys while the card waits', 'None on the card', '↵ Allow · ⌘↵ Always allow writes · Esc Deny, with key hints on Deny and Allow and in the menu. The prompt line is hidden while the card waits, so ↵ and Esc reach the card', stc(t, 'new')],
      ['Clash: ⌘↵', 'Run statement, everywhere', 'While a card waits, ⌘↵ grants Always allow writes. With the prompt hidden it can’t run anything, but a habitual ⌘↵ would now grant Always allow. For your call: keep, or move Always allow to ⌘⇧↵ or menu only', stc(t, 'changed')],
      ['The Run box (ask_to_run)', '—', 'Run ↵ only; Esc does nothing there (there is no Don’t run)', stc(t, 'same')],
      ['Autocommit on the card', 'Only on the prompt line (hidden while the card waits)', 'The tick, top right on the tag row: starts at the agent’s mode in this terminal; what it shows when you allow decides whether this write commits at once; the agent is told which applied. None on Production or read-only', stc(t, 'new')],
      ['After a choice', '“You chose Allow · time” (or the Always allow line) kept under the block', 'The card goes; the block’s margin says Allowed, Always allowed or Denied (with the time); the cursor line comes back', stc(t, 'changed')],
      ['Card for a code block (DO, PL/SQL, CALL)', 'Code block (cyan) · Deny · Allow, “Code blocks ask every time”', 'The same write card, with Always allow; covered by Always allow writes', stc(t, 'changed')],
      ['Preferences › Agents › Always allow', 'Edits · Deletes · Schema columns (and a Commits grant)', 'One Always allow writes switch per agent, on every connection, covering its COMMIT; a one-time note after the update', stc(t, 'changed')],
      ['“Always allow Qa21Bot’s commits” (Commit bar)', 'Offered beside Roll back and Commit', 'Gone: the agent’s own transaction has no bar; your bar while it waits has Roll back · timer · Commit', stc(t, 'removed')],
      ['Revoke (Preferences row)', 'Takes back every kind, per connection', 'Gone as a button: turning the agent’s switch off takes back its writes (and its COMMIT) everywhere', stc(t, 'changed')],
      ['Shortcuts', 'None on the card', '↵, ⌘↵ and Esc on the waiting card (above); the ⌘↵ clash noted', stc(t, 'changed')]
    ]) });
    var rule = X.sheet(t, { w: W1, h: 208, noTab: true, cap: 'The rule (the user, 16 Dec): an agent never asks for commit', items: [
      P.para(t, '“Agent never asks for commit, it only asks for write permission, which automatically gives it commit permission.”', { pad: '14px 20px 4px', col: t.fg }),
      P.para(t, '• Every write, code blocks (DO, PL/SQL, CALL) included, gets the one write card and is covered by Always allow writes. No separate Code block card.\n• An allowed write, by Allow (once) or Always allow writes, includes permission to commit it: the agent’s COMMIT, or its Autocommit, runs without asking.\n• No card ever asks about an agent’s COMMIT, a DDL’s implicit commit included. The only question is the write card.\n• Preferences has one Always allow writes switch per agent, Jnana-wide: it covers the agent’s writes on every connection; the only per-connection limit is the connection’s Read-only switch, for everyone (WC8). {agent}’s own open transaction has no Commit bar (WC9); the bar shows only on your transaction while the agent waits on it, with no commit grant (WC10).', { col: t.fg })] });
    var plan = planSheet(t, 372, 'Merge the insert/update/schema/delete prompt cards into one write-access card.',
      '• Colour: ochre only (the write colour: the Write tag, Allow, the card’s edge); Deny’s red outline as today. Red, violet and the Code block’s cyan leave the cards: red means errors and Deny, violet is the terminal tab’s hue.\n• Type and layout: today’s card exactly (QA r6-19): tag and title, hairline, foot; its buttons now Deny (Esc) and one kit DropdownButton, Allow (↵) with ▾ “Always allow writes ⌘↵” (the user, 16 Dec).\n• The one bold idea: one card, one grant, one word, “writes”, from the card to Preferences. Restraint: no per-kind wording, no new button.\n• While the card waits, the terminal ends at it: the prompt line is hidden. Once answered the card goes (no kept line or box): the block’s margin says Allowed, Always allowed or Denied, and the cursor line comes back (the user, 16 Dec).\n• The card carries the Autocommit tick top right (the user, 16 Dec): it starts at the agent’s mode in this terminal; what it shows when you allow decides whether this write commits at once; your choice wins for this write and the agent is told which applied. None on Production or a read-only connection.',
      '• The rule: an agent never asks for commit (WC2). UPDATE, DELETE, CREATE TABLE and a DO block (WC3–WC6) show the same card, the ▾ menu open (WC4); the choices (WC8); Preferences (WC9); the agent’s own transaction, no bar (WC10); your Commit bar while it waits (WC11); words, keys and entry points (WC12).\n• Defaults avoided: no danger colour for DELETE or DDL (uniform, the user’s call); the statement itself shows what it does.', 'Approved 16 Dec, building.');
    return { kicker: 'Phase 21 · agents · Approved 16 Dec, building.', title: 'WC · One write card', sub: 'The Edit (ochre), Delete (red) and Schema change (violet) cards become one ochre write card. One Always allow grant for writes per agent, on every connection, which also covers the agent’s COMMIT (the user, 16 Dec: no Commits toggle); the Commit bar no longer offers “Always allow Qa21Bot’s commits”. Code blocks get the same write card (no cyan Code block card).', frames: [plan, rule, f1, fMenu, f2, f3, f4, f5, prefs, own, held, words] };
  };

  /* ---------- AL: the Autocommit end line ---------- */
  MAKE.autoline = function (t) {
    var z = TK(t);
    var you = z.term({ h: 200, cap: 'Your write, Autocommit ticked: the faded line ends the block', note: 'A comment, not a statement: Jnana sent no COMMIT (the server committed the write itself), so the line says who committed it and when, and copies as runnable SQL.', items: [
      z.block({ by: 'you', at: '18:40:12', ms: '3 ms', st: ['auto'], title: 'Update amount on jnana tt 1', sql: 'update jnana_tt set amount = amount - 1 where id = 1;', edge: 'ochre', first: true, after: [z.faded('-- committed by Autocommit · 18:40:12'), z.box('UPDATE 1')] }), z.prompt({ auto: true, ms: '3 ms' })] });
    var agent = z.term({ h: 226, cap: 'Qa21Bot’s write, Autocommit ticked: the same line', items: [
      z.block({ by: 'agent', at: '13:42:29', ms: '7 ms', st: ['auto'], title: 'QA6 agent write', sql: 'update jnana_tt set amount = amount + 1 where id = 2;', edge: 'ochre', first: true, after: [z.faded('-- committed by Autocommit · 13:42:29'), z.box('UPDATE 1'), z.chose('You chose Allow · 13:42')] }), z.prompt({ auto: true, ms: '7 ms' })] });
    var none = z.term({ h: 420, cap: 'No line: a read, a failed write, a dry run', note: 'Nothing was committed, so nothing says it was.', items: [
      z.block({ by: 'you', at: '18:41:04', ms: '1 ms', st: ['auto'], title: 'QA6 one-line select', sql: 'select * from jnana_tt order by id;', first: true, after: [z.box(' id │ label │ amount\n────┼───────┼───────\n  1 │ one   │      1\n  2 │ two   │      0\n(2 rows)')] }),
      z.block({ by: 'you', at: '18:41:07', ms: '2 ms', st: ['failed'], title: 'Update nosuchcol on jnana tt 1', sql: 'update jnana_tt set nosuchcol = 1 where id = 1;', edge: 'red', after: [z.box('ERROR:  column "nosuchcol" of relation "jnana_tt" does not exist', 'red')] }),
      z.block({ by: 'you', at: '18:41:20', ms: '4 ms', st: ['dry', 'rolled'], title: 'Bump row 1', reason: 'dry run', sql: 'update jnana_tt set amount = amount + 1 where id = 1;', edge: 'rose', after: [z.box('UPDATE 1')] })] });
    var wr = z.term({ h: 290, cap: 'A write, then a read: the line on the write’s block only', items: [
      z.block({ by: 'you', at: '18:41:10', ms: '3 ms', st: ['auto'], title: 'Update amount on jnana tt 1', sql: 'update jnana_tt set amount = amount - 1 where id = 1;', edge: 'ochre', first: true, after: [z.faded('-- committed by Autocommit · 18:41:10'), z.box('UPDATE 1')] }),
      z.block({ by: 'you', at: '18:41:10', ms: '0 ms', st: ['auto'], title: 'QA6 one-line select', sql: 'select * from jnana_tt order by id;', after: [z.box(' id │ label │ amount\n  1 │ one   │      0\n(1 row)')] })] });
    var unt = z.term({ h: 260, cap: 'Unticked, the agent on Autocommit: Jnana’s real COMMIT, unchanged', note: 'Here Jnana did send COMMIT after the allowed write (the agent’s Autocommit, your box unticked), so the line is the statement itself, with its comment.', items: [
      z.block({ by: 'agent', at: '13:42:54', ms: '8 ms', st: ['auto'], title: 'QA6 agent write 2', reason: 'QA6 agent write, box unticked', sql: 'update jnana_tt set amount = amount - 1 where id = 2;', edge: 'ochre', first: true, after: [z.faded('COMMIT;  -- committed by Jnana · Autocommit · 13:42:54'), z.box('UPDATE 1\nCOMMIT'), z.chose('You chose Allow · 13:42')] }), z.prompt({ auto: false, ms: '8 ms' })] });
    var rules = X.sheet(t, { w: W1, h: 340, noTab: true, cap: 'When the line shows, and the entry points', items: P.table(t, [['Block', 420], ['Autocommit ticked', 520], ['Unticked', 524]], [
      ['A write that succeeded (yours or the agent’s)', '-- committed by Autocommit · 18:40:12', 'Yours: none (it waits for Commit). {agent} on Autocommit: COMMIT;  -- committed by Jnana · Autocommit · time'],
      ['A read', 'None', 'None'],
      ['A write that failed', 'None', 'None'],
      ['A dry run', 'None (it rolled back)', 'None'],
      ['A write, then a read', 'On the write’s block', 'As above'],
      ['Copy block', 'Copies the line as a comment', 'Copies COMMIT; with its comment']
    ]).concat([P.para(t, 'Entry points: none new. The line is text in the block (selectable, copied with Copy block); no click, no shortcut.', { pad: '12px 20px', col: t.fg })]) });
    var plan = planSheet(t, 190, 'With Autocommit ticked, a successful write block ends with a faded comment line “-- committed by Autocommit · time”, yours and the agent’s.',
      '• Colour and type: Jnana’s own faded line (line-number grey, the query mono), as its COMMIT and ROLLBACK lines today; no new style.\n• Layout: under the SQL, before the result, as the COMMIT; line sits today (QA r6-23c).\n• The one bold idea: the block says who committed a write and when, even when no statement did it. Restraint: no COMMIT keyword (none was sent), no line where nothing was committed.');
    return { kicker: 'Phase 18 terminal · ' + DEC, title: 'AL · The Autocommit end line', sub: 'With Autocommit ticked, a successful write block ends with “-- committed by Autocommit · 18:40:12” (no COMMIT keyword: none was sent), yours and the agent’s. None on a read, a failed write or a dry run. Unticked with the agent on Autocommit, Jnana’s real COMMIT line is unchanged. (A phase 18 terminal board, shown here because the terminal canvas can’t be reached.)', frames: [plan, you, agent, none, wr, unt, rules] };
  };

  /* ---------- LK: a write waiting on your lock ---------- */
  MAKE.lock = function (t) {
    var z = TK(t);
    var sql = 'update jnana_tt set amount = amount + 1 where id = 1;';
    var agentBlock = function (today) {
      var after = today ? [[S('Still running · ⌃C or Esc cancels', c(t.mutedFg, z.s13))]]
        : [[X.pause(t), S('Waits for your Commit or Roll back in Terminal 1: your transaction holds this row.  ', c(t.ochre, z.s13)), S('Show Terminal 1', c(t.primary, 'font: 500 13px/20px ' + t.sans + ';')), S('   ⌃C or Esc cancels', c(t.mutedFg, z.s13))]];
      /* Code after Run 7: the state line says only Waiting for you; the elapsed clock has its own margin line below it (it was clipped). */
      var atOnly = [S('18:52:10', c(t.mutedFg, 'font-variant-numeric: tabular-nums;'))];
      var clock = [S('◷', c(z.TIME, 'font-weight: 600; margin-right: 4px;')), S('34.0 s', c(z.TIME, 'font-variant-numeric: tabular-nums;'))];
      if (!today) return z.block({ by: 'agent', st: [atOnly, 'wait', clock], title: 'Bump row 1', reason: 'QA9 lock wait', sql: sql, edge: 'ochre', first: true, after: after });
      return z.block({ by: 'agent', at: '18:52:10', ms: '41.2 s', run: today, st: [], title: 'Bump row 1', reason: 'QA9 lock wait', sql: sql, edge: 'ochre', first: true, after: after });
    };
    var older = z.block({ by: 'agent', at: '18:51:02', ms: '2 ms', st: ['auto'], title: 'Read row 1', reason: 'QA9 lock wait', sql: 'select amount from jnana_tt where id = 1;', first: true, after: [z.box(' amount\n      6\n(1 row)')] });
    var pillToday = [X.glyph('bot', t.primary, 13), S('Qa21Bot · active on Shop', c(t.fg, 'font: 500 12px/24px ' + t.sans + '; margin-right: 10px;')), S('Disconnect', c(t.fg, 'font: 500 12px/24px ' + t.sans + '; margin-right: 18px;')), S('Limit 10,000 rows', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))];
    var pillNew = [X.glyph('bot', t.primary, 13), X.pause(t), S('Qa21Bot is waiting for your Commit or Roll back on Shop', c(t.ochre, 'font: 500 12px/24px ' + t.sans + '; margin-right: 10px;')), S('Disconnect', c(t.fg, 'font: 500 12px/24px ' + t.sans + '; margin-right: 18px;')), S('Limit 10,000 rows', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))];
    var older2 = function () { var b = z.block({ by: 'agent', at: '18:51:02', ms: '2 ms', st: ['auto'], title: 'Read row 1', reason: 'QA9 lock wait', sql: 'select amount from jnana_tt where id = 1;', first: true, after: [z.box(' amount\n      6\n(1 row)')] }); return b; };
    /* The user, 16 Dec: “get rid of the before mocks”: today's “Still running” window is gone. */
    var b = agentBlock(false); b.s = b.s.replace('padding', 'border-top: 1px solid ' + t.border + '; padding');
    var neu = z.win({ h: 470, front: 2, agentState: 'wait', l2: z.l2('commit'), sb: pillNew, cap: 'Qa21Bot’s block waits for you, and says for what', note: 'The margin’s state line says only Waiting for you, with the pause mark; the elapsed clock keeps running on its own line below it (◷ 34.0 s), and ⌃C or Esc still cancel the statement. Line 2 is LN4’s “Qa21Bot waits for your Commit”; the status bar says “waiting for your Commit or Roll back on Shop”. Show Terminal 1, line 2 and the status bar all bring your Terminal 1 forward, at its Commit bar.',
      items: [older2(), b, z.prompt({ auto: true, ms: '2 ms' })] });
    var bar = z.boxRows([
      [P.ico('triangle-alert', 14, t.ochre, { s: 'margin-right: 8px;' }), S('Open transaction · 1 write · 1 row · uncommitted in Shop', c(t.fg, 'font: 500 13px/20px ' + t.sans + '; flex: 1; min-width: 0;')), X.btn(t, 'Roll back · 4:36', 'outline', 'border-color: ' + J.alpha(t.red, 0.6) + '; color: ' + t.red + ';'), X.btn(t, 'Commit', 'warning')],
      [S('', 'display: inline-block; flex: none; width: 22px;'), S('Keep running reads and writes; Commit commits them all. Or type COMMIT; or ROLLBACK;', c(t.mutedFg, z.mm))],
      [S('', 'display: inline-block; flex: none; width: 22px;'), X.glyph('bot', t.primary, 14), S('Qa21Bot is waiting for your Commit or Roll back · Bump row 1', c(t.fg, z.s13 + 'margin-right: 10px;')), S('its UPDATE on jnana_tt needs this row', c(t.mutedFg, z.mm + 'margin-right: 10px;')), S('Show', c(t.primary, 'font: 500 12px/18px ' + t.sans + ';'))]
    ], { bd: J.alpha(t.ochre, 0.55), w: 900 });
    var mine = z.block({ by: 'you', at: '18:51:30', ms: '2 ms', st: ['unc'], title: 'Update amount on jnana tt 1', sql: 'update jnana_tt set amount = amount + 5 where id = 1;', edge: 'ochre', first: true, after: [z.box('UPDATE 1')], rows: bar });
    var mineB = z.block({ by: 'you', at: '18:51:28', ms: '1 ms', title: 'Begin transaction', sql: 'begin;', edge: 'ochre', first: true, after: [z.box('BEGIN')] });
    mine.s = mine.s.replace('padding', 'border-top: 1px solid ' + t.border + '; padding');
    var yours = z.win({ h: 500, front: 1, agentState: 'wait', l2: z.l2('commit'), sb: pillNew, txnWord: 'In transaction · 1 write · open 1 min 21 s', cap: 'Your transaction’s Commit bar names who waits on it, and for which step', note: 'The Commit bar stays yours (Roll back with its timer, Commit); its third line names the agent and its step, Bump row 1, and why: its UPDATE needs your row. Show takes you to the agent’s waiting block. No Always allow here: it is your transaction.',
      items: [mineB, mine] });
    var ext = z.term({ w: W1, h: 120, cap: 'A lock held by someone outside Jnana: it stays “Still running”, no claim', note: 'When the blocker is not one of Jnana’s own sessions (another client, a job), Jnana can’t say who or what would free it, so it says nothing more than today: the clock runs, ⌃C or Esc cancel.', items: [agentBlock(true)] });
    var how = X.sheet(t, { w: W1, h: 290, noTab: true, cap: 'How Jnana knows, and the entry points', items: P.table(t, [['', 300], ['How', 760], ['Status', 404]], [
      ['Postgres', 'pg_blocking_pids(pid) of the agent’s session, checked while its statement runs', 'The blocker is one of your sessions in Jnana (a terminal or query tab): “waits for you”'],
      ['MySQL, MariaDB', 'The lock-wait tables (performance_schema.data_lock_waits; information_schema.innodb_lock_waits on MariaDB)', 'Same rule'],
      ['Oracle', 'v$session.blocking_session of the agent’s session', 'Same rule'],
      ['Entry points', 'The block’s Show Terminal 1, line 2, the status bar words: your tab at its Commit bar. The Commit bar’s Show: the agent’s block', 'Show links new; line 2 and status bar as LN4'],
      ['Shortcuts', '⌃C or Esc cancel the agent’s statement, as today; none added', 'No clash']
    ]) });
    var plan = planSheet(t, 200, 'An agent’s write that blocks on your open transaction should say it waits for you, and for what, instead of “Still running”.',
      '• Colour and type: the waiting language already approved (two still ochre bars, “Waiting for you”, LN4’s line 2, the Commit bar); nothing new.\n• Layout: the terminal window as built (QA r6-31/r6-32): the agent’s block, line 2, the status bar, your Commit bar. Only the decided design is drawn (the user, 16 Dec: no before mocks).\n• The one bold idea: a lock wait is a wait for you, so it uses the same mark and words as every other wait for you, and both ends point at each other. Restraint: no claim when the blocker isn’t yours.');
    return { kicker: 'Phase 21 · agents · ' + DEC, title: 'LK · A write waiting on your lock', sub: 'Your transaction is open in your terminal or query tab; Qa21Bot’s UPDATE on the same row blocks on the row lock. Its block, line 2, the status bar and your Commit bar now say Qa21Bot waits for your Commit or Roll back. A lock held outside Jnana stays “Still running”.', frames: [plan, neu, yours, ext, how] };
  };

  /* ---------- AN: no agent mode (for approval, 16 Dec) ---------- */
  /* The user, 16 Dec: “There should be nothing called agent mode at tab level at all … Agent asks for the permission when it is
     connecting for the first time. And then it has full permission to connect to any tab, including the terminal tab. And every
     time agent connects, we show a toast.” Also: “get rid of the commit prompt in AN7”. Today (code): agent_mode.rs holds a
     per-connection AgentMode; agents/turn_on.rs asks “Turn on agent mode for {conn}?”; agents/mod.rs asks “Allow {agent} to use
     Jnana?” the first time; tab/view.rs render_ask shows “For you to run” with Don't run and Run ↵; collab_tools.rs waits
     wait_ms (default 300000), then answers “waiting”. */
  MAKE.agentmode = function (t) {
    var z = TK(t), mm = z.mm, s13 = z.s13, F = X.fonts(t), p = PF(t);
    var AL = J.alpha(t.primary, 0.5);
    var shadow = 'box-shadow: 0 10px 28px ' + J.alpha('#000000', t.dark ? 0.5 : 0.16) + ';';
    var dot = S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; background: ' + t.green + '; margin-right: 6px;');
    var sbConn = [X.glyph('bot', t.primary, 13), S('Qa21Bot connected', c(t.fg, 'font: 500 12px/24px ' + t.sans + '; margin-right: 10px;')), S('Disconnect', c(t.fg, 'font: 500 12px/24px ' + t.sans + ';'))];
    /* The kit toast (gpui-kit Notification, bottom right, as the Merged… toast): one line, “{agent} connected”. No connection:
       an agent connects to Jnana, not to a tab or a connection (the coordinator, 16 Dec). No buttons. */
    var toast = function (bottom) {
      var title = [X.glyph('bot', t.primary, 16), S('Qa21Bot connected', c(t.fg, 'font: 500 13px/20px ' + t.sans + '; margin-left: 8px; white-space: pre;'))];
      return { s: 'position: absolute; right: 18px; bottom: ' + (bottom || 40) + 'px; box-sizing: border-box; padding: 10px 12px 10px 14px; background: ' + t.popover + '; border: 1px solid ' + t.border + '; border-radius: 10px;' + shadow + 'display: flex; flex-direction: column;',
        rows: [row(title, [S('×', c(t.mutedFg, 'font: 400 15px/20px ' + t.sans + '; margin-left: 18px;'))], 'display: flex; align-items: center;', '', 'align-items: center;')] };
    };
    /* AN2: the first connect: the allow-client dialog (agents/mod.rs), the only permission ask. Kept as built; one sentence
       loses its “in agent mode”. */
    var para = function (x, col, font, mb) { return row([S(x, c(col, (font || s13) + 'white-space: normal;'))], [], 'display: block; flex: 1; min-width: 0;', 'display: none;', 'margin-bottom: ' + (mb == null ? 12 : mb) + 'px;'); };
    /* Crisp (the user, 16 Dec: “too cluttered and way too much text … he just need to take an action”): the title, one muted
       line that says which program (name is what it says, path is where it runs: the check that matters), one short sentence,
       the actions with their keys. Everything else moves to the title's ⓘ tooltip (drawn open beside) and the docs. */
    var kh = function (k) { return S(k, 'margin-left: 7px; opacity: 0.72; font: 500 11px/1 ' + t.sans + ';'); };
    var dAllow = X.btn(t, 'Allow', 'primary'); dAllow.inner = kh('↵');
    var dDeny = X.btn(t, 'Don’t allow', 'outline'); dDeny.inner = kh('Esc');
    var dTitle = S('Allow Qa21Bot to use Jnana?', c(t.fg, 'font: 600 15px/22px ' + t.sans + ';')); dTitle.inner = S('i', c(t.mutedFg, 'display: inline-flex; align-items: center; justify-content: center; width: 14px; height: 14px; box-sizing: border-box; border: 1px solid ' + J.alpha(t.mutedFg, 0.7) + '; border-radius: 50%; font: 600 9px/1 ' + t.sans + '; margin-left: 8px; vertical-align: 2px;'));
    var dlgRows = [
      row([dTitle], [], 'display: block; flex: 1;', 'display: none;', 'margin-bottom: 4px;'),
      row([S('Claude Code · ', c(t.mutedFg, mm)), S('/usr/local/bin/claude', c(t.mutedFg, 'font: 400 12px/18px ' + t.mono + ';'))], [], 'display: flex; align-items: center; flex: 1;', 'display: none;', 'margin-bottom: 14px;'),
      para('It can read any connection; each write asks you.', t.fg, null, 18),
      row([], [dDeny, dAllow], 'flex: 1;', 'display: flex; gap: 8px;', 'align-items: center;')
    ];
    var dTip = ['Check that you started this program: the name is what it says it is; the path is where it really runs from.', 'Reads run in any tab, yours included. Each write asks you first, unless you Always allow its writes. A read-only connection refuses its writes.', 'It never sees your passwords. Each statement shows its name and reason where it runs.', 'Change this later in Preferences › Agents.'];
    var first = X.sheet(t, { w: W1, h: 360, noTab: true, cap: 'The first connect: “Allow Qa21Bot to use Jnana?”, the only permission ask, crisp: title, which program, one sentence, the actions',
      note: 'Shown once per program (name and path). ↵ Allow lists it in Preferences › Agents and it connects; Esc Don’t allow refuses it. Nothing else asks the agent’s way in. The ⓘ beside the title holds the rest (open on the right); the before text is in the copy table (AN11).',
      items: [{ s: 'padding: 24px; display: flex; justify-content: center; gap: 24px; align-items: flex-start; background: ' + J.alpha('#000000', t.dark ? 0.35 : 0.12) + ';', ms: 'display: none;', m: [], bs: 'width: 440px; flex: none; box-sizing: border-box; padding: 18px 20px; background: ' + t.popover + '; border: 1px solid ' + t.border + '; border-radius: 12px;' + shadow, rows: dlgRows }] });
    /* The kit tooltip of the title's ⓘ, hovered. */
    first.ov.push({ s: 'position: absolute; left: 1000px; top: 70px; width: 330px; box-sizing: border-box; padding: 8px 10px; background: ' + t.popover + '; border: 1px solid ' + t.border + '; border-radius: 6px;' + shadow + 'display: flex; flex-direction: column;', rows: dTip.map(function (x) { return para(x, t.fg, mm, 4); }) });
    /* AN3: every connect after that: the toast, wherever you are. */
    var older = z.block({ by: 'you', at: '18:40:02', ms: '3 ms', st: ['auto'], title: 'Orders today', sql: 'select count(*) from orders where placed_on = current_date;', first: true, after: [z.box(' count\n   42\n(1 row)')] });
    var on = z.win({ h: 470, front: 1, agentState: 'idle', l2: [dot, S('Connected', c(t.mutedFg, 'font: 500 12px/18px ' + t.sans + ';'))], auto: true, sb: sbConn,
      cap: 'Every connect after that: one line, “Qa21Bot connected”, no question',
      note: 'The toast stays 8 s (hover holds it); a click opens the Agent panel at Qa21Bot’s steps. No connection in it: the agent connects to Jnana, not to a tab. The status bar names it, with Disconnect. Activity keeps “Qa21Bot connected”. Production is no exception.',
      items: [older, z.prompt({ auto: true, ms: '3 ms' })] });
    on.ov.push(toast(40));
    /* AN4: Jnana behind: the macOS notification (UNUserNotificationCenter, as the wait notifications: no buttons, no sound). */
    var mac = X.sheet(t, { w: W1, h: 100, noTab: true, cap: 'Jnana in the background: a macOS notification instead of the toast (no buttons, no sound)',
      note: 'Posted only while Jnana is behind, through the same system notifications as the wait notices (wait_notify.rs), under Preferences › Agents › “Notify me when an agent waits”. A click brings Jnana forward at the Agent panel; the toast is not shown again.',
      items: [{ s: 'padding: 18px 24px;', ms: 'display: none;', m: [], bs: 'width: 420px; box-sizing: border-box; padding: 12px 14px; border-radius: 14px; background: ' + (t.dark ? '#2B2E35' : '#F4F4F1') + '; border: 1px solid ' + t.border + ';' + shadow, rows: [
        row([S('J', c(t.onPrimary, 'display: inline-flex; flex: none; align-items: center; justify-content: center; width: 32px; height: 32px; border-radius: 8px; background: ' + t.primary + '; font: 700 15px/1 ' + t.sans + '; margin-right: 12px;')),
          S('Qa21Bot connected', c(t.fg, 'font: 600 13px/18px ' + t.sans + ';'))], [S('now', c(t.mutedFg, mm))], 'display: flex; align-items: center;', '', 'align-items: center;')] }] });
    /* AN5: the agent in your Terminal 1: a read runs; a write gets the write card. */
    var sqlA = 'update orders set status = \'shipped\' where id = 1042;';
    var och = function (x) { return S(x, c(t.ochre, 'font: 500 12px/18px ' + t.sans + '; white-space: nowrap;')); };
    var aRead = z.block({ by: 'agent', at: '18:44:10', ms: '2 ms', st: ['auto'], title: 'Packed, not shipped', reason: '“Looking for orders the courier missed”', sql: 'select id, status from orders where status = \'packed\' and placed_on < current_date - 2;', after: [z.box(' id   | status\n 1042 | packed\n(1 row)')] });
    var aWrite = z.block({ by: 'agent', st: ['wait'], title: 'Mark 1042 shipped', sql: sqlA, edge: 'ochre', rows: z.writeCard({ w: 900, reason: '“The courier confirmed 1042 left the warehouse”' }) });
    var inYours = z.win({ h: 640, front: 1, agentState: 'idle', t1State: 'wait', auto: true, sb: sbConn,
      l2: [X.pause(t), P.ico('bot', 14, t.primary, { s: 'margin: 0 4px;' }), S('Qa21Bot', c(t.primary, 'font: 600 12px/18px ' + t.sans + '; margin-right: 4px;')), och('wants to write in Shop')],
      cap: 'After that, any tab: Qa21Bot works in your Terminal 1. Its read runs; its write waits on the write card',
      note: 'Each block of the agent’s carries its name in the margin (bot and Qa21Bot, underlined: a click opens its step in the Agent panel) and its reason beside the title, so your own blocks and its blocks read apart. The same rules as in its own terminals: reads run; each write gets the write card unless Qa21Bot has Always allow writes (then it runs, still named); Read-only refuses its writes. The card’s Autocommit tick starts at the agent’s mode here; as you allow, it decides whether this write commits at once (your choice wins; the agent is told which). While the card waits, your prompt line is hidden; it comes back once the card is answered.',
      items: [older, aRead, aWrite] });
    /* AN6: stop and take back: the block's cancel; Remove; Let agents connect. */
    var running = z.block({ by: 'agent', at: '18:46:30', ms: '12 s', run: true, title: 'Orders by status', reason: '“Counting what’s left to ship”', sql: 'select status, count(*) from orders group by status;', first: true,
      after: [[S('Still running · ⌃C or Esc cancels', c(t.mutedFg, s13))]] });
    var PT = '22px 1fr 120px 34px 108px';
    var prefs = { s: 'padding: 16px 16px 14px; border-top: 1px solid ' + t.border + ';', ms: 'display: none;', m: [], bs: 'flex: none; width: 900px;', rows: [
      p.R([p.title('Agents')], [p.lab('Let agents connect'), p.sw(true)], 'margin-bottom: 10px;'),
      p.th(PT, [p.span(p.hd('Agent'), 2), p.hd('Status'), p.span(p.hd('Always allow writes', true), 2)]),
      p.trow(PT, [X.glyph('bot', t.primary, 14), p.two('Qa21Bot', '/usr/local/bin/claude', true), p.hint('Connected now'), p.sw(false, true), p.hint('Asks')], [p.btn('Remove', 'xs', 'background: ' + (t.dark ? '#262A32' : '#E2E2DB') + ';')]),
      row([], [S('Disconnects it and drops its Always allow. It asks again next time.', c(t.fg, mm + 'padding: 4px 8px; background: ' + t.popover + '; border: 1px solid ' + t.border + '; border-radius: 6px;' + shadow))], 'flex: 1;', 'display: flex;', 'margin-top: 4px;')] };
    var stop = X.sheet(t, { w: W1, h: 300, noTab: true, cap: 'Stop and take back: ⌃C or Esc on its block; Remove; Let agents connect',
      note: '⌃C or Esc cancels the agent’s running statement in whichever tab it runs, yours included; the agent hears “cancelled by the user”. The status bar’s Disconnect ends its session. Preferences › Agents › Remove disconnects it and forgets it: the next connect asks “Allow Qa21Bot to use Jnana?” again. Let agents connect off (the page’s top right) disconnects every agent and refuses new ones.',
      items: [running, prefs] });

    /* ask_to_run: one button, Run, in the foot of the prompt section that holds the statement (terminal). */
    var margin = [z.who('agent'), z.st('wait')];
    var faded = function (x) { return S(x, c(t.lineNo, F.q)); };
    /* The user, 16 Dec: “Run prompt should appear below the query, not above it”; “the style of the prompt box need not be
       changed. It can be exactly same as how it is being shown in the allow and always allow prompt. Only different buttons
       here with different prompt.” The write card's own box (z.runCard), under the statement as the write card sits. */
    var reasonA = '“The courier confirmed 1042 left the warehouse. Please make this change yourself.”';
    var filledPrompt = function () {
      var rows = [z.line([S('pg 16', '')], [S('❯ ', c(t.fg, F.q + 'font-weight: 600;')), faded('-- jnana: Mark 1042 shipped')]),
        z.line([S('postgres@postgres', '')], [S('  ', c(t.lineNo, F.q))].concat(X.sqlSpans(sqlA, t.syn, F.q))),
        ].concat(z.runCard({ reason: reasonA, w: 900, m: margin[1], tick: true }));
      return { s: 'padding: 10px 16px 12px; border-top: 1px solid ' + t.border + ';', ms: 'display: none;', m: [], bs: 'flex: 1; min-width: 0;', rows: rows };
    };
    var askTerm = z.win({ h: 440, front: 1, agentState: 'wait', l2: [X.pause(t), P.ico('bot', 14, t.primary, { s: 'margin: 0 4px;' }), S('Qa21Bot', c(t.primary, 'font: 600 12px/18px ' + t.sans + '; margin-right: 4px;')), S('asks you to run a statement', c(t.ochre, 'font: 500 12px/18px ' + t.sans + ';'))], auto: true,
      sb: [X.glyph('bot', t.primary, 13), X.pause(t), S('Qa21Bot is waiting for you to run a statement on Shop', c(t.ochre, 'font: 500 12px/24px ' + t.sans + ';'))],
      cap: 'When the agent wants you to run it (ask_to_run): the statement in your prompt, and under it the write card’s box with “Qa21Bot asks you to run this”, its reason, Run ↵, and the Autocommit tick',
      note: 'For the times the agent wants the statement to be yours (otherwise it runs its own reads and writes, AN5). The box is the write card’s, unchanged (AN5, WC): the same ochre border, tag row, hairline and foot, in the same place under the statement; only the words and the one button differ. The Autocommit checkbox sits in the box’s top-right corner, moved there from the prompt line (the same kit Checkbox, label and tooltip; none on Production or a read-only connection). Here it is your run, so it is your terminal’s tick: ticked, the UPDATE commits as it runs (AN8); unticked, it opens your transaction. No Don’t run: leaving it is the no. ↵ or Run ↵ runs it (edited or not), as you; ↑ brings back what you had typed. The margin shows Waiting for you; line 2 and the status bar say what waits.',
      items: [older, filledPrompt()] });
    /* The coordinator, 16 Dec: ask_to_run targets terminal tabs only; a query tab never gets one (deferred to the query-tab work). */
    var askQuery = X.sheet(t, { w: W1, h: 96, noTab: true, cap: 'Query tabs: deferred',
      items: [P.para(t, 'ask_to_run targets terminal tabs only: a query tab never gets the request, and nothing here changes query tabs. Whether a query tab should take one, and how its run is tagged there, is left to the query-tab work.', { pad: '16px 20px', col: t.fg })] });
    /* After Run: the attribution comment (the Autocommit end line's style). */
    /* The user's run, the user's rules (the user, 16 Dec: “Agent permissions should not apply to this kind of queries,
       because user is the one running it”), and no commit prompt (the user, 16 Dec: “get rid of the commit prompt in AN7”). */
    var yours = z.term({ h: 170, cap: 'After Run: your block, tagged “written by Qa21Bot · run by you”; Autocommit (the default) commits it; no write card, no Commit bar',
      note: 'The UPDATE runs as you and Autocommit commits it: the block ends with Jnana’s two faded lines, “written by … · run by you”, then “committed by Autocommit”, neither part of the statement (Copy leaves them out; History and Activity keep the attribution). Qa21Bot hears status ran. Qa21Bot’s permissions (write card, Always allow writes) play no part; Read-only would refuse it, as any statement of yours. With Autocommit unticked it is an ordinary write of yours in your own transaction (not drawn).',
      items: [z.block({ by: 'you', at: '18:47:09', ms: '4 ms', st: ['auto'], title: 'Mark 1042 shipped', sql: sqlA, first: true, after: [z.faded('-- written by Qa21Bot · run by you · 18:47:09'), z.faded('-- committed by Autocommit · 18:47:09'), z.box('UPDATE 1')] })] });
    /* No answer: the wait ends. */
    var noAns = z.term({ h: 190, cap: 'Nobody ran it: when the agent’s wait ends (wait_ms, 5 min by default) the box goes; the block’s state says “Not run · no answer”; the cursor is back',
      note: 'No box is kept once a request ends, run or not (the user, 16 Dec): the outcome is the block’s own state in the margin, and the prompt line comes back under it. After Run, the block is your run (AN8). The statement leaves your prompt (↑ brings it back). Qa21Bot is told: not run, no answer (status “not_run”, why “no_answer”), never “waiting” forever. Activity’s step says the same. Today the call answers “waiting” and leaves the statement in the prompt.',
      items: [z.block({ by: 'agent', at: '18:47:00', ms: '5 min', st: [[S('⊘', c(t.mutedFg, 'display: inline-block; flex: none; width: 16.75px; font-weight: 600;')), S('Not run · no answer', c(t.mutedFg, 'font-weight: 500;'))]], title: 'Mark 1042 shipped', sql: sqlA, strike: true, first: true }),
        z.prompt({ auto: true, ms: '3 ms' })] });
    /* The copy, before → after (the user, 16 Dec: crisp prompts); nothing dropped silently. */
    var copyT = X.sheet(t, { w: W1, h: 600, noTab: true, cap: 'The prompts’ copy: before → after (what left the prompt went to the ⓘ tooltip or the docs)', items: P.table(t, [['Where', 240], ['Before', 680], ['After', 544]], [
      ['First connect · title', 'Allow Qa21Bot to use Jnana?', 'Same, with an ⓘ'],
      ['First connect · intro', 'A program on this computer is asking to connect. Check that you started it: the name is what the program says it is, the path is where it really runs from.', 'ⓘ tooltip'],
      ['First connect · identity', 'A box: Qa21Bot / Claude Code / /usr/local/bin/claude / folder', 'One muted line: Claude Code · /usr/local/bin/claude (the folder: ⓘ)'],
      ['First connect · what it may do', 'If you allow it, it can read on every connection in agent mode; each write asks you first, unless you always allow it there. A read-only connection refuses its writes.', '“It can read any connection; each write asks you.” The rest: ⓘ'],
      ['First connect · reassurance', 'It never sees your passwords. It works in terminal tabs named after it and gives a reason for every statement … You can change this later in Preferences › Agents.', 'ⓘ tooltip'],
      ['First connect · buttons', 'Don’t allow · Allow Qa21Bot', 'Don’t allow Esc · Allow ↵'],
      ['Write card · foot', 'Allow runs it. It commits with Autocommit, or when Qa21Bot sends COMMIT.', '{agent}’s reason, one line, truncated (the commit rule: WC2 and the docs)'],
      ['Write card · buttons', 'Deny · Always allow · Allow', 'Deny Esc · Allow ↵ ▾ (Always allow writes ⌘↵)'],
      ['Write block · reason', 'Beside the block’s title', 'In the card (not twice)'],
      ['Run box · title', 'For you to run · {name} · Step chip', 'Qa21Bot asks you to run this'],
      ['Run box · guidance', '{name} put it in your prompt below, name and all. Edit either; ↑ brings back what you had typed.', 'Gone (docs); the reason, one line'],
      ['Run box · buttons', 'Don’t run · Run ↵', 'Run ↵; the Autocommit tick top right'],
      ['Write card · tag row', 'Write tag · title', 'Write tag · title · the Autocommit tick top right (starts at the agent’s mode here; your choice wins for this write)']
    ]) });
    var ep = X.sheet(t, { w: W1, h: 900, noTab: true, cap: 'Entry points, and every place agent mode lives today (all removed)', items: P.table(t, [['Entry point (code today)', 470], ['Opens / does', 720], ['Status', 274]], [
      ['A new program connects (agents/mod.rs: “Allow {agent} to use Jnana?”)', 'The only permission ask; crisp: title with ⓘ, which program, “It can read any connection; each write asks you.”, Don’t allow Esc · Allow ↵ (copy: AN11)', stc(t, 'changed')],
      ['An allowed agent connects again', 'Toast “{agent} connected” (Jnana in front) or macOS notification (behind); Activity line; no question', stc(t, 'new')],
      ['A click on the toast or the macOS notification', 'The Agent panel at the agent’s steps', stc(t, 'new')],
      ['Agent works in your terminal or query tab (tools.rs run_in_terminal, read_terminal; collab_tools.rs list_tabs)', 'Allowed in any tab, yours included: its blocks named, reads run, writes get the write card unless Always allow writes, Read-only refuses', stc(t, 'changed')],
      ['Turn-on dialog “Turn on agent mode for {conn}?” with Not now / Turn on agent mode and its Always allow box (agents/turn_on.rs, Asks, turn_on_if_always)', 'Gone; the agent never hears needs_user agent_mode', stc(t, 'removed')],
      ['Terminal › Agent mode (TerminalEvent::SetAgentMode, workspace set_agent_mode, end_agent_mode; “You turned agent mode on/off” in Activity)', 'Gone; Disconnect, Remove and Let agents connect stop agents', stc(t, 'removed')],
      ['Preferences › Agents › Agent mode column and its ⓘ (always_allow.rs MODE_INFO)', 'Gone (AC2, AC3)', stc(t, 'removed')],
      ['The per-connection AgentMode state (agent_mode.rs) and its checks: list_tabs agent_mode, “agent mode is off there” (collab_tools.rs), “open on a connection in agent mode” (file_tools.rs), the palette’s Show agent activity, the Agent panel’s “Agent mode is on for {conn}” (agent_status.rs)', 'Gone: every tab is visible to an allowed agent; Show agent activity is offered while an agent is connected', stc(t, 'removed')],
      ['macOS “{agent} asks to turn on agent mode” (wait_notify.rs)', 'Gone', stc(t, 'removed')],
      ['Agent-facing words (tool descriptions and answers in tools.rs, turn_on.rs, code/mod.rs)', 'No “agent mode” anywhere; open_terminal opens on any connection', stc(t, 'changed')],
      ['{agent}’s block › ⌃C or Esc · status bar › Disconnect', 'Cancels its statement · ends its session, in any tab', stc(t, 'same')],
      ['Preferences › Agents › Remove · Let agents connect off', 'Disconnects and forgets it (it asks again next time) · disconnects every agent', stc(t, 'same')],
      ['ask_to_run: the write card’s box under the statement (terminal tabs only) › Run ↵ · ↵ at the prompt', 'Runs the statement as you, tagged “written by {agent} · run by you”; Autocommit commits it; your rules, no write card', stc(t, 'changed')],
      ['ask_to_run › Don’t run (and its separate card)', 'Gone: not answering is the no', stc(t, 'removed')],
      ['ask_to_run in a query tab', 'None: terminal tabs only; deferred to the query-tab work', stc(t, 'same')],
      ['ask_to_run wait ends', '“Not run · no answer”; the agent hears not_run, no_answer', stc(t, 'changed')],
      ['The prompt line (cursor) while a card waits (write card, Run box)', 'Hidden; once the card is answered (Allow, Deny, Always allow, Run) or the wait ends, the card goes, nothing is kept, the block’s state shows the outcome, and the cursor line comes back', stc(t, 'changed')],
      ['Terminal › Autocommit checkbox while a card waits (Run box, write card)', 'In the card’s top-right corner, on the tag row (the same checkbox; none on Production or read-only); back on the prompt line after. Run box: your tick, your run. Write card: starts at the agent’s mode here; what it shows when you allow decides whether that write commits at once; the agent is told which applied', stc(t, 'changed')],
      ['Shortcuts', 'First-connect dialog: ↵ Allow, Esc Don’t allow. Write card: ↵ Allow, ⌘↵ Always allow writes, Esc Deny (⌘↵ clashes with run statement: see WC12). Run box: ↵ Run; Esc does nothing', stc(t, 'changed')]
    ]) });
    var plan = planSheet(t, 520, '“There should be nothing called agent mode at tab level at all … Agent asks for the permission when it is connecting for the first time. And then it has full permission to connect to any tab, including the terminal tab. And every time agent connects, we show a toast.” And: “get rid of the commit prompt in AN7”.',
      '• Colour and type: tokens only. The toast is the kit Notification (popover surface, bottom right) as the Merged… toast; the agent’s lapis for its name; ochre only for what waits for you (its write card); the attribution lines in the faded comment colour of the Autocommit line.\n• Layout: today’s window, terminal and dialogs. One permission ask, the first connect (AN2, as built). Then one line per connect, “{agent} connected” (AN3, AN4). {agent} works in any tab, your Terminal 1 included, under one set of rules (AN5); you stop it from its block, the status bar, or Preferences (AN6). ask_to_run is for when the agent wants you to run something (AN7–AN10).\n• The one bold idea: there is no mode. Allowing the agent once is the permission; what it does after that shows where it happens, with its name on every block. Restraint: no switch, no per-tab or per-connection question, no badge, no commit prompt after Run.\n• The waiting rule (the user, 16 Dec): while a card waits under a statement (the write card, the Run box), the terminal ends at the card: the prompt line is hidden. Once the card is answered or ends it goes, with nothing kept: the outcome is the block’s own state (Allowed, Denied, Not run · no answer; after Run, your run), and the cursor line comes back. Both cards carry the Autocommit checkbox in their top-right corner instead: on the Run box it is your tick (your run); on the write card it starts at the agent’s mode in this terminal, and what it shows when you allow decides whether that write commits at once (your choice wins; the agent is told which applied). None on Production or read-only.\n• The rule: an agent statement follows the agent’s rules (reads run, the write card unless Always allow writes, Read-only refuses); a statement you ran from ask_to_run is yours (Autocommit, your Read-only), tagged “written by {agent} · run by you”.',
      '• Drawn: first connect (AN2); later connects in front (AN3) and behind (AN4); the agent in your Terminal 1 with a read and a write card (AN5); stop and take back (AN6); ask_to_run (AN7); after Run, Autocommit (AN8); no answer (AN9); query tabs deferred (AN10); the prompts’ copy, before → after (AN11); entry points, every agent-mode place listed removed (AN12).\n• Defaults avoided: no settings toggle to explain, no second ask, no silent connect (always told), no Production exception.', 'Approved 16 Dec, building.');
    return { kicker: 'Phase 21 · agents · Approved 16 Dec, building.', title: 'AN · No agent mode', sub: 'Qa21Bot asks once, the first time it connects (“Allow Qa21Bot to use Jnana?”). After that each connect is one line, “Qa21Bot connected” (a toast, or a macOS notification when Jnana is behind), and it can work in any tab, yours included: reads run, each write gets the write card unless Always allow writes, Read-only refuses. ⌃C or Esc, Disconnect, Remove and Let agents connect stop it. ask_to_run keeps one button, Run; after Run, Autocommit commits, with no commit prompt.', frames: [plan, first, on, mac, inYours, stop, askTerm, yours, noAns, askQuery, copyT, ep] };
  };

  /* ---------- AF: also fixed ---------- */
  MAKE.also = function (t) {
    var z = TK(t);
    var bars = [['One word', 0.5, 'select'], ['One line', 1, 'select * from jnana_tt;'], ['Three lines', 1.5, '1 s + 2 × 0.25 s'], ['Five lines', 2, '1 s + 4 × 0.25 s'], ['Twelve lines', 2, 'capped at 2 s']];
    var chart = { s: 'padding: 14px 20px 6px;', ms: 'display: none;', m: [], bs: 'display: flex; flex-direction: column; gap: 6px;', rows: bars.map(function (b) {
      return row([S(b[0], c(t.fg, z.s13 + 'flex: none; width: 120px;')), S('', 'display: inline-block; flex: none; height: 12px; width: ' + (b[1] * 220) + 'px; border-radius: 3px; background: ' + z.TIME + ';'), S(b[1] + ' s', c(t.fg, 'font: 600 13px/20px ' + t.sans + '; margin-left: 10px; flex: none; width: 40px;')), S(b[2], c(t.mutedFg, z.mm))], [], 'display: flex; align-items: center; gap: 0;', 'display: none;', 'align-items: center;'); }) };
    var type = X.sheet(t, { w: W2, h: 190, noTab: true, cap: 'An agent’s statement types in at a speed set by its size', note: '0.5 s for one word, 1 s for one line, 0.25 s more per extra line, never over 2 s. You can follow it, and a long script doesn’t hold the terminal.', items: [chart] });
    var tabT = X.sheet(t, { w: W2, h: 60, noTab: true, cap: 'An agent’s terminal tab: “Qa21Bot · Terminal 1”', note: 'Its registered name (Qa21Bot), then the terminal’s number (the bare bot after the kind icon, as approved).', top: [P.oneBar(t, [{ kind: 'scratch', title: 'Shop scratch', c: 'shop' }, { kind: 'terminal', title: 'Qa21Bot · Terminal 1', agent: true, c: 'shop', active: true, tw: 180 }], { count: 2, compact: true })], items: [] });
    var list = X.sheet(t, { w: W1, h: 236, noTab: true, cap: 'Also fixed (QA Run 6), no new design', items: P.table(t, [['Fix', 360], ['Now', 1104]], [
      ['Typing speed', 'An agent’s statement types in by size: 0.5 s one word, 1 s one line, +0.25 s per line, 2 s ceiling (AF1)'],
      ['Agent terminal title', '“Qa21Bot · Terminal 1”: the agent’s name, then the terminal’s number (AF2)'],
      ['Preferences keeps the keyboard', 'While Preferences is open, what you type goes to Preferences, not to the terminal behind it'],
      ['{agent}’s name after resume', 'After a resume Qa21Bot keeps its own name (Qa21Bot) on its tab, its blocks and the Agent panel']
    ]).concat([P.para(t, 'Entry points: none new; no shortcuts added.', { pad: '12px 20px', col: t.fg })]) });
    return { kicker: 'Phase 21 · ' + DEC, title: 'AF · Also fixed', sub: 'Small fixes from QA Run 6 that ride along with the boards above. None changes a design; noted so the canvas matches the app.', frames: [type, tabT, list] };
  };

  /* ---------- AGL: the Agent panel after the agent leaves (the user, 17 Dec) ----------
     Today (crates/app, read 17 Dec): the rail's Agent icon shows on a connection while any agent is connected, or when an
     agent touched that connection this run (workspace.rs render_rail, agent_ui.rs agent_page_here); it is blue
     (theme.primary) while any agent is connected, the rail's default (muted) otherwise. After a clean goodbye the panel says
     "{agent} left" / "Its session ended at HH:MM" (agent_status.rs, Run 10; commit 2fb02f5) and the status bar pill goes
     (its words are empty); a session that left but still holds keeps "{agent} not connected · holds {connection}" without
     Disconnect. ⌘⇧A (open_agent_activity) does nothing where agent_page_here is false. The record is per run (AgentSteps,
     in memory), so after a restart the icon and the steps are gone. */
  MAKE.agentleft = function (t) {
    var k = K(t), m12 = k.m12;
    var HB = 'background: ' + t.chrome + ';';
    var dotG = S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; background: ' + t.green + ';');
    var ringM = S('', 'display: inline-block; flex: none; width: 7px; height: 7px; box-sizing: border-box; border-radius: 50%; border: 1.5px solid ' + t.mutedFg + ';');
    var more = P.ib(t, 'ellipsis', { size: 16, box: 24, col: t.fg });
    var fBtn = P.ib(t, 'list-filter', { size: 14, box: 20, col: t.fg });
    /* The title section (agent_status_ui.rs render_agent_header, the H1 header): name and state, then the muted hold line. */
    var title = function (L, holdTxt, holdCol) {
      return [row(L, [more], 'display: flex; align-items: center; gap: 6px; overflow: hidden; min-width: 0;', 'display: flex; align-items: center;', 'align-items: center; height: 34px; box-sizing: border-box; padding: 0 6px 0 12px;' + HB),
        row([S(holdTxt, c(holdCol || t.mutedFg,m12 + 'line-height: 20px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0;'))], [fBtn], 'display: flex; align-items: center; flex: 1; min-width: 0; overflow: hidden;', 'display: flex; align-items: center; margin-left: 6px;', 'align-items: center; height: 20px; box-sizing: content-box; padding: 0 8px 6px 34px; margin-top: -6px;' + HB)];
    };
    var nm = function (x, col) { return k.fix(x, col || t.fg, 'font: 600 14px/20px ' + t.sans + ';'); };
    /* One step: its mark, its words; at the right the agent that did it (o.who) and the time. */
    var ev = function (icon, x, at, o) {
      o = o || {};
      var R = [];
      if (o.tail) R.push(k.fix(o.tail, o.tailCol || t.mutedFg, 'font: 500 12px/18px ' + t.sans + ';'));
      if (o.who) R.push(k.fix(o.who, t.mutedFg));
      R.push(k.fix(at, t.mutedFg));
      return row([icon, k.txt(x, o.dim ? t.mutedFg : t.fg, 'font: ' + (o.dim ? 400 : 600) + ' 13px/20px ' + t.sans + ';')], R, 'display: flex; align-items: center; gap: 6px; overflow: hidden; min-width: 0;', 'display: flex; gap: 8px;', 'align-items: center; padding: 8px 10px 8px 12px;' + (o.err ? '' : 'border-bottom: 1px solid ' + t.border + ';') + (o.first ? 'border-top: 1px solid ' + t.border + ';' : ''));
    };
    var botP = function () { return k.icon('bot', 14, t.primary); }, botM = function () { return k.icon('bot', 14, t.mutedFg); };
    var code = function () { return X.codeMark(t, 14); };
    /* gone: Qa3Bot has left, so its “connected” step's bot mark is muted too (blue marks only a live agent). */
    var qaSteps = function (who, gone) {
      return [ev(code(), 'Count orders by status', '17:14:08', { who: who }), ev(code(), 'Read the pending orders', '17:12:40', { who: who }), ev(gone ? botM() : botP(), 'Qa3Bot connected', '17:10:02', { dim: true, who: who })];
    };
    var activeP = title([k.icon('bot', 16, t.primary), nm('Qa3Bot'), dotG, k.fix('Active', t.fg)], 'since 17:10 · 1 terminal').concat(qaSteps().map(function (r, i) { if (i === 0) r.s += 'border-top: 1px solid ' + t.border + ';'; return r; }));
    var leftP = title([k.icon('bot', 16, t.mutedFg), nm('Qa3Bot left')],'Its session ended at 17:20 · 2 steps').concat([ev(botM(), 'Qa3Bot left', '17:20:11', { dim: true, first: true })]).concat(qaSteps(null, true));
    var secondP = title([k.icon('bot', 16, t.primary), nm('ScoutBot'), dotG, k.fix('Active', t.fg)], 'since 17:41 · 1 terminal').concat([
      ev(code(), 'Check refunds against orders', '17:42:30', { who: 'ScoutBot', first: true }),
      ev(botP(), 'ScoutBot connected', '17:41:05', { dim: true, who: 'ScoutBot' }),
      ev(botM(), 'Qa3Bot left', '17:20:11', { dim: true, who: 'Qa3Bot' })]).concat(qaSteps('Qa3Bot', true));
    /* The status bar's pill (agents/mod.rs status_pill). */
    /* The pill: the kit selection tint, a 7 px dot (or ring) before the words, Disconnect while connected. */
    var pillOf = function (ring, words, disc) {
      var p = S(words, c(t.fg, 'position: relative; display: inline-flex; align-items: center; height: 20px; padding: 0 8px 0 21px; border-radius: 6px; background: ' + t.sel + '; font: 400 12px/20px ' + t.sans + '; white-space: nowrap;'));
      p.inner = S('', 'position: absolute; left: 8px; top: 6.5px; width: 7px; height: 7px; box-sizing: border-box; border-radius: 50%;' + (ring ? 'border: 1.5px solid ' + t.mutedFg + ';' : 'background: ' + t.green + ';'));
      var r = [p];
      if (disc) r.push(S('Disconnect', 'display: inline-flex; align-items: center; height: 18px; box-sizing: border-box; padding: 0 7px; border: 1px solid ' + t.border + '; border-radius: 5px; font: 500 11px/1 ' + t.sans + '; color: ' + t.fg + '; background: ' + t.bg + ';'));
      return r;
    };
    var pillWrap = function (spans) { return spans; };
    var sbConn = pillOf(false, 'Qa3Bot · active on Maria', true);
    var sbHold = pillOf(true, 'Qa3Bot not connected · holds Maria', false);

    var f = [];
    f.push(planSheet(t, 380, '“Agent activity panel should remain even after the agent disconnects, only the panel icon should turn grey from blue.” And QA: on a connection where the agent has done nothing, the header said “{agent} Active”.',
      '• Colour and type: the panel and rail as built (AG, AN); one change of colour only: the rail’s Agent icon goes from the accent to the muted icon token when no agent is connected. Nothing is hidden.\n• The one idea: the Agent panel is a record, not a live view. Once an agent has connected, the icon and the panel stay for the rest of the run on every connection; who is live shows in the icon’s colour, the header’s dot and the status bar.\n• Restraint: no new controls, no new words beyond “left”, “No agent here” and the time.\n• Today, as built: the icon shows where an agent is connected or worked this run, blue while any agent is connected, the rail’s muted colour otherwise; after a clean goodbye the panel already says “Qa3Bot left” and keeps its steps on that connection. It disappears on a connection the agent never touched, ⌘⇧A does nothing there, and a restart drops it all (the record is in memory).',
      'Against the brief: the icon stays and turns grey (AGL3), the steps stay (AGL3, AGL4), a new agent turns it blue again and older steps keep their names (AGL4); the “Active” header with nothing done is fixed (AGL8). Against defaults: no badge, no banner, no toast for leaving.', 'The ask, today’s behaviour, the plan'));
    f.push(k.win({ railSel: 3, botCol: t.primary, sbLine: true, sbR: sbConn, front: 'file', st: { agent: true, panelAgent: true }, panel: activeP, h: 470, cap: 'Connected: the rail’s Agent icon in the accent, the panel live', note: 'As built. The icon is blue while any agent is connected; the status bar’s top line and its pill say so, with Disconnect.' }));
    f.push(k.win({ railSel: 3, botCol: t.mutedFg, front: 'file', st: {}, panel: leftP, h: 470, cap: 'Qa3Bot left: the icon stays, grey; the panel keeps every step', note: 'New: the icon never hides once an agent has connected this run; it only turns grey (the rail’s muted icon token) when no agent is connected. The header says “Qa3Bot left” with its bot mark muted (no dot, no state word), and the hold line “Its session ended at 17:20 · 2 steps”. All steps stay, newest first, with the “Qa3Bot left” step on top. No pill in the status bar and its top line goes back to the hairline (AGL6).' }));
    f.push(k.win({ railSel: 3, botCol: t.primary, sbLine: true, sbR: pillOf(false, 'ScoutBot · active on Maria', true), front: 'file', st: { agent: true, panelAgent: true }, panel: secondP, h: 520, cap: 'A second agent connects later: blue again; older steps keep Qa3Bot', note: 'The header is the live agent (ScoutBot). Every step keeps the name of the agent that did it, at its right end, beside the time (from commit 8fac31d: rows keep the agent name they were written with); “Qa3Bot left” stays in the list between the two sessions.' }));
    f.push(k.win({ railSel: 1, noBot: true, front: 'file', st: {}, panel: k.dbAfter(), h: 520, cap: 'No agent has connected this run: no Agent icon (as built)', note: 'Unchanged: before any agent has connected (since Jnana started), the rail has no Agent icon, as in board AN. The first connect adds it on every connection, blue. ⌘⇧A here opens the Agent panel’s empty state (“No agent has connected yet”) and shows the icon, grey, while the panel is open, so the key never does nothing.' }));
    /* AGL5: the status bar's pill, three states. */
    var sbRow = function (R, line, cap) {
      return { s: 'padding: 10px 16px 6px;', ms: 'display: none;', m: [], bs: 'flex: 1; min-width: 0;', rows: [
        row([S(cap, c(t.fg, 'font: 600 12px/18px ' + t.sans + ';'))], [], '', 'display: none;', 'margin-bottom: 6px;'),
        row([S('MariaDB · Maria · shop', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))], R, '', 'display: flex; align-items: center; gap: 6px;', 'align-items: center; height: 26px; box-sizing: border-box; padding: 0 12px; background: ' + t.chrome + '; border: 1px solid ' + t.border + '; border-top: 1px solid ' + (line ? t.primary : t.border) + '; border-radius: 4px;')] };
    };
    f.push(X.sheet(t, { w: W2, h: 250, noTab: true, cap: 'The status bar’s agent pill: connected, left still holding, left', items: [
      sbRow(sbConn, true, 'Connected (as built): the pill with Disconnect; the top line in the accent'),
      sbRow(sbHold, false, 'Left, still holding Maria (as built): “not connected · holds Maria”, no Disconnect; a click opens the panel'),
      sbRow([], false, 'Left, its session ended (as built): no pill, the hairline; the rail’s grey icon is how back in')], note: 'Unchanged. Nothing is connected, so nothing is offered to disconnect; the grey rail icon and ⌘⇧A open the record.' }));
    /* AGL6: the QA fix: a connection where the agent has done nothing. */
    var noneBefore = title([k.icon('bot', 16, t.primary), nm('Qa3Bot'), dotG, k.fix('Active', t.fg)], 'since 17:10 · 0 terminals');
    var noneAfter = title([k.icon('bot', 16, t.mutedFg), nm('No agent here')], 'Qa3Bot is connected, on Maria').concat([k.note('An agent’s steps on Shop show here. Qa3Bot’s steps are on Maria.', { pad: '12px 14px' })]);
    var zoomShop = function (rows, cap, note) { var z = k.zoom({ w: W3, z: 1.3, h: 300, cap: cap, note: note, st: { shop: true }, panel: rows }); return z; };
    f.push(zoomShop(noneBefore.concat([k.note('', { pad: '6px 14px' })]), 'QA found: on Shop, where Qa3Bot has done nothing, the header said “Qa3Bot · Active”', 'Wrong: Shop’s panel reads as if Qa3Bot were working on Shop; its steps are all on Maria.'));
    f.push(zoomShop(noneAfter, 'Fixed: “No agent here” on a connection with no steps, while an agent is connected elsewhere', 'Title “No agent here” (muted bot, no dot, no state word), the hold line says who is connected and that nothing of its is here; the list is the empty state. With no agent connected at all: “No agent here” and “No agent is connected”. Once Qa3Bot takes a step on Shop, the header becomes Qa3Bot’s.'));
    /* AGL9: the code-run line (agent_status.rs run_end_line) by how the run ended. QA: it said “Code run c170 completed”
       when its one statement failed, while the agent's answer said completed_with_errors (code/mod.rs). Existing rows only:
       the title section with its hold line, and the step rows; Danger (t.red) for what failed. */
    var xM = function () { return k.icon('x', 14, t.red); };
    var errLine = function (x) { return row([S(x, c(t.red, m12 + 'font-family: ' + t.mono + '; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0;'))], [], 'display: flex; min-width: 0; overflow: hidden;', 'display: none;', 'padding: 0 10px 8px 32px; margin-top: -4px; border-bottom: 1px solid ' + t.border + ';'); };
    var head = function () { return [k.icon('bot', 16, t.primary), nm('Qa3Bot'), dotG, k.fix('Active', t.fg)]; };
    /* One state: its caption and what it means above, then the panel's own rows (420 wide, so the longest line, c171's, fits). */
    var runState = function (cap, desc, rows) {
      return [{ s: 'padding: 12px 16px 6px;', ms: 'display: none;', m: [], bs: 'flex: 1; min-width: 0;', rows: [
          row([S(cap, c(t.fg, 'font: 600 12px/18px ' + t.sans + ';'))], [], '', 'display: none;', ''),
          row([S(desc, c(t.mutedFg, m12 + 'white-space: normal;'))], [], 'min-width: 0;', 'display: none;', '')] },
        { s: 'padding: 0 16px 4px;', ms: 'display: none;', m: [], bs: 'width: 420px; flex: none; border: 1px solid ' + t.border + '; border-radius: 6px; overflow: hidden; background: ' + P.WASH(t) + ';', rows: rows }];
    };
    var errTxt = 'ERROR: column "status" does not exist';
    f.push(X.sheet(t, { w: W2, h: 800, noTab: true, cap: 'The code-run line: completed, completed with errors, failed, cancelled', items: [].concat(
      runState('Completed (as built)', 'Every step ran without an error. Muted, as every hold line.',
        title(head(), 'Code run c169 completed at 17:13 · 1 step').concat([ev(code(), 'Count orders by status', '17:13:52', { first: true })])),
      runState('Completed with errors (new)', 'Only some steps failed: “completed with errors” and how many, in Danger; the failed step carries “failed” and its error under it, the step that ran stays as it is.',
        title(head(), 'Code run c171 completed with errors · 1 of 2 steps failed', t.red).concat([ev(xM(), 'Count orders by status', '17:16:30', { first: true, tail: 'failed', tailCol: t.red, err: true }), errLine(errTxt), ev(code(), 'Read the pending orders', '17:16:29')])),
      runState('Failed (fixed)', 'Every step failed (the user, 18 Dec): “failed” and the count, in Danger; each failed step marked. QA’s c170 had one statement and it failed; the line said “Code run c170 completed”.',
        title(head(), 'Code run c170 failed · 1 of 1 step failed', t.red).concat([ev(xM(), 'Count orders by status', '17:14:08', { first: true, tail: 'failed', tailCol: t.red, err: true }), errLine(errTxt)])),
      runState('Cancelled (as built)', 'You stopped it: who and when, muted, never Danger; the step it stopped is “cancelled” and is not counted as run.',
        title(head(), 'You stopped code run c172 at 17:18 · 1 step ran').concat([ev(code(), 'Read the pending orders', '17:18:02', { first: true, dim: true, tail: 'cancelled' }), ev(code(), 'Count orders by status', '17:17:58')]))
    ), note: 'Only the words and their colour change; the rows are the panel’s own. The agent is told the same: completed, completed_with_errors with the failed step and its error, failed, or stopped by you.' }));
    f.push(X.sheet(t, { w: W1, h: 360, noTab: true, cap: 'Entry points with no agent connected (and with one, for comparison)', items: P.table(t, [['Entry point', 330], ['No agent connected: opens', 700], ['Status', 434]], [
      ['Rail › Agent icon (grey; blue while one is connected)', 'The Agent panel for the connection in front: its steps and “{agent} left”, or “No agent here”. Before any agent has connected this run there is no icon (AGL5)', stc(t, 'changed')],
      ['⌘⇧A Show agent activity (every context)', 'The same panel. Today it does nothing where no agent is connected or worked; after: always opens, the empty state when there is nothing (“No agent has connected yet”)', stc(t, 'changed')],
      ['Status bar › agent pill', 'No pill after a clean goodbye; while a left session still holds the connection, “{agent} not connected · holds {connection}” opens the panel (as built)', stc(t, 'same')],
      ['“{agent} connected” toast or macOS notification (click)', 'The Agent panel at that agent’s steps; if the agent has left meanwhile, the same panel in its left state (AGL3)', stc(t, 'same')],
      ['Palette › Show agent activity', 'As ⌘⇧A', stc(t, 'changed')]
    ]) }));
    return { kicker: 'Phase 21b · agents · Approved 18 Dec 2026', title: 'AG · Agent panel after the agent leaves', sub: 'The Agent panel is the record of what agents did, so it outlives the agent. Once an agent has connected, the rail’s Agent icon stays on every connection for the rest of the run: blue while an agent is connected, grey (the rail’s muted icon) when none is. The panel keeps every step; its header says “Qa3Bot left” and when its session ended. A later agent turns the icon blue again and its own steps join the list; older steps keep their agent’s name. Also fixed (QA): a connection where the agent has done nothing says “No agent here”, never “{agent} Active”; the code-run line says “failed” when every step failed and “completed with errors” when only some did.\nRestart: not in this change: the record is kept for the run only.', frames: f };
  };

  /* ---------- CS: one connection state, told the same everywhere (the user, 18 Dec) ---------- */
  /* Rows are the terminal owner's survey of 18 Dec (fix/agent-truth): 1 all connected, 2 the terminal's own session lost, 3 another
     held session lost, 6 the terminal's own open failed, 7 the registry reconnecting, 9 idle, 10 a failed connect. Before = as built
     (header_ui.rs:678-717, status.rs:210-235, workspace.rs:3014-3041 and 3165-3179, offline.rs:577); After = the proposal. */
  MAKE.cs = function (t) {
    var k = K(t), m12 = k.m12, A = X.A(t);
    var b12 = 'font: 500 12px/18px ' + t.sans + ';';
    /* The marks, one per state (status.rs StatusMark): green dot, muted ring, ochre spinner, red dot, red cross, ochre dot. */
    var MK = {
      ok: function () { return S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; background: ' + t.green + ';'); },
      ring: function () { return S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; box-sizing: border-box; border: 1.5px solid ' + t.mutedFg + ';'); },
      spin: function (col) { var s = X.spinner(t, col || t.ochre); s.s += 'margin-right: 0;'; return s; },
      dot: function (col) { return S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; background: ' + col + ';'); },
      x: function () { return k.icon('x', 12, t.red, ''); }
    };
    /* The connection header in the left panel (line 1 Shop, line 2 the state). */
    var hdr = function (L2, R2) {
      return [row([P.ico('postgres', 16, P.PG(t)), k.txt('Shop', t.fg, 'font: 600 13px/20px ' + t.sans + ';')], [P.ib(t, 'chevron-down', { size: 14, box: 22, col: t.mutedFg })], 'display: flex; align-items: center; gap: 8px; overflow: hidden; min-width: 0;', '', 'align-items: center; padding: 10px 8px 0 14px;'),
        row(L2, R2 || [], 'display: flex; align-items: center; gap: 6px; overflow: hidden; min-width: 0;', 'display: flex; align-items: center;', 'align-items: center; min-height: 24px; padding: 2px 10px 8px 14px;')];
    };
    /* The status bar, front tab Terminal 1 (the after rule: it follows the front tab, terminals included). */
    var sbar = function (L, R) { return [row(L, R || [], 'display: flex; align-items: center; gap: 6px; overflow: hidden; min-width: 0;', 'display: flex; align-items: center; gap: 6px;', 'align-items: center; height: 26px; box-sizing: border-box; padding: 0 12px; background: ' + t.chrome + ';')]; };
    var sbt = function (x, col, w) { return k.fix(x, col || t.mutedFg, w ? b12 : m12); };
    /* The terminal header (view.rs render_header): the state, the host, the pid and "own connection". */
    var th = function (o) { var r = A.header(o); if (o.spin) r.l[0] = X.spinner(t, t.ochre); if (o.cross) r.l[0] = k.icon('x', 12, t.red, 'margin-right: 6px;'); return [r]; };
    var prompt = function (word, col, btn) {
      var L = [S(word, c(col, 'font: 500 12px/26px ' + t.sans + '; display: inline-block; width: 132px;'))];
      if (btn) L = L.concat(btn.map(function (x) { return k.outline(x); }));
      return [row(L, [], 'display: flex; align-items: center; gap: 8px;', '', 'align-items: center; padding: 8px 16px; border-top: 1px solid ' + t.border + ';')];
    };
    var lab = function (x) { return { s: 'padding: 12px 20px 4px;', ms: 'display: none;', m: [], bs: '', rows: [row([S(x, c(t.mutedFg, 'font: 500 11px/16px ' + t.sans + '; letter-spacing: 0.04em; text-transform: uppercase;'))], [])] }; };
    var box = function (rows, w) { return { s: 'padding: 0 20px 4px;', ms: 'display: none;', m: [], bs: 'width: ' + (w || 380) + 'px; flex: none; background: ' + P.WASH(t) + '; border: 1px solid ' + t.border + '; border-radius: 4px; overflow: hidden;', rows: rows }; };
    var wide = function (rows) { return { s: 'padding: 0 20px 4px;', ms: 'display: none;', m: [], bs: 'flex: 1; min-width: 0; background: ' + t.bg + '; border: 1px solid ' + t.border + '; border-radius: 4px; overflow: hidden;', rows: rows }; };
    var note = function (x, col) { return P.para(t, x, { col: col || t.mutedFg, pad: '10px 20px 12px' }); };
    /* One side of a row: the switcher header, the status bar and the terminal header (with its prompt margin), as the user sees them. */
    var side = function (cap, s, h) {
      var items = [lab('Switcher header (left panel)'), box(s.sw), lab('Status bar · Terminal 1 in front'), wide(s.sb), lab('Terminal 1 header and prompt margin'), wide(s.th.concat(s.pm || []))];
      if (s.note) items.push(note(s.note, s.noteCol));
      return X.sheet(t, { w: W2, h: h || 520, noTab: true, cap: cap, items: items });
    };
    var conn = function (extra, R2) { return hdr([MK.ok(), k.fix(extra ? 'Connected' : 'localhost:5432/shop', t.mutedFg)].concat(extra || []), R2); };
    var thisT = function (word, col) { return [k.fix('·', t.mutedFg), k.fix('this terminal: ' + word, col, b12)]; };
    var pid = 'pid 6652, own connection';
    var sbConnected = sbar([sbt('PostgreSQL 16.15 · Shop · public · ' + pid)]);

    var f = [];
    var plan3 = function (h, ask, plan, check, cap) {
      return X.sheet(t, { w: W1, h: h, noTab: true, cap: cap, items: [P.heading(t, 'The ask (the user, 18 Dec)'), P.para(t, ask, { col: t.fg }), P.heading(t, 'Plan (frontend-design process)', { rule: true }), P.para(t, plan, { col: t.fg }), P.heading(t, 'Checked against the brief and against generic defaults', { rule: true }), P.para(t, check, { col: t.fg })] });
    };
    f.push(plan3(500, '“connection state container which allows us to switch container already shows the state of the connection, both of these should be consistent with each other.” (relayed 18 Dec; the alpha.16 screenshot: the switcher said Not connected with Connect while the terminal said Connected)',
      '• The rule: two scopes, one vocabulary. The switcher header tells the connection’s own state; a tab (the terminal’s header, and the status bar while that tab is in front) tells its own session. They may differ, but never with different words for the same state, and the switcher says so in place when the front tab differs (“· this terminal: Session lost”).\n• One set of words, marks and actions (CS2): Connected (green dot) · Connecting… and Reconnecting… (ochre spinner) · Session lost (red dot) + Reconnect · Not answering (ochre dot) + Retry · Password refused (red ×) + Enter password… · Can’t connect: why (red ×) + Retry · Not connected (muted ring) + Connect · Waiting for Connect (muted ring) + Connect.\n• A lost session is counted, never escalated: one lost terminal no longer turns a connected connection into “Not connected · Connect” (row 2); another tab’s lost session reads “Connected · 1 session lost” with Reconnect (row 3).\n• The status bar follows the front tab, terminals included (today it shows the pool’s session with a terminal in front, so it said Connected beside a lost terminal).\n• Colour and type: Jnana’s tokens, the header as built (13 px 600 name, 12 px state); the one change of colour is Session lost from ochre to red in the switcher, so it matches the terminal (today ochre in one, red in the other). No new component; the words move between the places that already exist.',
      'Against the brief: every frame shows the switcher, the status bar and the terminal side by side, before and after, for survey rows 1, 2, 3, 6, 7, 9 and 10; each after says the same state in the same words. Against defaults: no banner, no toast, no new badge; the count and “this terminal” ride on line 2 the header already has. Open for you: the terminal’s “Try again” becomes the shared words (Reconnect for a lost session, Retry for a failed open); the terminal canvas’s ER10 shows it.', 'The ask and the plan'));

    var mk = function (spans) { return [spans]; };
    var stRows = [
      ['Connected', [MK.ok()], 'Connected (switcher line 2: the host when nothing else follows)', '–', 'green dot'],
      ['Connecting…', [MK.spin()], 'Connecting to localhost…', '–', 'ochre spinner (today lapis in the switcher, warning in the terminal)'],
      ['Reconnecting…', [MK.spin()], 'Reconnecting to Shop… (today “Connecting to …” in the switcher, “Connected” in the terminal)', '–', 'ochre spinner'],
      ['Session lost', [MK.dot(t.red)], 'Session lost · 2 min ago (the switcher: “1 session lost” or “this terminal: Session lost” while the connection holds others)', 'Reconnect', 'red dot (today ochre in the switcher, red in the terminal)'],
      ['Not answering', [MK.dot(t.ochre)], 'Shop isn’t answering · tried at 13:42', 'Retry', 'ochre dot'],
      ['Password refused', [MK.x()], 'Password refused', 'Enter password…  Retry', 'red ×'],
      ['Can’t connect', [MK.x()], 'Can’t connect: {the server’s reason}', 'Retry', 'red ×'],
      ['Not connected', [MK.ring()], 'Not connected · idle for 30 min (also after your Esc stopped an open: not a failure, so muted)', 'Connect if never tried; Retry once an open was tried', 'muted ring'],
      ['Waiting for Connect', [MK.ring()], 'Waiting for Connect (Production restored: nothing opens until you choose)', 'Connect', 'muted ring']
    ];
    f.push(X.sheet(t, { w: W1, h: 420, noTab: true, cap: 'One set of words, marks and actions: the same in the switcher, the status bar, the terminal header and its prompt margin', items: P.table(t, [['State', 200], ['Mark', 70], ['Words', 640], ['Action', 190], ['Mark, today and after', 364]],
      stRows.map(function (r) { return [[k.fix(r[0], t.fg, 'font: 600 13px/20px ' + t.sans + ';')], [r[1][0], S('', '')], r[2], r[3], r[4]]; })) }));

    /* Row 1 and row 9 already agree: drawn once each. */
    f.push(side('Row 1 · All connected: already consistent (unchanged)', { sw: conn(), sb: sbConnected, th: th({ host: 'localhost:5432' }), note: 'The switcher shows the host; the status bar the front tab’s session; the terminal “Connected”. Nothing changes.' }, 330));
    f.push(side('Row 9 · Idle (Disconnect, or a restart): already consistent; after, the status bar also offers Connect', { sw: hdr([MK.ring(), k.fix('Not connected', t.mutedFg)], [k.outline('Connect')]), sb: sbar([sbt('Not connected · idle for 30 min')], [k.outline('Connect')]), th: th({ status: 'Not connected', statusColor: t.fg, dot: t.mutedFg, ring: true, host: 'localhost:5432', pid: ' ' }), note: 'Words and ring agree today. The one change: the status bar gains Connect, the same button as the header’s.' }, 330));

    /* Row 2: the user's case (alpha.16). */
    f.push(side('Row 2 · Before: the terminal’s own session lost, the connection otherwise fine (the alpha.16 report)', { sw: hdr([MK.dot(t.ochre), k.fix('Not connected', t.mutedFg)], [k.outline('Connect')]), sb: sbConnected, th: th({ status: 'Session lost', statusColor: t.red, dot: t.red, host: 'localhost:5432', pid: ' ' }), pm: prompt('Not connected', t.red, ['Try again']),
      note: 'Three answers to one question: the switcher says Not connected (with an ochre dot and Connect, because the worst held link wins), the status bar says Connected (it reads the pool’s session, not the terminal’s), the terminal says Session lost in red with Try again.', noteCol: t.fg }, 400));
    f.push(side('Row 2 · After: the connection is connected; this terminal’s session is lost, said the same way in all three', { sw: conn(thisT('Session lost', t.red), [k.outline('Reconnect')]), sb: sbar([MK.dot(t.red), sbt('Terminal 1: Session lost · 1 min ago', t.red, true)], [k.outline('Reconnect')]), th: th({ status: 'Session lost', statusColor: t.red, dot: t.red, host: 'localhost:5432', pid: ' ' }), pm: prompt('Session lost', t.red, ['Reconnect']),
      note: 'One word, one mark, one action: Session lost, a red dot, Reconnect (it opens a new session for this terminal only; the connection and its other tabs are untouched). The switcher keeps Connected for the connection and adds “· this terminal: Session lost” while Terminal 1 is in front. Under 300 px of sidebar it shortens to “· this terminal lost”; the ▾ menu and hover say it in full.' }, 400));

    /* Row 3: another tab's session lost, the terminal fine. */
    f.push(side('Row 3 · Before: another tab’s session lost (Query 2), Terminal 1 fine', { sw: hdr([MK.dot(t.ochre), k.fix('Not connected', t.mutedFg)], [k.outline('Connect')]), sb: sbConnected, th: th({ host: 'localhost:5432' }),
      note: 'The switcher escalates one lost query session to the whole connection (“Not connected · Connect”); the status bar and the terminal say Connected.', noteCol: t.fg }, 360));
    f.push(side('Row 3 · After: the connection is connected and counts the lost session', { sw: conn([k.fix('·', t.mutedFg), k.fix('1 session lost', t.ochre, b12)], [k.outline('Reconnect')]), sb: sbar([sbt('PostgreSQL 16.15 · Shop · public · ' + pid)], [MK.dot(t.red), sbt('Query 2: Session lost', t.red, true)]), th: th({ host: 'localhost:5432' }),
      note: '“Connected · 1 session lost” in ochre: a count, not a state of the connection. Reconnect reopens the lost one; a click on the count fronts Query 2, which then says Session lost in red, as in row 2. The status bar names it at its right end, like “1 other needs you”.' }, 360));

    /* Row 6: the terminal's own open failed while the connection is up. */
    f.push(side('Row 6 · Before: Terminal 1 couldn’t open its own session; the connection is up', { sw: conn(), sb: sbConnected, th: th({ status: 'Not answering', statusColor: t.ochre, dot: t.ochre, host: 'localhost:5432', pid: ' ' }), pm: prompt('Not connected', t.red, ['Try again']),
      note: 'The switcher and status bar say Connected; the terminal says Not answering, with “Not connected” in red under it and Try again.', noteCol: t.fg }, 400));
    f.push(side('Row 6 · After: the switcher names this terminal’s state; the words match', { sw: conn(thisT('Not answering', t.ochre), [k.outline('Retry')]), sb: sbar([MK.dot(t.ochre), sbt('Terminal 1: Shop isn’t answering · tried at 13:42', t.ochre, true)], [k.outline('Retry')]), th: th({ status: 'Not answering', statusColor: t.ochre, dot: t.ochre, host: 'localhost:5432', pid: ' ' }), pm: prompt('Not answering', t.ochre, ['Retry']),
      note: 'Not answering everywhere, ochre everywhere, Retry everywhere. The prompt margin says the state itself instead of a red “Not connected”. Password refused would say Password refused with Enter password… and Retry, in red, in all three.' }, 400));

    /* Row 7: the registry reconnecting a lost session. */
    f.push(side('Row 7 · Before: Shop reconnecting after a dropped link', { sw: hdr([MK.spin(), k.fix('Connecting to localhost…', t.mutedFg)]), sb: sbar([MK.spin(), sbt('Reconnecting to Shop…')]), th: th({ host: 'localhost:5432' }),
      note: 'The switcher says Connecting, the status bar Reconnecting, the terminal Connected (its link maps the db’s Reconnecting to Open).', noteCol: t.fg }, 400));
    f.push(side('Row 7 · After: Reconnecting… in all three, the terminal included', { sw: hdr([MK.spin(), k.fix('Reconnecting to localhost…', t.mutedFg)]), sb: sbar([MK.spin(), sbt('Reconnecting to Shop…')]), th: th({ status: 'Reconnecting…', statusColor: t.fg, spin: true, host: 'localhost:5432', pid: ' ' }), pm: prompt('Reconnecting…', t.ochre),
      note: 'The terminal says Reconnecting… with the same ochre spinner, and its prompt waits (↵ runs once the link is back, or ends at 25 s, as built). Needs link_state to map the db’s Reconnecting to Connecting.' }, 400));

    /* Row 10: a failed connect. */
    f.push(side('Row 10 · Before: the connect failed (password)', { sw: hdr([MK.x(), k.txt('Can’t connect: password authentication failed for user “postgres”', t.red)], [k.outline('Retry')]), sb: sbar([sbt('Couldn’t connect: password authentication failed for user “postgres”', t.red)]), th: th({ status: 'Password refused', statusColor: t.red, dot: t.red, host: 'localhost:5432', pid: ' ' }), pm: prompt('Not connected', t.red, ['Enter password…', 'Try again']),
      note: 'Three wordings of one failure: “Can’t connect: …” with Retry, “Couldn’t connect: …” with nothing, “Password refused” with Enter password… and Try again.', noteCol: t.fg }, 400));
    f.push(side('Row 10 · After: Password refused, with the same two buttons everywhere', { sw: hdr([MK.x(), k.fix('Password refused', t.red, b12)], [k.outline('Enter password…'), S('', 'display: inline-block; width: 6px;'), k.outline('Retry')]), sb: sbar([MK.x(), sbt('Password refused for postgres on Shop', t.red, true)], [k.outline('Enter password…'), k.outline('Retry')]), th: th({ status: 'Password refused', statusColor: t.red, cross: true, host: 'localhost:5432', pid: ' ' }), pm: prompt('Password refused', t.red, ['Enter password…', 'Retry']),
      note: 'The short words name the state; the server’s full message stays one hover away (the header’s tooltip, the terminal’s opening line). Other failures read “Can’t connect: {reason}” with Retry, and Not answering as in row 6.' }, 400));

    f.push(X.sheet(t, { w: W1, h: 400, noTab: true, cap: 'Entry points: Connect, Reconnect, Retry, Enter password… (where each sits and what it does)', items: P.table(t, [['Action', 200], ['Where it sits', 560], ['What it does', 560], ['Status', 144]], [
      ['Connect', 'Switcher header line 2, status bar right end and the terminal prompt margin, only for a connection never tried this run (Not connected, Waiting for Connect); ⌘K “Connect”', 'Opens the connection (asks for the password first when none is kept). As built 18 Dec 2026 (QA Run 12e): never shown once an open was tried; that is Retry, so all three places say the same verb', stc(t, 'changed')],
      ['Reconnect', 'Switcher header line 2 beside “this terminal: Session lost” or “1 session lost”; status bar right end; the terminal prompt margin (today “Try again”); header ▾ Reconnect', 'Opens a new session for the lost one only: this terminal’s, or the counted tab’s. Never closes the others', stc(t, 'changed')],
      ['Retry', 'Switcher header, status bar right end and the terminal prompt margin, for any open that was tried and stopped or failed: Can’t connect, Not answering, this terminal’s failed open, and Not connected after your Esc (muted: not a failure)', 'Tries the same open again: the connection’s, or this terminal’s own. As built 18 Dec 2026 (QA Run 12e): the switcher, the status bar and the terminal read the same verb for a given state', stc(t, 'changed')],
      ['Enter password…', 'Switcher header and status bar on Password refused; the terminal prompt margin (as built)', 'The password prompt, then the open (as built)', stc(t, 'same')],
      ['“1 session lost” (click)', 'Switcher header line 2', 'Fronts the tab whose session was lost', stc(t, 'new')],
      ['Shortcuts', 'No new key. ↵ at a not-connected prompt keeps today’s rule: not run, the statement stays, the note says why', '–', stc(t, 'same')]
    ]) }));

    /* As built 18 Dec 2026 (QA Run 12, header_ui.rs switcher_menu, down_word): the switcher list in two groups. A connection that
       failed or was never connected sits under “Not connected”, after a separator, with its state word in the shared colour;
       connected, connecting, reconnecting and a connection with a lost session (the connection itself is up) stay under “Connected”. */
    var cnt = function (x) { return S(x, c(t.mutedFg, 'font: 400 12px/30px ' + t.sans + '; margin-right: 10px;')); };
    var num = function (x) { return S(x, c(t.mutedFg, 'font: 400 12px/30px ' + t.sans + '; margin-left: 10px; width: 34px; text-align: right;')); };
    var cRow = function (label, o) { o = o || {}; return { icon: 'postgres', col: P.PG(t), label: label, b: o.cur, sel: o.cur, word: o.word, right: [cnt(o.tabs)].concat(o.marks || []).concat([num(o.key)]) }; };
    var tail = [{ head: 'Recent' }, { icon: 'postgres', col: J.alpha(P.PG(t), 0.5), label: 'analytics replica', dim: true }, { label: 'All connections…', key: '⌘⇧O' }, { icon: 'plus', label: 'New connection…', key: '⌘N' }];
    var shopR = cRow('Shop', { cur: true, tabs: '3 tabs', key: '⌃⌘1' });
    var stgR = cRow('staging-db', { word: ['Staging', t.ochre], tabs: '1 tab', key: '⌃⌘2', marks: [P.spin(t)] });
    var deadB = cRow('orders-archive', { tabs: '2 tabs', key: '⌃⌘3' }), idleB = cRow('reports', { tabs: '1 tab', key: '⌃⌘4' });
    var deadA = cRow('orders-archive', { word: ['Can’t connect', t.red], tabs: '2 tabs', key: '⌃⌘3' }), idleA = cRow('reports', { word: ['Not connected', t.mutedFg], tabs: '1 tab', key: '⌃⌘4' });
    var swBefore = P.menu(t, [{ head: 'Connected' }, shopR, stgR, deadB, idleB].concat(tail), { pos: 'left: 24px; top: 54px;', w: 380, search: 'Switch connection…' });
    var swAfter = P.menu(t, [{ head: 'Connected' }, shopR, stgR, '-', { head: 'Not connected' }, deadA, idleA].concat(tail), { pos: 'left: 452px; top: 54px;', w: 380, search: 'Switch connection…' });
    var capAt = function (x, left) { return { s: 'position: absolute; left: ' + left + 'px; top: 22px;', rows: [row([S(x, c(t.mutedFg, 'font: 500 12px/18px ' + t.sans + ';'))], [])] }; };
    var swNote = { s: 'position: absolute; left: 880px; top: 54px; width: 560px;', rows: [row([S('Before (QA Run 12): orders-archive (its connect failed) and reports (never connected this run) sat under “Connected”, with nothing to say they were not.\n\nAs built: they move under “Not connected”, after the menu’s separator and a muted group label, each with its state word in the shared CS colour beside the name (Can’t connect red; Not answering ochre; Password refused red; Not connected muted). Nothing else in the row changes: tab count, live marks, ⌃⌘N.\n\nStill “Connected”: connecting, reconnecting (staging-db, its spinner), and a connection with a lost session: the connection is up, so its row stays here and the count (“1 session lost”) is said on the header’s line 2 (CS8). Read aloud: “orders-archive, Can’t connect”. The group shows only when it has a row; the separator only when both groups do.', c(t.fg, 'font: 400 13px/20px ' + t.sans + ';'))], [], 'white-space: pre-wrap;')] };
    f.push(X.frame(t, { w: W1, h: 430, noTab: true, cap: 'The switcher list: a connection that isn’t connected sits under “Not connected”, never under “Connected” (as built, 18 Dec 2026, QA Run 12)', items: [], ov: [capAt('Before', 24), capAt('As built', 452), swBefore, swAfter, swNote] }));

    /* As built 18 Dec 2026 (QA Run 12, db keep-alive and close detection): how soon a loss shows. */
    f.push(X.sheet(t, { w: W1, h: 160, noTab: true, cap: 'How soon Session lost shows (as built, 18 Dec 2026, QA Run 12)', items: P.table(t, [['What ended the session', 420], ['Noticed', 300], ['Then', 744]], [
      ['The server closed it: a killed session, a restart, a closed SSH tunnel channel', 'within about 1 s, even while idle', 'Session lost (red dot) with Reconnect, in the switcher line, the status bar and the terminal (CS6)'],
      ['A silent network drop (no close reaches Jnana)', 'about 30 s (over SSH, 30–40 s)', 'The same. “Session lost · N min ago” counts from the real loss, not from when it was noticed']
    ]) }));
    return { kicker: 'Phase 21b · connection state · Approved 18 Dec 2026', title: 'CS · One connection state, told the same everywhere', sub: 'The switcher header tells the connection’s own state; a tab’s header, and the status bar while that tab is in front, tell its own session. Where they differ the switcher says so in place (“· this terminal: Session lost”, “1 session lost”), with the same words, marks and buttons as the tab. Before frames are as built (survey of 18 Dec, rows 1, 2, 3, 6, 7, 9, 10). As built 18 Dec 2026 (QA Run 12): the switcher list groups connections that aren’t connected under “Not connected” (CS16); a closed session is noticed within about 1 s, a dropped network in about 30 s (CS17).', frames: f };
  };

  var CODE = { plan: 'PL', database: 'DB', scripts: 'SC', agent: 'AG', connections: 'CN', moves: 'MV', entry: 'EP', tabs: 'TB', access: 'AC', card: 'WC', autoline: 'AL', lock: 'LK', also: 'AF', agentmode: 'AN', agentleft: 'AGL', cs: 'CS' };
  var H = { plan: 1400, database: 2560, scripts: 1880, agent: 3700, connections: 2040, moves: 1800, entry: 1680, tabs: 2690, access: 5120, card: 4580, autoline: 2680, lock: 2200, also: 780, agentmode: 6180, agentleft: 3760, cs: 5140 };
  window.BOARDS21B = { make: function (name, t) {
    /* LN (line 2 states, QA Run 5) is a phase 21 board (lib/tabs.js MAKE.line2), shown here at the coordinator's request. */
    if (name === 'line2') { var l2 = window.BOARDS.make('line2', t, { noToday: true }); l2.h = 2880; return l2; }
    var fn = MAKE[name]; if (!fn) throw new Error('No board ' + name);
    var b = fn(t); b.h = H[name];
    (b.frames || []).forEach(function (f, i) { f.cap = CODE[name] + (i + 1) + (f.cap ? '  ·  ' + f.cap : ''); if (f.capS) f.capS = f.capS.replace('display: none;', ''); });
    return b;
  }, H: H };
})();
