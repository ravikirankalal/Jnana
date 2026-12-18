/* Phase 18 terminal form: the drawing kit every board uses.
   Rows of spans, nothing else: a frame is a window (top rows, a transcript of items, overlays);
   an item is a block (a margin column of lines and a body of rows); a row is left and right spans.
   BEFORE draws today's terminal (one mono for everything); AFTER draws the redesign.
   Tokens come from lib/jn.js; the proposed syntax palette is SYN below (crates/ui/src/themes/jnana.json). */
(function () {
  var J = window.JN;

  /* ---------- theme ---------- */
  function th(name) {
    var t = J.theme(name);
    t.name = name === 'light' ? 'light' : 'dark';
    t.lineNo = t.dark ? '#5C6370' : '#9A9EA6';
    t.sans = 'Inter, system-ui, sans-serif';
    t.mono = "'JetBrains Mono', ui-monospace, monospace";
    /* Syntax palette (one SQL palette for the prompt, past blocks and the editor). It repeats no colour the terminal uses for meaning:
       blue = agent and run time, ochre = uncommitted and Edit, red = error and Delete, green = committed, rose = rolled back, violet = Schema, cyan = Code block, and the Agent panel's code-run heads.
       Sky keywords (semibold; lighter and greener than the agent blue, chosen by the user 13 Dec 2026 from ten options), lime-olive table names (semibold),
       functions ink semibold, literals (strings, numbers, variables) sand, comments grey italic, column names plain ink. */
    t.syn = t.dark
      ? { kw: '#7CC4F2', kwW: 600, tbl: '#C3D17A', tblW: 600, fn: t.fg, fnW: 600, str: '#D8C4A2', num: '#D8C4A2', v: '#D8C4A2', ty: '#7CC4F2', com: '#7A808C', op: '#9AA0AB', id: t.fg, qid: t.fg }
      : { kw: '#16679F', kwW: 600, tbl: '#5C6B10', tblW: 600, fn: t.fg, fnW: 600, str: '#7D6A4F', num: '#7D6A4F', v: '#7D6A4F', ty: '#16679F', com: '#7C818A', op: '#5B616C', id: t.fg, qid: t.fg };
    /* Today's palette (jnana.json as shipped): blue keywords, ochre numbers. */
    t.old = t.dark
      ? { kw: '#8EA8F5', fn: t.fg, fnW: 600, str: '#6CC3A9', num: '#E0AE5C', com: '#6B7280', op: '#9AA0AB', id: t.fg, ty: '#D29EE2', v: '#E0AE5C', qid: t.fg, kwW: 500 }
      : { kw: '#2D56C8', fn: t.fg, fnW: 600, str: '#2E7A6B', num: '#8F5A0D', com: '#80858E', op: '#5B616C', id: t.fg, ty: '#814893', v: '#8F5A0D', qid: t.fg, kwW: 500 };
    t.surface = t.chrome;            /* the result surface: theme.title_bar */
    t.rule = t.border;               /* block hairline: theme.border */
    return t;
  }

  /* ---------- spans and rows ---------- */
  function S(text, style) { return { t: text == null ? '' : String(text), s: style || '' }; }
  function c(col, extra) { return 'color: ' + col + ';' + (extra || ''); }
  function line(spans, style) { return { x: spans || [], s: style || '' }; }
  var ROW = 'display: flex; align-items: flex-start; gap: 12px;';
  var LS = 'flex: 1; min-width: 0; white-space: pre; overflow: hidden;';
  var RS = 'flex: none; display: flex; align-items: center; gap: 8px; white-space: nowrap;';
  function row(l, r, ls, rs, s) { return { l: l || [], r: r || [], ls: LS + (ls || ''), rs: RS + (rs || ''), s: ROW + (s || '') }; }

  function fonts(t) {
    return {
      q: 'font: 400 14px/22px ' + t.mono + '; font-variant-ligatures: none;',
      res: 'font: 400 13px/20px ' + t.mono + '; font-variant-numeric: tabular-nums; font-variant-ligatures: none;',
      meta: 'font: 400 12px/18px ' + t.sans + ';',
      title: 'font: 600 13px/20px ' + t.sans + ';',
      prose: 'font: 400 13px/20px ' + t.sans + ';',
      chrome: 'font: 400 12px/16px ' + t.sans + ';',
      old: 'font: 400 13px/20px ' + t.mono + '; font-variant-ligatures: none;',
      oldSans: 'font: 400 11.7px/20px ' + t.sans + ';'
    };
  }

  /* ---------- SQL tokens ---------- */
  var KW = {};
  ('SELECT FROM WHERE AND OR NOT IN AS ON LEFT RIGHT INNER OUTER FULL CROSS JOIN GROUP BY ORDER HAVING LIMIT OFFSET WITH RECURSIVE UNION ALL DISTINCT CASE WHEN THEN ELSE END IS NULL TRUE FALSE INSERT INTO VALUES UPDATE SET DELETE BEGIN COMMIT ROLLBACK CREATE TABLE INDEX VIEW DROP ALTER EXPLAIN ANALYZE BUFFERS DESC ASC OVER PARTITION FILTER INTERVAL BETWEEN LIKE ILIKE EXISTS RETURNING SAVEPOINT RELEASE TO WORK LATERAL USING FETCH FIRST ROWS ONLY NULLS LAST DECLARE LOOP FOR EXCEPTION RAISE NOTICE DO LANGUAGE PROCEDURE FUNCTION RETURNS CONNECT PRIOR START SHOW DATABASES TABLES DUAL SYSDATE ROWNUM STRAIGHT_JOIN DUPLICATE KEY ON IF REPLACE MERGE MATCHED USE PUT_LINE VARCHAR2 NUMBER').split(' ').forEach(function (k) { KW[k] = 1; });
  var TY = { 'numeric': 1, 'int': 1, 'int8': 1, 'bigint': 1, 'text': 1, 'date': 1, 'timestamptz': 1, 'jsonb': 1, 'uuid': 1, 'interval': 1, 'varchar': 1 };
  var RX = /(--.*$|\/\*.*?\*\/|'(?:[^']|'')*'?|"[^"]*"|`[^`]*`|\d+(?:\.\d+)?|::|:=|&&?[A-Za-z_]\w*|:[A-Za-z_]\w*|[A-Za-z_][A-Za-z0-9_$#]*|\s+|.)/g;
  function sqlSpans(text, P, base) {
    base = base || '';
    var parts = text.match(RX) || [];
    var out = [];
    var afterCast = false;
    /* Table names: the name (schema.table too) after FROM, JOIN, INTO, UPDATE, TABLE, DESCRIBE, and after a comma in a FROM list. */
    var wantTbl = false, inFrom = false, dotNext = false;
    for (var i = 0; i < parts.length; i++) {
      var p = parts[i];
      var st;
      if (/^\s+$/.test(p)) { out.push(S(p, base)); continue; }
      if (p.indexOf('--') === 0 || p.indexOf('/*') === 0) st = c(P.com, 'font-style: italic;');
      else if (p[0] === "'") st = c(P.str);
      else if (p[0] === '"' || p[0] === '`') st = c(P.qid);
      else if (/^\d/.test(p)) st = c(P.num);
      else if (p === '::') { st = c(P.op); afterCast = true; out.push(S(p, base + st)); continue; }
      else if (/^(&|:[A-Za-z_])/.test(p) && p !== ':=') st = c(P.v);
      else if (/^[A-Za-z_]/.test(p)) {
        var j = i + 1; while (j < parts.length && /^\s+$/.test(parts[j])) j++;
        var call = parts[j] === '(';
        var U = p.toUpperCase();
        var isKw = KW[U] && !(call && !/^(IN|EXISTS|VALUES|OVER|FILTER|AS|USING|ON|AND|OR|NOT|INTO|JOIN|FROM)$/i.test(p));
        if (afterCast && TY[p.toLowerCase()]) st = c(P.ty);
        else if (P.tbl && (dotNext || (wantTbl && !isKw && (!call || wantTbl === 'INTO')))) {
          st = c(P.tbl, P.tblW ? 'font-weight: ' + P.tblW + ';' : '');
          wantTbl = false; dotNext = parts[i + 1] === '.';
        }
        else if (isKw) {
          st = c(P.kw, 'font-weight: ' + P.kwW + ';');
          /* INTO keeps its word: there a "(" after the name opens the column list, not a call. */
          if (/^(FROM|JOIN|INTO|UPDATE|TABLE|DESCRIBE|DESC)$/.test(U) && !(U === 'DESC' && i > 0)) wantTbl = U === 'INTO' ? 'INTO' : true;
          if (U === 'FROM') inFrom = true; else if (/^(WHERE|GROUP|ORDER|LIMIT|HAVING|ON|SET|VALUES|UNION|RETURNING)$/.test(U)) inFrom = false;
        }
        else if (call) { st = c(P.fn, P.fnW ? 'font-weight: ' + P.fnW + ';' : ''); wantTbl = false; }
        else { st = c(P.id); wantTbl = false; }
      } else {
        st = c(P.op);
        if (p === '.' && dotNext) { out.push(S(p, base + st)); continue; }
        if (p === ',' && inFrom) wantTbl = true;
        dotNext = false;
      }
      afterCast = false;
      out.push(S(p, base + st));
    }
    return out;
  }

  /* ---------- result tables (the client's text, as psql aligns it) ---------- */
  function isNum(v) { return typeof v === 'number' || (/^-?[\d,]+(\.\d+)?%?$/.test(String(v)) && String(v) !== ''); }
  function cell(v) { return v == null ? '' : String(v); }
  function table(cols, rows) {
    var num = cols.map(function (cn, i) { return rows.length > 0 && rows.every(function (r) { return r[i] == null || r[i] === '(null)' || r[i] === 'NULL' || isNum(r[i]); }); });
    var w = cols.map(function (cn, i) { return Math.max(cn.length, rows.reduce(function (m, r) { return Math.max(m, cell(r[i]).length); }, 0)); });
    return { cols: cols, rows: rows, num: num, w: w, chars: w.reduce(function (a, b) { return a + b + 3; }, -1) };
  }
  function pad(s, n, right) { s = String(s); while (s.length < n) s = right ? ' ' + s : s + ' '; return s; }
  function center(s, n) { var l = Math.floor((n - s.length) / 2); return pad(pad('', l) + s, n); }

  /* Spans for one row of a table. kind: 'head' | 'row'. P: palette for values (colour results). */
  function tableLine(T, t, i, P, opt) {
    opt = opt || {};
    var out = [];
    var faint = c(t.lineNo);
    for (var k = 0; k < T.cols.length; k++) {
      if (k > 0) out.push(S('│', faint));
      if (i < 0) { out.push(S(' ' + center(T.cols[k], T.w[k]) + ' ', c(opt.headColor || t.fg, 'font-weight: 600;'))); continue; }
      var v = T.rows[i][k];
      var txt = ' ' + pad(cell(v), T.w[k], T.num[k]) + ' ';
      var st;
      if (v == null || v === '(null)' || v === 'NULL') st = c(t.lineNo);
      else if (T.num[k] && P) st = c(P.num);
      else if (P && /^\d{4}-\d\d-\d\d/.test(String(v))) st = c(P.str);
      else if (P && /^(t|f|true|false)$/.test(String(v))) st = c(P.kw);
      else st = c(t.fg);
      if (opt.mark && opt.mark.indexOf(i) >= 0) st = opt.markInk ? c(t.fg, 'font-weight: 600;') : c(t.ochre, 'font-weight: 600;');
      out.push(S(txt, st));
    }
    return out;
  }

  /* ---------- shared bits ---------- */
  function initials(name) {
    var words = name.trim().split(/\s+/);
    return words.length > 1 ? (words[0][0] + words[1][0]).toUpperCase() : (words[0][0].toUpperCase() + (words[0][1] || '').toLowerCase());
  }
  /* The marks, bare (the user, 14 Dec 2026: "All icons used in the app are bare icons, except for the agent icon. It is boxed in."; the
     phase 21 icon rule, which phase 20 adopts): no box, ring, circle or fill behind either. The agent: Lucide bot, lapis (primary).
     You: Lucide user, ink. Drawn as a CSS mask of the app's own Lucide paths (stroke 2 on the 24 grid), so every renderer shows them. */
  var GLYPH = {
    bot: 'M12 8V4H8 M6 8h12a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2z M2 14h2 M20 14h2 M15 13v2 M9 13v2',
    user: 'M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2 M8 7a4 4 0 1 0 8 0a4 4 0 1 0-8 0',
    /* Code run (drawn for Jnana, 14 Dec 2026; Lucide braces plus a play triangle, 24 grid, stroke 2, round caps): "code the agent
       ran as one run". Candidates were Lucide code-xml and braces; none says "runs" on its own. */
    coderun: 'M8 3H7a2 2 0 0 0-2 2v5a2 2 0 0 1-2 2a2 2 0 0 1 2 2v5a2 2 0 0 0 2 2h1 M16 21h1a2 2 0 0 0 2-2v-5a2 2 0 0 1 2-2a2 2 0 0 1-2-2V5a2 2 0 0 0-2-2h-1 M10 9.2v5.6l4.6-2.8z',
    codexml: 'M18 16l4-4-4-4 M6 8l-4 4 4 4 M14.5 4l-5 16',
    braces: 'M8 3H7a2 2 0 0 0-2 2v5a2 2 0 0 1-2 2a2 2 0 0 1 2 2v5a2 2 0 0 0 2 2h1 M16 21h1a2 2 0 0 0 2-2v-5a2 2 0 0 1 2-2a2 2 0 0 1-2-2V5a2 2 0 0 0-2-2h-1'
  };
  function glyph(name, col, size) {
    var url = 'url("data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="' + GLYPH[name] + '"/></svg>') + '")';
    return S('', 'flex: none; display: inline-block; width: ' + size + 'px; height: ' + size + 'px; vertical-align: middle; margin-right: 6px; background: ' + col + '; -webkit-mask: ' + url + ' center / contain no-repeat; mask: ' + url + ' center / contain no-repeat;');
  }
  /* You: the bare person glyph in ink. */
  function youMark(t, size) { return glyph('user', t.fg, size || 14); }
  /* Code run cyan: the permission card's Code block colour (phase 18), now also the code-run mark. Clear of ochre, red, steel blue,
     lapis, green, rose and phase 21's violet, magenta and olive. */
  function codeCol(t) { return t.dark ? '#67C6CF' : '#0F7680'; }
  /* The code-mode section mark (the user, 14 Dec 2026): the bare braces-and-play glyph in code cyan, used only on the Agent activity
     panel's code-run heads. It is not an actor: the actors stay you and the agent, and every actor row keeps its mark. */
  function codeMark(t, size, which) { return glyph(which || 'coderun', codeCol(t), size || 14); }
  /* The agent: the bare bot glyph in lapis (name kept for callers; the glyph does not change by agent). */
  function mark(t, name, size) { return glyph('bot', t.primary, size || 16); }
  /* Running (phase 18/20, the user's call): the one motion for "a statement is running". A 10 px ring, its track at 25 %, a quarter
     arc in the ink, turning once per 800 ms, ease-in-out (gpui-kit Spinner's own speed and easing). It turns only while the statement
     runs and stops the frame it ends, when the end state's icon takes its place. Reduce motion: it does not turn (o.still), and the
     ticking time beside it says it is live. o.rot draws one frame of the turn (the motion boards' filmstrip). */
  function spinner(t, col, o) {
    o = o || {};
    var move = o.still ? (o.rot ? 'transform: rotate(' + o.rot + 'deg);' : '') : 'animation: jn-spin 800ms cubic-bezier(0.4, 0, 0.2, 1) infinite;';
    return S('', 'display: inline-block; width: 10px; height: 10px; box-sizing: border-box; border-radius: 50%; border: 1.5px solid ' + J.alpha(col || t.fg, 0.25) + '; border-top-color: ' + (col || t.fg) + '; vertical-align: middle; margin-right: 6px; flex: none;' + move);
  }
  /* Waiting for you: two short ochre bars, still (paused, for you). Not a ring, so it never reads as Uncommitted's ○ or the spinner. */
  function pause(t, col) {
    var k = col || t.ochre;
    return S('', 'display: inline-block; flex: none; width: 8px; height: 9px; vertical-align: middle; margin-right: 6px; background: linear-gradient(to right, ' + k + ' 0 2.5px, transparent 2.5px 5.5px, ' + k + ' 5.5px 8px);');
  }
  function dot(col, ring) { return S('', 'display: inline-block; width: 7px; height: 7px; border-radius: 50%; box-sizing: border-box; vertical-align: middle; margin-right: 6px; ' + (ring ? 'border: 1.5px solid ' + col + ';' : 'background: ' + col + ';')); }
  /* Committed and Autocommitted (the user's call, phases 18 and 20): one ✓✓ pair, icon only, in the margin's 16.75 px icon column and
     the Agent panel alike. Autocommitted: both ticks green, 600, tight (Jnana committed it). Committed: green, then a primary-blue
     tick, 800, 2 px further out (you or the agent committed it): shape and weight differ, not colour alone. o.hover (or focus)
     expands it in place: its word follows in muted ink on the selection fill (120 ms ease; instant under Reduce motion). */
  /* The live in-place reveal (the user's call, 13 Dec): an icon (or pair) is lifted above a focusable span that covers it; hovering
     or focusing that span shows its word after the icon, in muted ink on the selection fill (Board.dc.html's CSS: 120 ms ease,
     none under Reduce motion). cover: the icon's width in px, so the fill starts under the icon. */
  function lift(sp) { sp.s += 'position: relative; z-index: 1; pointer-events: none;'; return sp; }
  function reveal(t, word, cover) {
    return { t: '', s: 'display: inline-block; flex: none; height: 18px; vertical-align: middle; margin-left: -' + cover + 'px; padding-left: ' + cover + 'px; border-radius: 4px; --rv-fg: ' + t.mutedFg + '; --rv-bg: ' + t.muted + '; --rv-ring: ' + t.primary + ';', rv: '1', w: word, ti: '0' };
  }
  function ticks(t, kind, o) {
    o = o || {};
    var manual = kind === 'saved', hov = o.hover;
    var bg = hov ? 'background: ' + t.muted + ';' : '';
    var tk = 'display: inline-block; flex: none; font-size: 11px; height: 18px; line-height: 18px;' + bg;
    var a = S('✓', c(t.green, tk + 'font-weight: 600; letter-spacing: ' + (manual ? '-3.5px' : '-4.5px') + ';' + (hov ? 'padding-left: 4px; margin-left: -4px; border-radius: 4px 0 0 4px;' : '')));
    var b = S('✓', c(manual ? t.primary : t.green, tk + 'font-weight: ' + (manual ? 800 : 600) + '; padding-right: ' + (o.pad != null ? o.pad : (manual ? 2.5 : 3.5)) + 'px;'));
    /* o.word (the terminal margin, the user's call 13 Dec): the pair plus its word, always, like every margin status; no reveal.
       The pair fills the margin's 16.75 px icon column, so the word starts where every other status word does. */
    if (o.word) { a.s += 'letter-spacing: ' + (manual ? '-5.5px' : '-6px') + ';'; b.s += 'padding-right: 0; width: ' + (manual ? 12.35 : 12.85) + 'px;'; return [a, b, S(manual ? 'Committed' : 'Autocommitted', c(t.green, 'font-weight: 500;'))]; }
    if (!hov) return o.still ? [a, b] : [lift(a), lift(b), reveal(t, manual ? 'Committed' : 'Autocommitted', manual ? 19 : 17.5)];
    return [a, b, S(manual ? 'Committed' : 'Autocommitted', c(t.mutedFg, 'display: inline-block; flex: none; height: 18px; line-height: 18px; font-weight: 500; padding: 0 6px 0 2px; border-radius: 0 4px 4px 0;' + bg))];
  }
  function btn(t, label, kind, extra) {
    var base = 'display: inline-flex; align-items: center; text-indent: 0; vertical-align: middle; height: 24px; box-sizing: border-box; padding: 0 10px; border-radius: 6px; font: 500 12px/1 ' + t.sans + '; white-space: nowrap; margin-left: 6px;';
    var k = {
      outline: 'border: 1px solid ' + t.border + '; color: ' + t.fg + '; background: ' + t.bg + ';',
      ghost: 'color: ' + t.fg + ';',
      primary: 'background: ' + t.primary + '; color: ' + t.onPrimary + ';',
      warning: 'background: ' + t.ochre + '; color: ' + (t.dark ? '#17191E' : '#FFFFFF') + ';',
      danger: 'background: ' + t.red + '; color: ' + (t.dark ? '#17191E' : '#FFFFFF') + ';',
      disabled: 'border: 1px solid ' + t.border + '; color: ' + J.alpha(t.mutedFg, 0.6) + ';',
      xs: 'height: 20px; padding: 0 6px; border: 1px solid ' + t.border + '; color: ' + t.fg + '; font-size: 11px;'
    }[kind || 'outline'];
    return S(label, base + k + (extra || ''));
  }
  function key(t, k) { return S(k, 'display: inline-flex; align-items: center; height: 16px; padding: 0 4px; border: 1px solid ' + t.border + '; border-radius: 4px; font: 500 11px/1 ' + t.sans + '; color: ' + t.mutedFg + '; margin: 0 4px; vertical-align: middle;'); }
  function tag(t, label, col, dashed, filled) {
    return S(label, 'display: inline-flex; align-items: center; height: 18px; padding: 0 6px; border-radius: 4px; font: 500 11px/1 ' + t.sans + '; margin-right: 8px; vertical-align: middle; ' +
      (filled ? 'background: ' + J.alpha(col, t.dark ? 0.16 : 0.12) + '; color: ' + col + ';' : 'border: 1px ' + (dashed ? 'dashed' : 'solid') + ' ' + J.alpha(col, 0.5) + '; color: ' + col + ';'));
  }

  /* ======================= AFTER: the redesign ======================= */
  var M = 132; /* the margin column (the ledger), px */
  function A(t) {
    var f = fonts(t);
    var P = t.syn;
    var muted = c(t.mutedFg);

    /* The margin's icon column: one fixed width (the ✓ and its old 6 px gap, 16.75 px), so every margin word starts on one line. */
    var TIME = t.dark ? '#8FB0D6' : '#3E6795'; /* run time's own colour: steel blue, used for nothing else */
    function ico(ch, col) { return S(ch, c(col, 'display: inline-block; width: 16.75px; text-align: left; font-weight: 600;')); }
    /* Run time has its own line, icon and colour, and never carries a status: ◷ 2 ms in steel blue. */
    function runtime(ms) { return [ico('◷', TIME), S(ms, c(TIME))]; }
    /* The margin's status lines: run time first, then a status line only when there is one to say. Success says nothing. */
    function statusLines(b) {
      var s = b.status || 'ok';
      if (s === 'ok') return [runtime(b.ms || '2 ms')];
      if (s === 'err') return [runtime(b.ms || '1 ms'), [ico('×', t.red), S('Failed', c(t.red, 'font-weight: 500;'))]];
      /* Spinner (10 px) and ring (7 px): their gap widened to fill the same column. */
      if (s === 'run') { var sp = spinner(t, TIME, { still: b.still, rot: b.rot }); sp.s += 'margin-right: 6.75px;'; return [[sp, S(b.ms || '12.4 s', c(TIME, 'font-variant-numeric: tabular-nums;'))]]; }
      if (s === 'wait') { var dt = pause(t); dt.s += 'margin-right: 8.75px;'; return [[dt, S('Waiting for you', c(t.ochre, 'font-weight: 500;'))]]; }
      if (s === 'cancel') return [[ico('⊘', t.mutedFg), S('Cancelled', c(t.mutedFg, 'font-weight: 500;'))]];
      if (s === 'notrun') return [[ico('⊘', t.mutedFg), S('Not run', c(t.mutedFg, 'font-weight: 500;'))]];
      if (s === 'refused') return [[ico('⊘', t.ochre), S('Refused', c(t.ochre, 'font-weight: 500;'))]];
      if (s === 'dry') return [runtime(b.ms || '4 ms'), [ico('↺', t.mutedFg), S('Rolled back', c(t.mutedFg, 'font-weight: 500;'))]];
      return [];
    }
    function pending(b) { return b.wait !== false && (b.wait === true || !!(b.after && [].concat(b.after).some(function (r) { return r && r.card; }))); }
    /* The Waiting for you margin line, on its own (a card's margin, an agent's input line): flagged so it is never added twice. */
    function waitLine() { var x = mline(statusLines({ status: 'wait' })[0]); x.wait = true; return x; }
    function margin(b, ctx) {
      var m = [];
      var L = function (x, extra) { m.push(line(x, 'display: flex; align-items: center; height: 18px; white-space: nowrap; overflow: hidden; ' + f.meta + (extra || ''))); };
      /* The agent's name links to its step on the Agent page (ShowStep): dotted underline, as the old step line had. */
      if (b.by === 'agent') L([mark(t, b.agent, 14), S(b.agent, c(t.fg, 'font-weight: 500;' + (b.run ? ' text-decoration: underline dotted ' + J.alpha(t.mutedFg, 0.6) + '; text-underline-offset: 3px;' : '')))]);
      else if (b.by === 'assisted') { L([S('You', c(t.fg, 'font-weight: 500;'))]); L([S('with ', muted), mark(t, b.agent, 14), S(b.agent, muted)]); }
      else if (b.by === 'jnana') L([S('Jnana', c(t.mutedFg, 'font-weight: 500;'))]);
      /* You get a badge like the agent's, so both names start at the same place. */
      else if (ctx.agents) L([youMark(t, 14), S('You', c(t.fg, 'font-weight: 500;'))]);
      /* No "c45 · step N" line: the Agent page's Activity list already shows the step. */
      if (b.dry) L([tag(t, 'Dry run', t.mutedFg, true)]);
      if (b.ran) L([tag(t, 'Ran after your OK', t.green, false, true)]);
      if (b.always) L([tag(t, 'Always allowed', t.mutedFg)]);
      if (b.where) L([S(b.where, muted)]);
      /* The clock time and the run time share a line: "15:12:31  ◷ 3 ms". The status, when there is one, goes below. */
      var sl = statusLines(b);
      /* A block with a pending card under it (approval, typed name, ask_to_run, Run anyway, an agent held by your transaction) waits for
         you: the same mark P7 shows, two still ochre bars and Waiting for you, after any status it already has. b.wait false opts out. */
      if (pending(b) && b.status !== 'wait') sl = sl.concat(statusLines({ status: 'wait' }));
      if (b.at && sl.length && sl[0][0].t === '◷') L([S(b.at, c(t.mutedFg, 'margin-right: 10px;')), S('◷', c(TIME, 'font-weight: 600; margin-right: 4px;')), sl[0][1]]), sl = sl.slice(1);
      else if (b.at) L([S(b.at, muted)]);
      sl.forEach(function (x) { L(x); if (x[1] && x[1].t === 'Waiting for you') m[m.length - 1].wait = true; });
      return m;
    }
    function queryRows(sql, opt) {
      opt = opt || {};
      var lines = sql.split('\n');
      return lines.map(function (ln, i) {
        var lead = i === 0 ? S('❯ ', c(opt.live ? t.fg : t.lineNo, opt.live ? 'font-weight: 600;' : '')) : S('  ', '');
        var spans = [lead].concat(sqlSpans(ln || ' ', P));
        /* 13 Dec (the user's call): a joined BEGIN, COMMIT or ROLLBACK says who ran it and when as a SQL comment, so the block copies as
           runnable SQL. Highlighted like any query when you or the agent ran it (typed, the bar's Commit, the agent's own); faded only
           when Jnana sent it on its own (its COMMIT after an allowed write, its automatic rollback). */
        if (opt.added && opt.added.indexOf(i) >= 0) {
          /* Jnana's own line says what it did (13 Dec, the user's call): "committed by Jnana", "rolled back by Jnana"; a dry run's BEGIN
             "dry run by Jnana". */
          var verb = /^\s*commit/i.test(ln) ? 'committed by Jnana' : /^\s*rollback/i.test(ln) ? 'rolled back by Jnana' : 'dry run by Jnana';
          var note = (opt.addedNotes && opt.addedNotes[i]) || opt.addedNote || verb;
          spans = /by Jnana\b/.test(note) ? [lead, S(ln + '  -- ' + note, c(t.lineNo))] : [lead].concat(sqlSpans(ln + '  -- ' + note, P));
        }
        /* A merged end (your COMMIT or ROLLBACK typed right after one write): your own SQL, with only its time after it. */
        else if (opt.endNote && i === lines.length - 1) spans.push(S('   ' + opt.endNote, c(t.lineNo, f.meta)));
        if (opt.caret && i === lines.length - 1) spans.push(S('', 'display: inline-block; width: 2px; height: 17px; background: ' + t.fg + '; vertical-align: -3px; margin-left: 1px;'));
        return row(spans, i === 0 && opt.right ? opt.right : [], f.q + c(t.fg));
      });
    }
    /* The result surface: rows of the client's output on theme.title_bar with a hairline. */
    function surface(rows, opt) {
      opt = opt || {};
      var tone = opt.tone;
      var bg = tone ? t.tone[tone].faint : t.surface;
      var ln = tone ? t.tone[tone].line : t.border;
      var dash = opt.dashed ? 'dashed' : 'solid';
      rows.forEach(function (r, i) {
        var first = i === 0, last = i === rows.length - 1;
        r.ls += 'background-color: ' + bg + '; border-left: 1px ' + dash + ' ' + ln + '; border-right: 1px ' + dash + ' ' + ln + '; padding-left: 12px; padding-right: 12px;' +
          (first ? 'border-top: 1px ' + dash + ' ' + ln + '; border-top-left-radius: 6px; border-top-right-radius: 6px; padding-top: 6px; margin-top: 6px;' : '') +
          (last ? 'border-bottom: 1px ' + dash + ' ' + ln + '; border-bottom-left-radius: 6px; border-bottom-right-radius: 6px; padding-bottom: 6px;' : '') +
          (opt.wide ? '-webkit-mask-image: linear-gradient(to right, #000 88%, transparent); mask-image: linear-gradient(to right, #000 88%, transparent);' : '');
      });
      return rows;
    }
    /* Rows the agent marked (annotate): the agent's blue, as a wash with a 2 px edge, like its note below the result. Not ochre: ochre means uncommitted. */
    /* As a background image: the result surface sets background-color on every row after this, which would hide a colour wash. */
    var MARKED_C = J.alpha(t.primary, t.dark ? 0.2 : 0.12);
    var MARKED = 'background-image: linear-gradient(' + MARKED_C + ', ' + MARKED_C + '); box-shadow: inset 3px 0 0 ' + t.primary + ';';
    function resultRows(r) {
      var rows = [];
      if (r.notices) r.notices.forEach(function (n) {
        var col = n[0] === 'WARNING' ? t.ochre : (n[0] === 'ERROR' ? t.red : t.mutedFg);
        rows.push(row([S(n[0] + ':', c(col, 'font-weight: 600;')), S('  ' + n[1], c(t.fg))], [], f.res));
      });
      /* One or several result sets (psql prints each with its own footer, a blank line between). */
      var sets = r.sets || (r.table ? [{ table: r.table }] : []);
      sets.forEach(function (st, si) {
        var T = table(st.table.cols, st.table.rows);
        var w = Math.round(T.chars * 7.8);
        if (si > 0) rows.push(row([S(' ', '')], [], f.res + 'height: 10px;'));
        rows.push(row(tableLine(T, t, -1, null, { headColor: t.fg }), [], f.res + 'background-image: linear-gradient(' + t.border + ',' + t.border + '); background-size: ' + w + 'px 1px; background-position: 12px bottom; background-repeat: no-repeat;'));
        T.rows.forEach(function (x, i) { rows.push(row(tableLine(T, t, i, r.plain ? null : P, { mark: r.mark, markInk: true }), [], f.res + (r.mark && r.mark.indexOf(i) >= 0 ? MARKED : ''))); });
        if (st.foot) rows.push(row([S(st.foot, muted)], [], f.meta + 'padding-top: 4px;'));
      });
      if (r.text) r.text.forEach(function (x) {
        var spans = typeof x === 'string' ? [S(x, c(t.fg))] : x.map(function (p) { if (p && p.t !== undefined) return p; return S(p[0], p[1] === 'm' ? muted : p[1] === 'b' ? c(t.fg, 'font-weight: 600;') : p[1] === 'f' ? c(t.lineNo) : p[1] === 'r' ? c(t.red, 'font-weight: 600;') : p[1] === 'n' ? c(P.num) : c(t.fg)); });
        /* 'h': a column header line; its rule is drawn as the surface's hairline, not as ─ characters. */
        var head = typeof x !== 'string' && x.length === 1 && x[0][1] === 'h';
        if (head) spans = [S(x[0][0], c(t.fg, 'font-weight: 600;'))];
        rows.push(row(spans, [], f.res + (head ? 'background-image: linear-gradient(' + t.border + ',' + t.border + '); background-size: ' + Math.round(x[0][0].length * 7.8) + 'px 1px; background-position: 12px bottom; background-repeat: no-repeat;' : '')));
      });
      var foot = [];
      if (r.foot) foot.push(S(r.foot, muted));
      var right = [];
      if (r.more) foot.push(btn(t, 'Show more · ' + r.more + ' more lines', 'xs', 'margin-left: 10px;'));
      if (r.timing) foot.push(S('   Time: ' + r.timing, muted));
      if (foot.length || right.length) rows.push(row(foot, right, f.meta + 'padding-top: 4px;'));
      if (r.wide) rows.push(row([S('', 'display: inline-block; width: 46%; height: 4px; border-radius: 2px; background: ' + J.alpha(t.mutedFg, 0.35) + '; vertical-align: middle;')], [], 'height: 8px; line-height: 8px;'));
      var box = surface(rows, { wide: r.wide, tone: r.tone, dashed: r.dashed });
      /* Copy, top right of the result, only while the pointer is over it. A split button: the copy icon copies at once in the chosen format; ▾ on its right opens the format menu.
         r.copy: 'hover' | 'copied' | 'menu'; r.copyFmt: the chosen format (default TSV). */
      if (r.copy && box.length) {
        var done = r.copy === 'copied', open = r.copy === 'menu', fmt = r.copyFmt || 'TSV';
        var seg = 'display: inline-flex; align-items: center; justify-content: center; height: 22px; box-sizing: border-box; font: 500 12px/1 ' + t.sans + ';';
        var shadow = 'box-shadow: 0 1px 2px ' + J.alpha('#000000', t.dark ? 0.4 : 0.08) + ';';
        box[0].ls += 'position: relative; overflow: visible;';
        box[0].l = box[0].l.concat([
          S(done ? '✓' : '⎘', seg + 'position: absolute; top: 5px; right: 27px; width: 26px; border: 1px solid ' + t.border + '; border-radius: 5px 0 0 5px; background: ' + t.bg + '; color: ' + (done ? t.green : t.fg) + '; font-size: ' + (done ? 12 : 15) + 'px;' + shadow),
          S('▾', seg + 'position: absolute; top: 5px; right: 6px; width: 21px; border: 1px solid ' + t.border + '; border-left: none; border-radius: 0 5px 5px 0; font-size: 10px; color: ' + (open ? t.fg : t.mutedFg) + '; background: ' + (open ? t.muted : t.bg) + ';' + shadow)
        ]);
        if (done) box[0].l.push(S('Copied as ' + fmt, 'position: absolute; top: 10px; right: 60px; color: ' + t.green + '; font: 500 11.5px/1 ' + t.sans + ';'));
        if (open) {
          /* The menu, drawn as positioned spans (the board renders text spans only). */
          var MW = 236, IH = 26, mt = 31, list = [['TSV', 'for sheets'], ['CSV', ''], ['Markdown table', ''], ['JSON', 'array of rows'], ['SQL INSERT', 'into orders'], ['Plain text', 'as shown']];
          var lines = [], y = 4;
          list.forEach(function (x) { lines.push({ y: y, name: x[0], hint: x[1], on: x[0] === fmt, hl: x[0] === fmt }); y += IH; });
          var rule1 = y + 4; y += 9;
          lines.push({ y: y, name: 'Include header row', hint: '', on: true }); y += IH;
          var rule2 = y + 4; y += 9;
          var noteY = y; y += 22;
          var abs = function (top, extra) { return 'position: absolute; z-index: 5; top: ' + (mt + top) + 'px; right: ' + 6 + 'px;' + extra; };
          var m = [S('', abs(0, 'width: ' + MW + 'px; height: ' + (y + 4) + 'px; box-sizing: border-box; border: 1px solid ' + t.border + '; border-radius: 6px; background: ' + t.bg + '; box-shadow: 0 6px 18px ' + J.alpha('#000000', t.dark ? 0.5 : 0.14) + ';'))];
          lines.forEach(function (L) {
            if (L.hl) m.push(S('', abs(L.y, 'margin-right: 4px; width: ' + (MW - 8) + 'px; height: ' + IH + 'px; border-radius: 4px; background: ' + t.muted + ';')));
            m.push(S((L.on ? '✓' : ' ') + '  ' + L.name, abs(L.y, 'margin-right: 4px; width: ' + (MW - 8) + 'px; height: ' + IH + 'px; box-sizing: border-box; padding-left: 9px; display: flex; align-items: center; color: ' + t.fg + '; font: 400 12px/1 ' + t.sans + ';')));
            if (L.hint) m.push(S(L.hint, abs(L.y, 'margin-right: 14px; height: ' + IH + 'px; display: flex; align-items: center; color: ' + t.mutedFg + '; font: 400 12px/1 ' + t.sans + ';')));
          });
          [rule1, rule2].forEach(function (ry) { m.push(S('', abs(ry, 'margin-right: 6px; width: ' + (MW - 12) + 'px; height: 1px; background: ' + t.border + ';'))); });
          m.push(S('Remembered for this tab', abs(noteY, 'margin-right: 4px; width: ' + (MW - 8) + 'px; height: 22px; box-sizing: border-box; padding-left: 27px; display: flex; align-items: center; color: ' + t.mutedFg + '; font: 400 11px/1 ' + t.sans + ';')));
          box[0].l = box[0].l.concat(m);
        }
      }
      return box;
    }
    /* A block: margin + body. b: { by, agent, run, step, at, ms, status, title, reason, sql, result, after, sel, gate } */
    function block(b, ctx) {
      ctx = ctx || {};
      var rows = [];
      if (b.title || b.reason || b.tags) {
        var l = [];
        (b.tags || []).forEach(function (x) { l.push(x); });
        if (b.title) l.push(S(b.title, c(t.fg, 'font-weight: 600;')));
        if (b.reason) l.push(S((b.title ? '   ' : '') + b.reason, c(t.mutedFg, 'font-weight: 400;')));
        var rr = b.rename ? [btn(t, 'Rename', 'ghost', 'height: 18px; color: ' + t.mutedFg + '; font-weight: 400;')] : [];
        rows.push(row(l, rr, f.title + 'white-space: nowrap; text-overflow: ellipsis;'));
      }
      if (b.sql != null) rows = rows.concat(queryRows(b.sql, { added: b.added, addedNote: b.addedNote, addedNotes: b.addedNotes, endNote: b.endNote, right: b.qright }));
      /* Past 1 s a running block adds one quiet line under the query: how to stop it. The motion stays in the margin (one spinner
         per block); the line goes the frame the statement ends. */
      if (b.running) rows.push(row([S('Still running · ' + (ctx.mac === false ? 'Ctrl+C' : '⌃C') + ' or Esc cancels', muted)], [], f.meta + 'padding-top: 4px;'));
      if (b.result) rows = rows.concat(resultRows(b.result));
      if (b.prose) b.prose.forEach(function (p) {
        var col = p[1] === 'err' ? t.red : p[1] === 'warn' ? t.ochre : p[1] === 'ok' ? t.green : p[1] === 'fg' ? t.fg : t.mutedFg;
        rows.push(row([S(p[0], c(col))].concat(p[2] || []), p[3] || [], f.prose + 'white-space: normal; padding-top: 4px;'));
      });
      if (b.after) rows = rows.concat(b.after);
      var ml = margin(b, ctx);
      if (ctx.narrow) {
        /* Under 90 columns: the margin's lines become one meta line above the block. */
        var flat = [];
        ml.forEach(function (x, i) { if (i > 0) flat.push(S('  ·  ', c(t.lineNo))); flat = flat.concat(x.x); });
        rows.unshift(row(flat, [], f.meta + 'display: flex; align-items: center; color: ' + t.mutedFg + ';'));
        ml = [];
      }
      var it = {
        s: 'display: flex; gap: 12px; padding: 10px 16px 12px; position: relative;' + (ctx.first ? '' : 'border-top: 1px solid ' + J.alpha(t.border, t.dark ? 0.9 : 1) + ';') + (b.sel ? 'background: ' + t.muted + ';' : '') + (b.dim ? 'opacity: 0.55;' : ''),
        ms: ctx.narrow ? 'display: none;' : 'flex: none; width: ' + M + 'px; padding-top: 1px; color: ' + t.mutedFg + ';',
        m: ml,
        bs: 'flex: 1; min-width: 0;',
        rows: rows
      };
      return it;
    }
    /* A note in the transcript that isn't a block (welcome lines, an agent's saved-code note). */
    function plain(marginLines, rows, opt) {
      opt = opt || {};
      return { s: 'display: flex; gap: 12px; padding: ' + (opt.pad || '10px 16px 12px') + ';' + (opt.first ? '' : 'border-top: 1px solid ' + t.border + ';'), ms: 'flex: none; width: ' + M + 'px; padding-top: 1px; color: ' + t.mutedFg + ';', m: marginLines || [], bs: 'flex: 1; min-width: 0;', rows: rows };
    }
    function mline(spans) { return line(spans, 'display: flex; align-items: center; height: 18px; white-space: nowrap; overflow: hidden; ' + f.meta); }
    function welcome(o) {
      o = o || {};
      var mac = o.mac !== false;
      var rows = [
        row([S(o.first || 'PostgreSQL 16.15 on localhost:5432 · database shop as postgres', c(t.fg))], [], f.prose),
        row([S(o.second || 'Own connection, pid 6652. SQL only: it never starts programs.', muted)], [], f.prose + 'white-space: normal;'),
        row([S(o.help || 'Type \\? for commands, \\h for SQL help, \\q to close this tab.', muted)], [], f.prose + 'white-space: normal;'),
        row([key(t, '↵'), S('runs a complete statement', muted), key(t, mac ? '⌃R' : 'Ctrl+R'), S('history', muted), key(t, mac ? '⌘↑↓' : 'Ctrl+↑↓'), S('blocks', muted), key(t, mac ? '⌘C' : 'Ctrl+C'), S('copy', muted), key(t, mac ? '⌘L' : 'Ctrl+L'), S('clear', muted)], [], f.meta + 'padding-top: 2px; margin-left: -4px;')
      ];
      if (o.extra) rows = rows.concat(o.extra);
      return plain([mline([S('Welcome', muted)])], rows, { first: true, pad: '14px 16px 12px' });
    }
    /* The live prompt: the next line after the last block. */
    function prompt(o) {
      o = o || {};
      var m = [];
      if (o.lead && Array.isArray(o.lead[0])) o.lead.forEach(function (ln) { m.push(line(ln, 'display: flex; align-items: center; height: 26px; white-space: nowrap; ' + f.meta)); });
      else if (o.lead) m.push(mline(o.lead));
      else {
        /* Two short margin lines, so nothing truncates in 132 px. */
        m.push(mline([S(o.engine || 'pg 16', c(t.mutedFg))]));
        m.push(mline([S(o.who || 'postgres@shop', c(t.mutedFg))]));
      }
      var tags = [];
      if (o.txn) tags.push(tag(t, o.txn, o.failed ? t.red : t.ochre, false, true));
      if (o.prod) tags.push(tag(t, 'prod', t.red, false, true));
      if (tags.length) m.push(line(tags, 'display: flex; align-items: center; height: 22px;'));
      var right = [];
      if (o.last) right = (o.last[0] === '×' ? [S('× ', c(t.red, 'font-weight: 600;'))] : []).concat([S('◷ ', c(TIME, 'font-weight: 600;')), S(o.last[1], c(TIME))]);
      if (o.waiting) right = [pause(t), S('Waiting for you', c(t.ochre))];
      /* While a statement runs the prompt line's end says so, ticking: the spinner and "running 12.4 s" in run time's steel blue. */
      if (o.running) right = [spinner(t, TIME, { still: o.still }), S('running ' + o.running, c(TIME, 'font-variant-numeric: tabular-nums;'))];
      /* o.right: controls at the prompt line's end (e.g. the Autocommit checkbox), after the last run's time. */
      if (o.right) right = right.concat(o.right);
      var rows;
      if (o.text) rows = queryRows(o.text, { live: true, caret: !o.nocaret });
      else rows = [row([S('❯ ', c(o.failed ? t.red : t.fg, 'font-weight: 600;')), S('', 'display: inline-block; width: 2px; height: 17px; background: ' + t.fg + '; vertical-align: -3px;'), S(o.placeholder === false ? '' : (o.placeholder || ' Type SQL, or \\? for commands'), c(t.lineNo))], [], f.q)];
      if (o.ghost) rows[rows.length - 1].l = rows[rows.length - 1].l.concat(o.ghost);
      rows[0].r = right;
      rows[0].rs += f.meta;
      if (o.below) rows = rows.concat(o.below);
      var where = (o.lead && Array.isArray(o.lead[0]) ? [].concat.apply([], o.lead) : o.lead) || [S((o.engine || 'pg 16') + ' · ' + (o.who || 'postgres@shop'), c(t.mutedFg))];
      if (o.narrow) { rows.unshift(row(where.concat(tags), [],f.meta + 'display: flex; align-items: center;')); m = []; }
      return { isPrompt: true, txn: !!o.txn, s: 'display: flex; gap: 12px; padding: 10px 16px 14px; border-top: 1px solid ' + t.border + ';', ms: o.narrow ? 'display: none;' : 'flex: none; width: ' + M + 'px; padding-top: 2px;', m: m, bs: 'flex: 1; min-width: 0;', rows: rows };
    }
    /* The status header (unchanged parts, quieter). */
    function header(o) {
      o = o || {};
      var l = [dot(o.dot || t.green, o.ring), S(o.status || 'Connected', c(o.statusColor || t.fg, 'font-weight: 500; margin-right: 12px;')), S(o.host || 'localhost:5432', c(t.mutedFg, 'margin-right: 12px;')), S(o.pid || 'pid 6652, own connection', c(t.mutedFg))];
      var r = [];
      if (o.connect) r.push(btn(t, 'Connect', 'primary'));
      if (o.txn) r.push(S(o.txn, c(o.txnColor || t.ochre)));
      /* o.allow: the allowance chips (e.g. "Your commits: always allowed"), quiet tags. */
      (o.allow || []).forEach(function (a) { r.push(tag(t, a, t.mutedFg)); });
      /* 13 Dec (the user's call): the header's Agent mode switch is gone; o.agentMode is ignored. */
      if (false && o.agentMode != null) r.push(S('Agent mode', c(t.fg)), S('', 'display: inline-block; width: 26px; height: 14px; border-radius: 7px; background: ' + (o.agentMode ? t.primary : t.muted) + '; position: relative; box-shadow: inset ' + (o.agentMode ? '12px' : '0') + ' 0 0 0 ' + (o.agentMode ? t.primary : t.muted) + '; border: 2px solid ' + (o.agentMode ? t.primary : t.muted) + '; box-sizing: border-box; background-image: radial-gradient(circle at ' + (o.agentMode ? '75%' : '25%') + ' 50%, ' + (o.agentMode ? t.onPrimary : t.fg) + ' 4px, transparent 4.5px);'));
      if (o.prod) r.push(tag(t, 'Production', t.red, false, true));
      r.push(S('⚙ Settings', c(t.fg)));
      return row(l, r, 'display: flex; align-items: center;', 'gap: 12px;', 'height: 32px; align-items: center; padding: 0 16px; background: ' + t.chrome + '; border-bottom: 1px solid ' + t.border + ';' + f.chrome);
    }
    /* The agent strip, slimmed: one line on the chrome, the agent mark the only blue. */
    function strip(o) {
      o = o || {};
      var name = o.agent || 'RaviBot';
      var l = [];
      if (o.gone) l.push(dot(t.mutedFg, true), S(name, c(t.fg, 'font-weight: 500;')), S(' · not connected. ', muted), S('Its blocks stay here; ' + name + ' takes it back if it returns.', muted));
      else l.push(mark(t, name, 16), S(name, c(t.fg, 'font-weight: 500;')), S(o.note || ' is working in this tab', c(t.fg)), S(o.sub === false ? '' : '  ·  Watch it here, and type at your prompt too.', muted));
      var r = [];
      if (o.run) {
        var waiting = o.run === 'wait';
        r.push(S('', ''));
        r.push(waiting ? pause(t) : (o.run === 'done' ? S('✓', c(t.green, 'margin-right: 6px; font-weight: 600;')) : spinner(t)));
        r.push(S(waiting ? 'Waiting for your OK · ' + (o.code || 'code run c14') : o.run === 'done' ? 'Code run ' + (o.codeId || 'c17') + ' completed' : 'Running code · ' + (o.steps || 'step 11'), c(waiting ? t.ochre : t.fg)));
      } else if (o.chip) r.push(S(o.chip, c(t.fg)));
      (o.allow || []).forEach(function (a) { r.push(tag(t, a, t.mutedFg)); });
      if (!o.gone) r.push(S(o.access || 'Read and write', muted));
      if (o.stopRun) r.push(btn(t, 'Stop code run', 'outline', 'height: 22px;'));
      if (o.stop) r.push(btn(t, 'Stop statement', 'outline', 'height: 22px;'));
      r.push(S('⋯', c(t.mutedFg, 'font-weight: 600; padding: 0 4px;')));
      return row(l, r, 'display: flex; align-items: center; text-overflow: ellipsis;', 'gap: 10px;', 'height: 32px; align-items: center; padding: 0 12px 0 16px; background: ' + t.chrome + '; border-bottom: 1px solid ' + t.border + ';' + f.chrome);
    }
    /* A card in the transcript (approval, commit bar, ask, confirm), on the popover surface. */
    function card(o) {
      var tone = o.tone || 'warning';
      var col = tone === 'danger' ? t.red : tone === 'muted' ? t.mutedFg : tone === 'agent' ? t.primary : t.ochre;
      var ln = tone === 'muted' ? t.border : J.alpha(col, 0.5);
      var dash = o.dashed ? 'dashed' : 'solid';
      var rows = [];
      var head = (o.tags || []).concat(o.head || []);
      rows.push(row(head, o.headRight || [], f.title + 'white-space: normal;', f.meta + 'padding-top: 1px;'));
      (o.fields || []).forEach(function (fl) {
        var v = fl[2] === 'mono' ? sqlSpans(fl[1], P, f.res) : (Array.isArray(fl[1]) ? fl[1] : [S(fl[1], c(t.fg))]);
        /* A hanging indent keeps wrapped values in their column. */
        rows.push(row([S(fl[0], c(t.mutedFg, f.meta + 'display: inline-block; width: 92px; text-indent: 0;'))].concat(v), [], f.prose + 'white-space: pre-wrap; padding-left: 92px; text-indent: -92px;'));
      });
      (o.lines || []).forEach(function (x) { rows.push(row(x, [], f.prose + 'white-space: normal;')); });
      rows[0].card = true;
      if (o.foot || o.buttons) { var fr = row(o.foot || [], o.buttons || [], f.meta + 'white-space: normal; align-self: center;', 'gap: 0;' + f.meta); fr.foot = true; rows.push(fr); }
      rows.forEach(function (r, i) {
        var first = i === 0, last = i === rows.length - 1;
        r.ls += 'background: transparent;';
        r.s += 'background: ' + t.popover + '; border-left: 1px ' + dash + ' ' + ln + '; border-right: 1px ' + dash + ' ' + ln + '; padding: 2px 14px;' + (o.max ? 'max-width: ' + o.max + 'px;' : 'max-width: 760px;') +
          (first ? 'border-top: 1px ' + dash + ' ' + ln + '; border-top-left-radius: 8px; border-top-right-radius: 8px; padding-top: 10px; margin-top: 8px;' : '') +
          (last ? 'border-bottom: 1px ' + dash + ' ' + ln + '; border-bottom-left-radius: 8px; border-bottom-right-radius: 8px; padding-bottom: 10px;' : '') +
          (r.foot ? 'background-image: linear-gradient(' + ln + ', ' + ln + '); background-size: calc(100% - 28px) 1px; background-position: 14px 8px; background-repeat: no-repeat; padding-top: 18px; align-items: center;' : '');
      });
      return rows;
    }
    return { f: f, P: P, block: block, plain: plain, mline: mline, welcome: welcome, prompt: prompt, header: header, strip: strip, card: card, surface: surface, queryRows: queryRows, resultRows: resultRows, statusLines: statusLines, waitLine: waitLine, pending: pending };
  }

  /* ======================= BEFORE: today's terminal ======================= */
  function B(t) {
    var f = fonts(t);
    var P = t.old;
    var muted = c(t.mutedFg);
    function brow(l, r, ls, s) { return row(l, r || [], f.old + (ls || ''), 'font: 400 11px/20px ' + t.sans + '; gap: 12px;', s); }
    function block(b, ctx) {
      ctx = ctx || {};
      var rows = [];
      var agentish = b.by === 'agent' || b.by === 'assisted';
      if (ctx.agents) {
        var h = [];
        if (b.by === 'agent') { h.push(mark(t, b.agent, 14)); h.push(S(b.agent, c(t.primary, 'text-decoration: underline; margin-right: 6px;'))); }
        else h.push(S('👤 ', 'font-size: 10px; filter: grayscale(1); opacity: 0.6;'), S('You  ', c(t.fg, 'font-weight: 600;')));
        if (b.title) h.push(S(b.title + '  ', c(t.fg, 'font-weight: 500;')));
        else if (b.reason && b.by === 'agent') h.push(S('· ' + b.reason + '  ', muted));
        if (b.run) h.push(S('code run ' + b.run + ', step ' + b.step, 'display: inline-block; padding: 0 6px; border: 1px solid ' + t.border + '; border-radius: 6px; line-height: 18px; color: ' + t.fg + ';'));
        rows.push(row(h, [], f.oldSans + 'color: ' + t.mutedFg + '; font-size: 12.5px;'));
        if (b.title && b.reason && agentish) rows.push(row([S(b.reason, muted + 'font-style: italic;')], [], f.oldSans + 'font-size: 12.5px;'));
      } else if (b.title) {
        rows.push(row([S(b.title, muted), S('  Rename', muted)], [], f.oldSans + 'font-size: 12.5px;'));
      }
      if (b.sql != null) b.sql.split('\n').forEach(function (ln, i) {
        var lead = i === 0 ? [S('⊟ ', c(t.mutedFg)), S((b.who || 'postgres@shop') + ' ', c(t.mutedFg)), S('❯ ', c(t.mutedFg, 'font-weight: 600;'))] : [S(pad('', (b.who || 'postgres@shop').length + 1) + '❯ ', c(t.lineNo))];
        rows.push(brow(lead.concat(sqlSpans(ln || ' ', P)), i === 0 ? stat(b) : []));
      });
      if (b.result) {
        var r = b.result;
        if (r.notices) r.notices.forEach(function (n) { rows.push(brow([S(n[0] + ':', c(n[0] === 'WARNING' ? t.ochre : t.primary, 'font-weight: 600;')), S('  ' + n[1], c(t.fg))])); });
        if (r.table) {
          var T = table(r.table.cols, r.table.rows);
          rows.push(brow(tableLine(T, t, -1, null, { headColor: t.fg }), [], 'border-bottom: 1px solid ' + t.lineNo + '; display: inline-block; flex: none;'));
          T.rows.forEach(function (x, i) { rows.push(brow(tableLine(T, t, i, r.plain ? null : P, { mark: r.mark }))); });
        }
        if (r.text) r.text.forEach(function (x) {
          var head = typeof x !== 'string' && x.length === 1 && x[0][1] === 'h';
          rows.push(brow(typeof x === 'string' ? [S(x, c(t.fg))] : x.map(function (p) { return S(p[0], p[1] === 'm' ? muted : p[1] === 'r' ? c(t.red) : (p[1] === 'b' || p[1] === 'h') ? c(t.fg, 'font-weight: 600;') : c(t.fg)); }), [], head ? 'border-bottom: 1px solid ' + t.lineNo + '; display: inline-block; flex: none;' : undefined));
        });
        if (r.foot) rows.push(brow([S(r.foot, c(t.fg))]));
        if (r.more) rows.push(row([btn(t, 'Show more · ' + r.more + ' more lines', 'ghost', 'margin-left: 0; font-weight: 400;')], [], ''));
      }
      if (b.prose) b.prose.forEach(function (p) { rows.push(brow([S(p[0], c(p[1] === 'err' ? t.red : p[1] === 'ok' ? t.green : p[1] === 'warn' ? t.ochre : t.mutedFg))], [], 'white-space: normal;')); });
      if (b.running) rows[rows.length - 1].r = [spinner(t, t.primary), S('running ' + (b.ms || '36.3 s'), c(t.primary)), S('Ctrl+C / Esc cancels', muted)];
      if (b.beforeAfter) rows = rows.concat(b.beforeAfter);
      var glyph = b.status === 'err' ? S('×', c(t.red, 'font-weight: 600;')) : b.status === 'run' ? spinner(t, t.primary) : b.status === 'cancel' || b.status === 'notrun' ? S('⊘', muted) : S('', 'display: inline-block; width: 8px; height: 8px; border-radius: 50%; background: ' + t.green + ';');
      return {
        s: 'display: flex; gap: 8px; padding: 0 16px;' + (b.sel ? 'background: ' + t.sel + ';' : ''),
        ms: 'flex: none; width: 14px; display: flex; justify-content: center; padding-top: ' + (ctx.agents ? '2px' : '6px') + ';',
        m: [line([glyph], 'height: 20px; display: flex; align-items: center;')],
        bs: 'flex: 1; min-width: 0;' + (agentish && ctx.agents ? 'border-left: 2px solid ' + J.alpha(t.primary, 0.45) + '; padding-left: 8px;' : (ctx.agents && b.by !== 'agent' ? 'padding-left: 10px;' : '')),
        rows: rows
      };
    }
    function stat(b) {
      if (b.status === 'run' || !b.at) return [];
      var TIME = t.dark ? '#8FB0D6' : '#3E6795'; /* run time's own colour, as in the margin */
      return (b.status === 'err' ? [S('× Failed', c(t.red))] : []).concat([S('◷ ' + (b.ms || '2 ms'), c(TIME)), S(b.at, c(t.lineNo))]);
    }
    function prompt(o) {
      o = o || {};
      var pill = function (x, col, bg) { return S(x, 'display: inline-block; padding: 0 6px; border-radius: 4px; line-height: 18px; color: ' + col + '; background: ' + bg + '; margin-right: 2px; font: 400 12px/18px ' + t.mono + ';'); };
      var l = [pill('⊟ pg 16', t.primary, t.tone.agent.tint), pill(o.who || 'postgres@shop', t.mutedFg, t.muted)];
      if (o.txn) l.push(pill(o.txn, t.ochre, t.tone.warning.tint));
      l.push(S(' ❯ ', c(t.primary, 'font-weight: 600;')));
      if (o.text) l = l.concat(sqlSpans(o.text, P)); else l.push(S('Type SQL, or \\? for commands', c(t.lineNo)));
      return { s: 'display: flex; gap: 8px; padding: 0 16px 6px;', ms: 'flex: none; width: 14px;', m: [], bs: 'flex: 1; min-width: 0;' + (o.agents ? 'border-left: 2px solid ' + J.alpha(t.primary, 0.45) + '; padding-left: 8px;' : ''), rows: [brow(l, o.last ? [S(o.last[0], c(o.last[0] === '✓' ? t.green : t.red)), S(o.last[1], muted)] : [])] };
    }
    function strip(o) {
      o = o || {};
      var name = o.agent || 'RaviBot';
      var r = [];
      if (o.run) r.push(S('● ' + (o.run === 'wait' ? 'Waiting for your OK · code run' : 'Running code · 4 steps'), 'display: inline-block; padding: 0 8px; border-radius: 6px; line-height: 20px; background: ' + (o.run === 'wait' ? t.tone.warning.tint : t.tone.agent.tint) + '; color: ' + (o.run === 'wait' ? t.ochre : t.primary) + ';'));
      r.push(S('Read and write', muted));
      if (o.stopRun) r.push(btn(t, 'Stop code run', 'outline', 'height: 22px;'));
      r.push(S('⋯', muted));
      return row([mark(t, name, 16), S(name + ' is working in this tab. Watch it here, and type at your prompt too.', c(t.fg))], r, 'display: flex; align-items: center;', 'gap: 10px;', 'height: 34px; align-items: center; padding: 0 16px; background: ' + t.tone.agent.faint + '; border-bottom: 1px solid ' + t.border + '; font: 400 13px/18px ' + t.sans + ';');
    }
    return { f: f, block: block, prompt: prompt, strip: strip, brow: brow };
  }


  /* ---------- the transaction line ---------- */
  /* One left line shows a transaction's span and its state (the user's call, 13 Dec). Colour (the user's call, 13 Dec, later): ochre
     means "this changed data", open or committed, however it was allowed (a card, Always allow, typed, Autocommit, COMMIT). Open and
     done differ by the end dots only: a hollow ring while open (the margin's ○ Uncommitted), solid once committed (the margin's ✓✓
     says saved). Red overrides when it can't commit or failed; rose (70 %) once rolled back, since nothing was written. Waiting for you
     is never the line: it is the two still bars in the margin. Thin stretches (BEGIN, reads, the COMMIT or ROLLBACK) are the span's
     colour at 55 %: the same hue, so the span reads as one, lighter so the writes inside it stand out. Weight: 3 px on writes, 1.5 px
     on everything else inside the span (BEGIN, reads, the COMMIT or ROLLBACK, a card). Ends (the user's call): a small 6 px dot where
     the span starts and where it ends, the line between them, dot, line, dot, like a timeline; an open span has no end cap and runs on into the prompt, fading out. The hairline
     between blocks is drawn under the line, so the line never breaks. */
  function txnColours(t) {
    var rose = t.dark ? '#E79BB8' : '#A1366A';
    var C = { open: [t.ochre, 1], saved: [t.ochre, 1], fail: [t.red, 1], back: [rose, 0.7] }, out = {};
    for (var k in C) out[k] = { w: C[k][1] === 1 ? C[k][0] : J.alpha(C[k][0], C[k][1]), r: J.alpha(C[k][0], C[k][1] * 0.55) };
    return out;
  }
  /* o: { col, w: 'w'|'r', start, end, open, x } on one item. */
  function txnLine(it, o) {
    var s = it.s, hair = null, under = [], bgc = null;
    var m = s.match(/border-top: 1px solid ([^;]+);/);
    if (m) { hair = m[1]; s = s.replace(m[0], '').replace(/padding: (\d+)px/, function (x, n) { return 'padding: ' + (+n + 1) + 'px'; }); }
    var bm = s.match(/background: ([^;]+);/);
    if (bm) { s = s.replace(bm[0], ''); if (/gradient\(/.test(bm[1])) under = [bm[1]]; else bgc = bm[1]; }
    /* The line's centre sits 4 px in, so the end dots (6 px) are never clipped by the window's edge. The dots are centred on the
       margin's first line (21 px down) and 16 px above the block's foot; the line runs between their centres. */
    var x0 = o.x || 0, cx = x0 + 4, W = o.w === 'w' ? 3 : 1.5, x = cx - W / 2, top = o.start ? 21 : 0, bot = o.end ? 16 : 0;
    var g = function (c) { return 'linear-gradient(' + c + ', ' + c + ')'; };
    /* An uncommitted (open) transaction's dots are hollow rings (the user's call): not settled yet. The line stops at the ring. */
    var dc = o.dotCol || o.col;
    var dot = o.hollow ? 'radial-gradient(circle, transparent 0 1.9px, ' + dc + ' 2.2px 3.1px, transparent 3.6px)' : 'radial-gradient(circle, ' + dc + ' 0 3px, transparent 3.6px)';
    var gapS = o.hollow && o.start ? 3.1 : 0, gapE = o.hollow && o.end ? 3.1 : 0;
    var imgs = [], pos = [], size = [];
    if (o.start) { imgs.push(dot); pos.push((cx - 4) + 'px ' + (top - 4) + 'px'); size.push('8px 8px'); }
    if (o.end) { imgs.push(dot); pos.push((cx - 4) + 'px calc(100% - ' + (bot + 4) + 'px)'); size.push('8px 8px'); }
    imgs.push(o.open ? 'linear-gradient(' + o.col + ' 60%, transparent)' : o.fadeIn ? 'linear-gradient(transparent, ' + o.col + ' 45%)' : g(o.col)); pos.push(x + 'px ' + (top + gapS) + 'px'); size.push(W + 'px calc(100% - ' + (top + bot + gapS + gapE) + 'px)');
    if (hair) { imgs.push(g(hair)); pos.push('0 0'); size.push('100% 1px'); }
    under.forEach(function (u) { var n = (u.match(/gradient\(/g) || []).length; imgs.push(u); for (var k = 0; k < n; k++) { pos.push('0 0'); size.push('100% 100%'); } });
    s += (bgc ? 'background-color: ' + bgc + ';' : '') + 'background-image: ' + imgs.join(', ') + '; background-position: ' + pos.join(', ') + '; background-size: ' + size.join(', ') + '; background-repeat: no-repeat;';
    it.s = s;
    return it;
  }
  /* Items tagged it.tx = { state: 'open'|'fail'|'back'|'saved', w: 'w'|'r', id, start, end, cont, x } are grouped into spans: neighbours
     with the same id (or state) are one transaction; tx.start begins a new one, tx.end closes it; anything untagged ends it. An
     open or failed span with no end runs on into the next item if that is a prompt holding the transaction (txn 1). frame() runs
     this on every frame, so a board only tags its blocks. */
  function txnPass(t, items) {
    var C = txnColours(t), i = 0;
    while (i < items.length) {
      var it = items[i];
      if (!it || !it.tx || it.tx.done) { i++; continue; }
      var key = it.tx.id || it.tx.state, grp = [it], j = i + 1;
      if (!it.tx.end) {
        while (j < items.length && items[j] && items[j].tx && !items[j].tx.done && !items[j].tx.start && (items[j].tx.id || items[j].tx.state) === key) {
          grp.push(items[j]); j++;
          if (grp[grp.length - 1].tx.end) break;
        }
      }
      var st = it.tx.state, last = grp[grp.length - 1];
      var openEnd = !last.tx.end && (st === 'open' || st === 'fail');
      var tail = openEnd && items[j] && items[j].isPrompt && items[j].txn ? items[j] : null;
      grp.forEach(function (gi, k) {
        /* tx.more: the transaction goes on in a later part (another code run): no end dot, and tx.fadeOut thins the foot. tx.cont with
           tx.fadeIn: the part that picks it up starts from the top, thinning in. tx.lit: a selected part lights its reads to the write colour. */
        var lastK = k === grp.length - 1;
        txnLine(gi, { col: C[st][(gi.tx.w === 'w' || gi.tx.lit) ? 'w' : 'r'], dotCol: C[st].w, hollow: st === 'open', w: gi.tx.w, x: gi.tx.x, start: k === 0 && !gi.tx.cont, end: lastK && !openEnd && !gi.tx.more, open: (lastK && openEnd && !tail && gi.tx.fade) || (lastK && gi.tx.more && gi.tx.fadeOut), fadeIn: k === 0 && gi.tx.cont && gi.tx.fadeIn });
        gi.tx.done = true;
      });
      if (tail) txnLine(tail, { col: C[st].r, w: 'r', open: true });
      i = tail ? j + 1 : j;
    }
    return items;
  }

  /* ---------- frames ---------- */
  /* A window. o: { w, h, cap, note, top: [rows], items: [items], ov: [{s, rows}], align: 'start'|'end', tabTitle } */
  function frame(t, o) {
    var f = fonts(t);
    /* o.tabRunning: the tab's mark turns into the spinner while one of its statements runs (as the app's terminal tabs do). */
    var tabMark = o.tabRunning ? (function () { var sp = spinner(t, t.mutedFg, { still: o.still }); sp.s += 'margin-right: 8px;'; return sp; })() : S(o.tabIcon || '›_', c(t.mutedFg, 'font: 600 11px/1 ' + t.mono + '; margin-right: 8px;'));
    var tabBar = row([tabMark, S(o.tabTitle || 'shop-dev · Terminal', c(t.fg))], [S('×', c(t.mutedFg))],
      'display: flex; align-items: center;', '', 'height: 34px; align-items: center; padding: 0 14px; background: ' + t.bg + '; border-bottom: 1px solid ' + t.border + ';' + f.chrome + 'font-size: 12.5px;');
    var top = o.noTab ? [] : [tabBar];
    return {
      cap: o.cap || '', note: o.note || '',
      wrap: 'flex: none; width: ' + (o.w || 760) + 'px; display: flex; flex-direction: column; gap: 10px;',
      capS: 'font: 600 14px/20px ' + t.sans + '; color: ' + t.fg + ';' + (o.cap ? '' : 'display: none;'),
      noteS: 'font: 400 12.5px/19px ' + t.sans + '; color: ' + t.mutedFg + '; white-space: pre-line;' + (o.note ? '' : 'display: none;'),
      box: 'position: relative; height: ' + (o.h || 600) + 'px; display: flex; flex-direction: column; overflow: hidden; border-radius: 10px; border: 1px solid ' + t.border + '; background: ' + t.bg + '; color: ' + t.fg + ';' + (o.box || ''),
      top: top.concat(o.top || []),
      /* Like a terminal: laid out from the top; when taller than the window, 'end' shows its foot (scrolled to the bottom). */
      body: 'flex: 1; min-height: 0; overflow: hidden; display: flex; flex-direction: column; justify-content: ' + (o.align === 'end' ? 'flex-end' : 'flex-start') + ';' + (o.bodyPad || ''),
      inner: 'flex: none; min-height: 100%; display: flex; flex-direction: column;',
      items: txnPass(t, o.items || []),
      ov: o.ov || []
    };
  }
  /* A page of prose and specimens (no window). */
  function sheet(t, o) {
    var fr = frame(t, o);
    fr.box = 'position: relative; height: ' + (o.h || 600) + 'px; display: flex; flex-direction: column; overflow: hidden; border-radius: 10px; border: 1px solid ' + t.border + '; background: ' + t.bg + '; color: ' + t.fg + ';';
    fr.top = o.top || [];
    return fr;
  }


  /* The code-mode icon frame (14 Dec 2026), for the phase 20 canvas: candidates, the chosen glyph at its three sizes, its hue against
     every reserved colour with contrast and a colour-vision check, and before/after of the Agent panel's run head. */
  function codeIconFrame(t, o) {
    o = o || {};
    var L = function (h) { var x = h.replace('#', ''); var v = [0, 2, 4].map(function (i) { var y = parseInt(x.substr(i, 2), 16) / 255; return y <= 0.03928 ? y / 12.92 : Math.pow((y + 0.055) / 1.055, 2.4); }); return 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]; };
    var cr = function (a, b) { var x = L(a), y = L(b); return ((Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)).toFixed(1) + ':1'; };
    var CV = { deut: [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]], prot: [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]] };
    var sim = function (hex, m) { var lin = [1, 3, 5].map(function (i) { var x = parseInt(hex.substr(i, 2), 16) / 255; return x <= 0.04045 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4); }); return '#' + m.map(function (r) { var v = Math.max(0, Math.min(1, r[0] * lin[0] + r[1] * lin[1] + r[2] * lin[2])); v = v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055; return ('0' + Math.round(v * 255).toString(16)).slice(-2); }).join(''); };
    var f = fonts(t), cc = codeCol(t), m12 = 'font: 400 12px/18px ' + t.sans + ';', lab = c(t.mutedFg, m12 + 'margin: 0 18px 0 6px;');
    var head = function (x) { return row([S(x, c(t.mutedFg, 'font: 500 11px/16px ' + t.sans + '; letter-spacing: 0.04em; text-transform: uppercase;'))], [], '', '', 'padding: 14px 0 6px;'); };
    var rows = [];
    rows.push(head('Candidates (24 px)'));
    rows.push(row([glyph('codexml', cc, 24), S('code-xml (Lucide): reads “markup”, not a run', lab), glyph('braces', cc, 24), S('braces (Lucide): code, but nothing says it ran', lab), glyph('coderun', cc, 24), S('braces + play (drawn on Lucide’s grid): code that ran as one run. Chosen', c(t.fg, m12 + 'font-weight: 600; margin-left: 6px;'))], [], 'display: flex; align-items: center; flex-wrap: wrap;', 'display: none;', ''));
    rows.push(head('Chosen, at its three sizes, beside the agent and you'));
    rows.push(row([glyph('coderun', cc, 12), S('12', lab), glyph('coderun', cc, 14), S('14', lab), glyph('coderun', cc, 16), S('16', lab), mark(t, '', 16), S('agent 16', lab), youMark(t, 16), S('you 16', lab)], [], 'display: flex; align-items: center;', 'display: none;', ''));
    rows.push(head('Hue: code cyan against the reserved colours (this theme)'));
    var sw = function (col, name) { return [S('', 'display: inline-block; flex: none; width: 14px; height: 14px; border-radius: 3px; background: ' + col + ';'), S(name, c(t.fg, m12 + 'margin: 0 14px 0 6px;'))]; };
    var res = [[cc, 'Code run ' + cc + ' · ' + cr(cc, t.bg) + ' on the page, ' + cr(cc, t.chrome) + ' on the chrome']];
    rows.push(row(sw(cc, res[0][1]), [], 'display: flex; align-items: center;', 'display: none;', ''));
    var R = [[t.ochre, 'Ochre'], [t.red, 'Red'], [t.dark ? '#8FB0D6' : '#3E6795', 'Steel blue'], [t.primary, 'Lapis'], [t.green, 'Green'], [t.dark ? '#E79BB8' : '#A1366A', 'Rose'], [t.dark ? '#C39BF0' : '#7444A6', 'Violet'], [t.dark ? '#E89AD8' : '#962C84', 'Magenta'], [t.dark ? '#C3D17A' : '#5C6B10', 'Olive']];
    rows.push(row([].concat.apply([], R.map(function (x) { return sw(x[0], x[1]); })), [], 'display: flex; align-items: center; flex-wrap: wrap;', 'display: none;', ''));
    var near = [[t.green, 'green'], [t.dark ? '#8FB0D6' : '#3E6795', 'steel blue'], [t.primary, 'lapis']];
    ['deut', 'prot'].forEach(function (k) {
      rows.push(row([S(k === 'deut' ? 'Deuteranopia' : 'Protanopia', c(t.mutedFg, m12 + 'width: 110px; flex: none;'))].concat(sw(sim(cc, CV[k]), 'code cyan')).concat([].concat.apply([], near.map(function (x) { return sw(sim(x[0], CV[k]), x[1]); }))).concat([glyph('coderun', sim(cc, CV[k]), 16), glyph('bot', sim(t.primary, CV[k]), 16)]), [], 'display: flex; align-items: center;', 'display: none;', 'padding-top: 4px;'));
    });
    rows.push(row([S('Cyan sits between green and steel blue; it parts from them by lightness and saturation, and never alone: the braces-and-play glyph says code-mode section, the bot says agent.', c(t.mutedFg, m12))], [], 'white-space: normal;', '', 'padding-top: 6px;'));
    rows.push(head('Before and after: the Agent panel’s run head'));
    var hd = function (m) { return [row([m, S('Rebuild the daily totals', c(t.fg, 'font: 600 13px/20px ' + t.sans + ';'))], [S('18:19:00', c(t.mutedFg, m12))], 'display: flex; align-items: center;', '', 'align-items: center; width: 420px; padding-top: 4px;'), row([S('Run c86', c(t.mutedFg, m12 + 'margin-right: 12px;')), S('✓', c(t.green, m12 + 'font-weight: 600; width: 16px;')), S('⊘', c(t.mutedFg, m12 + 'font-weight: 600; width: 16px;')), S('⊘', c(t.mutedFg, m12 + 'font-weight: 600; width: 16px;')), S('  Stopped · you stopped it', c(t.mutedFg, m12))], [], 'display: flex; align-items: center;', 'display: none;', 'padding: 0 0 6px 20px;')]; };
    rows.push(row([S('Before', c(t.mutedFg, m12))], [], '', '', '')); rows = rows.concat(hd(mark(t, 'RaviBot', 14)));
    rows.push(row([S('After', c(t.mutedFg, m12))], [], '', '', '')); rows = rows.concat(hd(codeMark(t, 14)));
    rows.push(row([S('Only the code-run heads in the Agent activity panel change: the icon marks a code-mode section. The actors stay two, you and the agent; every actor row keeps its mark, and the terminal is unchanged.' + (o.extra || ''), c(t.mutedFg, m12))], [], 'white-space: normal;', '', 'padding-top: 6px;'));
    return sheet(t, { w: o.w || 760, h: o.h || 640, noTab: true, cap: o.cap || 'The code-run icon', items: [{ s: 'padding: 6px 20px 16px;', ms: 'display: none;', m: [], bs: 'flex: 1; min-width: 0;', rows: rows }] });
  }
  window.TERM = { txnColours: txnColours, txnLine: txnLine, txnPass: txnPass, th: th, S: S, c: c, line: line, row: row, fonts: fonts, sqlSpans: sqlSpans, table: table, tableLine: tableLine, pad: pad, mark: mark, youMark: youMark, codeMark: codeMark, codeCol: codeCol, codeIconFrame: codeIconFrame, glyph: glyph, spinner: spinner, pause: pause, ticks: ticks, reveal: reveal, lift: lift, dot: dot, btn: btn, key: key, tag: tag, A: A, B: B, frame: frame, sheet: sheet, M: M };
})();
