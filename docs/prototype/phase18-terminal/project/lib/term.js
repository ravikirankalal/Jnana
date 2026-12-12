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
    /* Proposed syntax palette (one SQL palette for the prompt, past blocks and the editor). */
    t.syn = t.dark
      ? { kw: '#BFA5F2', fn: '#E79BB8', str: '#B5C97A', num: '#67C6CF', com: '#7A808C', op: '#9AA0AB', id: t.fg, ty: '#BFA5F2', v: '#E79BB8', qid: '#E4E2DC', kwW: 500 }
      : { kw: '#6A44B5', fn: '#A1366A', str: '#5E7A12', num: '#0F7680', com: '#7C818A', op: '#5B616C', id: t.fg, ty: '#6A44B5', v: '#A1366A', qid: '#1E222B', kwW: 500 };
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
        if (afterCast && TY[p.toLowerCase()]) st = c(P.ty);
        else if (KW[p.toUpperCase()] && !(call && !/^(IN|EXISTS|VALUES|OVER|FILTER|AS|USING|ON|AND|OR|NOT|INTO|JOIN|FROM)$/i.test(p))) st = c(P.kw, 'font-weight: ' + P.kwW + ';');
        else if (call) st = c(P.fn, P.fnW ? 'font-weight: ' + P.fnW + ';' : '');
        else st = c(P.id);
      } else st = c(P.op);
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
  function mark(t, name, size) {
    size = size || 16;
    return S(initials(name), 'flex: none; display: inline-flex; align-items: center; justify-content: center; width: ' + size + 'px; height: ' + size + 'px; box-sizing: border-box; border-radius: 4px; border: 1px solid ' + t.tone.agent.line + '; background: ' + t.chrome + '; color: ' + t.primary + '; font: 600 ' + (size * 0.53) + 'px/1 ' + t.sans + '; vertical-align: middle; margin-right: 6px;');
  }
  function spinner(t, col) {
    return S('', 'display: inline-block; width: 10px; height: 10px; box-sizing: border-box; border-radius: 50%; border: 1.5px solid ' + J.alpha(col || t.fg, 0.25) + '; border-top-color: ' + (col || t.fg) + '; vertical-align: middle; margin-right: 6px;');
  }
  function dot(col, ring) { return S('', 'display: inline-block; width: 7px; height: 7px; border-radius: 50%; box-sizing: border-box; vertical-align: middle; margin-right: 6px; ' + (ring ? 'border: 1.5px solid ' + col + ';' : 'background: ' + col + ';')); }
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

    function statusLine(b) {
      var s = b.status || 'ok';
      if (s === 'ok') return [S('✓', c(t.green, 'font-weight: 600; margin-right: 6px;')), S(b.ms || '2 ms', muted)];
      if (s === 'err') return [S('×', c(t.red, 'font-weight: 600; margin-right: 6px;')), S(b.ms || '1 ms', muted)];
      if (s === 'run') return [spinner(t), S(b.ms || '12.4 s', c(t.fg))];
      if (s === 'wait') return [dot(t.ochre, true), S('Waiting for you', c(t.ochre))];
      if (s === 'cancel') return [S('⊘', c(t.mutedFg, 'margin-right: 6px;')), S('Cancelled', muted)];
      if (s === 'notrun') return [S('⊘', c(t.mutedFg, 'margin-right: 6px;')), S('Not run', muted)];
      if (s === 'refused') return [S('⊘', c(t.ochre, 'margin-right: 6px;')), S('Refused', c(t.ochre))];
      if (s === 'dry') return [S('↺', c(t.mutedFg, 'margin-right: 6px;')), S((b.ms || '4 ms') + ' · rolled back', muted)];
      if (s === 'none') return [];
      return [];
    }
    function margin(b, ctx) {
      var m = [];
      var L = function (x, extra) { m.push(line(x, 'display: flex; align-items: center; height: 18px; white-space: nowrap; overflow: hidden; ' + f.meta + (extra || ''))); };
      if (b.by === 'agent') L([mark(t, b.agent, 14), S(b.agent, c(t.fg, 'font-weight: 500;'))]);
      else if (b.by === 'assisted') { L([S('You', c(t.fg, 'font-weight: 500;'))]); L([S('with ', muted), mark(t, b.agent, 14), S(b.agent, muted)]); }
      else if (b.by === 'jnana') L([S('Jnana', c(t.mutedFg, 'font-weight: 500;'))]);
      else if (ctx.agents) L([S('You', c(t.fg, 'font-weight: 500;'))]);
      if (b.run) L([S(b.run + ' · step ' + b.step, c(t.mutedFg, 'text-decoration: underline dotted ' + J.alpha(t.mutedFg, 0.6) + '; text-underline-offset: 3px;'))]);
      if (b.dry) L([tag(t, 'Dry run', t.mutedFg, true)]);
      if (b.ran) L([tag(t, 'Ran after your OK', t.green, false, true)]);
      if (b.always) L([tag(t, 'Always allowed', t.mutedFg)]);
      if (b.where) L([S(b.where, muted)]);
      if (b.at) L([S(b.at, muted)]);
      var st = statusLine(b);
      if (st.length) L(st);
      return m;
    }
    function queryRows(sql, opt) {
      opt = opt || {};
      var lines = sql.split('\n');
      return lines.map(function (ln, i) {
        var lead = i === 0 ? S('❯ ', c(opt.live ? t.fg : t.lineNo, opt.live ? 'font-weight: 600;' : '')) : S('  ', '');
        var spans = [lead].concat(sqlSpans(ln || ' ', P));
        if (opt.added && opt.added.indexOf(i) >= 0) spans = [lead, S(ln, c(t.lineNo)), S('   added by Jnana', c(t.lineNo, f.meta))];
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
        T.rows.forEach(function (x, i) { rows.push(row(tableLine(T, t, i, r.plain ? null : P, { mark: r.mark, markInk: true }), [], f.res + (r.mark && r.mark.indexOf(i) >= 0 ? 'background-color: ' + J.alpha(t.ochre, 0.14) + ';' : ''))); });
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
      return surface(rows, { wide: r.wide, tone: r.tone, dashed: r.dashed });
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
      if (b.sql != null) rows = rows.concat(queryRows(b.sql, { added: b.added, right: b.qright }));
      if (b.running) rows.push(row([spinner(t), S('Running ', c(t.fg)), S('· ' + (ctx.mac === false ? 'Ctrl+C' : '⌃C') + ' or Esc cancels', muted)], [], f.meta + 'padding-top: 4px;'));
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
      if (o.last) right = [S(o.last[0], c(o.last[0] === '✓' ? t.green : t.red, 'font-weight: 600;')), S(o.last[1], c(t.mutedFg))];
      if (o.waiting) right = [dot(t.ochre, true), S('Waiting for you', c(t.ochre))];
      var rows;
      if (o.text) rows = queryRows(o.text, { live: true, caret: !o.nocaret });
      else rows = [row([S('❯ ', c(o.failed ? t.red : t.fg, 'font-weight: 600;')), S('', 'display: inline-block; width: 2px; height: 17px; background: ' + t.fg + '; vertical-align: -3px;'), S(o.placeholder === false ? '' : (o.placeholder || ' Type SQL, or \\? for commands'), c(t.lineNo))], [], f.q)];
      if (o.ghost) rows[rows.length - 1].l = rows[rows.length - 1].l.concat(o.ghost);
      rows[0].r = right;
      rows[0].rs += f.meta;
      if (o.below) rows = rows.concat(o.below);
      var where = (o.lead && Array.isArray(o.lead[0]) ? [].concat.apply([], o.lead) : o.lead) || [S((o.engine || 'pg 16') + ' · ' + (o.who || 'postgres@shop'), c(t.mutedFg))];
      if (o.narrow) { rows.unshift(row(where.concat(tags), [],f.meta + 'display: flex; align-items: center;')); m = []; }
      return { s: 'display: flex; gap: 12px; padding: 10px 16px 14px; border-top: 1px solid ' + t.border + ';', ms: o.narrow ? 'display: none;' : 'flex: none; width: ' + M + 'px; padding-top: 2px;', m: m, bs: 'flex: 1; min-width: 0;', rows: rows };
    }
    /* The status header (unchanged parts, quieter). */
    function header(o) {
      o = o || {};
      var l = [dot(o.dot || t.green, o.ring), S(o.status || 'Connected', c(o.statusColor || t.fg, 'font-weight: 500; margin-right: 12px;')), S(o.host || 'localhost:5432', c(t.mutedFg, 'margin-right: 12px;')), S(o.pid || 'pid 6652, own connection', c(t.mutedFg))];
      var r = [];
      if (o.connect) r.push(btn(t, 'Connect', 'primary'));
      if (o.txn) r.push(S(o.txn, c(o.txnColor || t.ochre)));
      if (o.agentMode != null) r.push(S('Agent mode', c(t.fg)), S('', 'display: inline-block; width: 26px; height: 14px; border-radius: 7px; background: ' + (o.agentMode ? t.primary : t.muted) + '; position: relative; box-shadow: inset ' + (o.agentMode ? '12px' : '0') + ' 0 0 0 ' + (o.agentMode ? t.primary : t.muted) + '; border: 2px solid ' + (o.agentMode ? t.primary : t.muted) + '; box-sizing: border-box; background-image: radial-gradient(circle at ' + (o.agentMode ? '75%' : '25%') + ' 50%, ' + (o.agentMode ? t.onPrimary : t.fg) + ' 4px, transparent 4.5px);'));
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
        r.push(waiting ? dot(t.ochre, true) : (o.run === 'done' ? S('✓', c(t.green, 'margin-right: 6px; font-weight: 600;')) : spinner(t)));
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
    return { f: f, P: P, block: block, plain: plain, mline: mline, welcome: welcome, prompt: prompt, header: header, strip: strip, card: card, surface: surface, queryRows: queryRows, resultRows: resultRows, statusLine: statusLine };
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
      return [S(b.status === 'err' ? '×' : '✓', c(b.status === 'err' ? t.red : t.green)), S(b.ms || '2 ms', muted), S(b.at, c(t.lineNo))];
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

  /* ---------- frames ---------- */
  /* A window. o: { w, h, cap, note, top: [rows], items: [items], ov: [{s, rows}], align: 'start'|'end', tabTitle } */
  function frame(t, o) {
    var f = fonts(t);
    var tabBar = row([S(o.tabIcon || '›_', c(t.mutedFg, 'font: 600 11px/1 ' + t.mono + '; margin-right: 8px;')), S(o.tabTitle || 'shop-dev · Terminal', c(t.fg))], [S('×', c(t.mutedFg))],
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
      items: o.items || [],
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

  window.TERM = { th: th, S: S, c: c, line: line, row: row, fonts: fonts, sqlSpans: sqlSpans, table: table, tableLine: tableLine, pad: pad, mark: mark, spinner: spinner, dot: dot, btn: btn, key: key, tag: tag, A: A, B: B, frame: frame, sheet: sheet, M: M };
})();
