/* Jnana phase 21: tabs. The boards of the tab blueprint, drawn with the terminal's primitives (lib/term.js, lib/jn.js, unchanged
   copies from phase 18) plus the app's own Lucide icons (lib/icons.js). Every measure of "today" comes from the code:
   crates/ui/src/tab_line.rs (TAB_HEIGHT 32, TAB_LABEL_SIZE 0.8rem = 12 px, ACTIVE_TAB_LINE 2), gpui-component icon.rs (xsmall =
   size_3 = 0.75rem = 11.25 px at the 15 px base), workspace.rs (tab prefixes in muted_foreground, the engine mark at 0.875rem),
   gpui-component title_bar.rs (TITLE_BAR_HEIGHT 34), crates/ui/src/lib.rs (RAIL_WIDTH 40), crates/ui/src/themes/jnana.json. */
(function () {
  var X = window.TERM, J = window.JN, S = X.S, c = X.c, row = X.row, IC = window.JNICONS, MK = window.JNMARK;
  var W1 = 1504, W2 = 732, W3 = 474;
  /* Colour-vision simulation (Machado, Oliveira and Fernandes 2009, severity 1.0, in linear RGB), for the KD bar check only. */
  var CVD = { deut: [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]],
              prot: [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]] };
  function simc(hex, m) {
    if (!m || typeof hex !== 'string' || !/^#[0-9a-fA-F]{6}$/.test(hex)) return hex;
    var lin = [0, 2, 4].map(function (i) { var x = parseInt(hex.substr(1 + i, 2), 16) / 255; return x <= 0.04045 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4); });
    return '#' + m.map(function (r) { var v = Math.max(0, Math.min(1, r[0] * lin[0] + r[1] * lin[1] + r[2] * lin[2])); v = v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055; return ('0' + Math.round(v * 255).toString(16)).slice(-2); }).join('').toUpperCase();
  }
  function simTheme(t, m) { var u = {}; Object.keys(t).forEach(function (k) { u[k] = simc(t[k], m); }); u.sim = m; return u; }
  function mixc(a, b, p) { var A = [0, 2, 4].map(function (i) { return parseInt(a.substr(1 + i, 2), 16); }), B = [0, 2, 4].map(function (i) { return parseInt(b.substr(1 + i, 2), 16); }); return '#' + A.map(function (v, i) { return ('0' + Math.round(v * (1 - p) + B[i] * p).toString(16)).slice(-2); }).join('').toUpperCase(); }
  var TIME = function (t) { return simc(t.dark ? '#8FB0D6' : '#3E6795', t.sim); };
  var PG = function (t) { return simc(t.dark ? '#7FA6D6' : '#336791', t.sim); };
  /* Kind hues (the user 14 Dec: "Can we colour code the tab type icons?"). Three free arcs of the wheel, away from the state colours
     (ochre ~38°, red ~5°, green ~163°, steel blue ~212°, lapis ~225°): violet for Terminal, magenta for Query and SQL file (one family,
     two glyphs), olive for Table (the syntax colour of table names). Scratch and Result history stay ink: scratch is the permanent
     home, history an archive. Active tab: full hue; back tab: 18 % toward the bar, still >= 3:1. [dark, light] */
  var KHUE = { terminal: ['#C39BF0', '#7444A6', 'Violet'], query: ['#E89AD8', '#962C84', 'Magenta'], file: ['#E89AD8', '#962C84', 'Magenta'], table: ['#C3D17A', '#5C6B10', 'Olive'] };
  var ICOKIND = { 'square-terminal': 'terminal', 'file-code': 'query', 'file-text': 'file', 'table': 'table' };
  function khue(t, kind, on) { var h = KHUE[kind]; if (!h) return null; var col = t.dark ? h[0] : h[1]; if (!on) col = mixc(col, t.chrome, 0.18); return simc(col, t.sim); }

  /* ---------- contrast (WCAG) ---------- */
  function lum(hex) {
    var h = hex.replace('#', ''), v = [0, 2, 4].map(function (i) { var x = parseInt(h.substr(i, 2), 16) / 255; return x <= 0.03928 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4); });
    return 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
  }
  function cr(a, b) { var x = lum(a), y = lum(b); return ((Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)).toFixed(1) + ':1'; }

  /* ---------- icons ---------- */
  /* An icon: the app's Lucide path at size px, stroke 2 on the 24 grid (so 2 × size / 24 px on screen), in col. */
  function ico(name, size, col, o) {
    o = o || {};
    var fill = name === 'postgres';
    return { t: '', s: 'display: inline-block; flex: none; box-sizing: content-box; width: ' + size + 'px; height: ' + size + 'px; color: ' + col + '; vertical-align: middle;' + (o.s || ''),
      svg: true, vb: '0 0 24 24', paths: [{ d: IC[name], f: fill ? 'currentColor' : 'none', st: fill ? 'none' : 'currentColor', sw: fill ? 0 : (o.sw || 2) }] };
  }
  /* ---------- one tab ---------- */
  /* o: { v: 'old'|'new', kind, title, active, hover, focus, state, agent, env, conn, word, close, inactiveWin, w, iconOnly, drag, ghost }
     state: run | wait | open | dirty | fresh | fail | ro | connecting | down. One mark at a time; priority wait > run > open > dirty. */
  var KIND = { terminal: 'square-terminal', query: 'file-code', file: 'file-text', scratch: 'notebook-pen', table: 'table', history: 'layers', conn: 'postgres' };
  function tab(t, o) {
    var NEW = o.v !== 'old', H = NEW ? 36 : 32, ISZ = NEW ? 16 : 11.25;
    var line = o.env === 'prod' ? t.red : o.env === 'staging' ? t.ochre : (o.inactiveWin ? t.mutedFg : t.primary);
    var hoverBg = t.dark ? '#22262D' : '#E7E7E1';
    var bg = o.active ? t.bg : (o.hover || o.drag) ? hoverBg : 'transparent';
    var ground = o.active ? t.bg : (o.hover || o.drag) ? hoverBg : t.chrome;
    var ink = o.active || o.hover ? t.fg : t.mutedFg;
    var segs = [];
    var base = 'display: inline-block; flex: none; vertical-align: top; height: ' + H + 'px; box-sizing: border-box; background: ' + bg + ';';
    /* kind icon */
    var iconName = KIND[o.kind] || 'file-code', iconCol = NEW ? (o.kind === 'conn' ? PG(t) : (o.mono ? ink : (khue(t, o.kind, o.active || o.hover) || ink))) : t.mutedFg;
    if (o.kind === 'conn') iconCol = PG(t);
    if (!NEW && o.agent && o.kind === 'terminal') { iconName = 'bot'; iconCol = t.primary; }
    var padT = (H - ISZ) / 2, padL = NEW ? 12 : 8, padR = NEW ? 8 : 6;
    var icon;
    if (!NEW && o.state === 'run' && o.kind !== 'conn') {
      /* Today: the kit's xsmall Spinner takes the icon's place, in muted ink. */
      var sp = X.spinner(t, t.mutedFg); sp.s += 'margin: 0; width: 11px; height: 11px;';
      icon = { t: '', s: base + 'width: ' + (padL + ISZ + padR) + 'px; padding: ' + padT + 'px ' + padR + 'px ' + padT + 'px ' + padL + 'px; box-sizing: border-box; display: inline-flex; align-items: center;', inner: sp };
    } else {
      icon = ico(iconName, ISZ, iconCol, { s: 'padding: ' + padT + 'px ' + padR + 'px ' + padT + 'px ' + padL + 'px; background: ' + bg + '; vertical-align: top; position: relative;' + (o.state === 'down' ? 'opacity: 0.45;' : '') });
    }
    segs.push(icon);
    /* The agent (new, the icon rule): a bare bot glyph in lapis after the kind, same size and stroke; no tile, no ring. */
    if (NEW && o.agent) { icon.s = icon.s.replace('padding: ' + padT + 'px ' + padR + 'px', 'padding: ' + padT + 'px 4px'); segs.push(ico('bot', ISZ, t.primary, { s: 'padding: ' + padT + 'px ' + padR + 'px ' + padT + 'px 0; background: ' + bg + '; vertical-align: top;' })); }
    if (!o.iconOnly) {
      var tcol = o.state === 'down' ? t.mutedFg : (o.active || o.hover ? t.fg : t.mutedFg);
      var font = NEW ? 'font: ' + (o.active ? 500 : 400) + ' 13px/' + H + 'px ' + t.sans + ';' : 'font: 400 12px/' + H + 'px ' + t.sans + ';';
      segs.push(S(o.title, base + font + 'color: ' + tcol + '; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; padding-right: ' + (NEW ? 8 : 6) + 'px;' + (o.tw ? 'max-width: ' + o.tw + 'px;' : '')));
      if (o.word) segs.push(S(o.word[0], base + 'font: 500 12px/' + H + 'px ' + t.sans + '; color: ' + o.word[1] + '; padding-right: 8px;'));
    }
    /* state slot (new): 16 px, before the close */
    var st = o.state;
    if (NEW && st && st !== 'down') {
      var inner;
      if (st === 'run') { inner = X.spinner(t, TIME(t)); inner.s += 'margin: 0;'; }
      else if (st === 'connecting') { inner = X.spinner(t, t.mutedFg); inner.s += 'margin: 0;'; }
      else if (st === 'wait') { inner = X.pause(t); inner.s += 'margin: 0;'; }
      else if (st === 'open') { inner = S('', 'display: inline-block; width: 9px; height: 9px; box-sizing: border-box; border-radius: 50%; border: 1.75px solid ' + t.ochre + ';'); }
      else if (st === 'dirty') { inner = S('', 'display: inline-block; width: 8px; height: 8px; border-radius: 50%; background: ' + t.fg + ';'); }
      else if (st === 'fresh') { inner = S('', 'display: inline-block; width: 7px; height: 7px; border-radius: 50%; background: ' + t.primary + ';'); }
      else if (st === 'fail') { inner = ico('x', 12, t.red, { sw: 3 }); }
      else if (st === 'ro') { inner = ico('lock', 12, t.mutedFg, { sw: 2.25 }); }
      segs.push({ t: '', s: base + 'width: 16px; display: inline-flex; align-items: center; justify-content: center;', inner: inner });
    }
    if (!NEW && st === 'open') segs.push(S('Uncommitted', base + 'height: 16px; align-self: center; margin: 0 6px 0 0; padding: 0 5px; border-radius: 4px; font: 500 11.25px/16px ' + t.sans + '; color: ' + t.ochre + '; background: ' + J.alpha(t.ochre, 0.14) + ';'));
    if (!NEW && st === 'open') segs[segs.length - 1].pill = true;
    if (!NEW && st === 'dirty') segs.push({ t: '', s: base + 'width: 13px; display: inline-flex; align-items: center;', inner: S('', 'display: inline-block; width: 7px; height: 7px; border-radius: 50%; background: ' + t.fg + ';') });
    /* close: the active tab and a hovered one; the slot keeps its width */
    var showX = o.close !== false && (o.active || o.hover || o.close === true) && !o.iconOnly;
    /* new: 16 px like every icon in the bar (the user); the right pad gives up 2 px so the slot keeps its width */
    var xsz = NEW ? 16 : 12, xpad = NEW ? (H - xsz) / 2 : (H - xsz) / 2;
    if (o.close !== 'none' && !o.iconOnly) segs.push(ico('x', xsz, showX ? (o.hoverX ? t.fg : t.mutedFg) : 'transparent', { sw: NEW ? 2 : 2, s: 'padding: ' + xpad + 'px ' + (NEW ? 8 : 8) + 'px ' + xpad + 'px 1px; background: ' + bg + '; vertical-align: top;' }));
    else if (o.iconOnly) segs[0].s += 'padding-right: ' + padL + 'px;';
    /* active line and side hairlines; focus ring */
    var n = segs.length;
    segs.forEach(function (sg, i) {
      var sh = [];
      if (sg.pill) { sg.s += 'box-shadow: none;'; delete sg.pill; return; }
      if (o.active) sh.push('inset 0 -' + (NEW ? 2 : 2) + 'px 0 ' + line);
      if (o.prod && NEW && !o.active) sh.push('inset 0 2px 0 ' + t.red);
      if (o.focus) { sh.push('inset 0 2px 0 ' + t.primary, 'inset 0 -2px 0 ' + t.primary); if (i === 0) sh.push('inset 2px 0 0 ' + t.primary); if (i === n - 1) sh.push('inset -2px 0 0 ' + t.primary); }
      if (sh.length) sg.s += 'box-shadow: ' + sh.join(', ') + ';';
      if (o.active && NEW) { if (i === 0) sg.s += 'border-left: 1px solid ' + t.border + ';'; if (i === n - 1) sg.s += 'border-right: 1px solid ' + t.border + ';'; }
      if (o.drag) { sg.s += 'transform: translateY(-2px);'; if (i === 0) sg.s += 'border-radius: 6px 0 0 6px;'; if (i === n - 1) sg.s += 'border-radius: 0 6px 6px 0;'; sg.s += 'box-shadow: 0 6px 14px ' + J.alpha('#000000', t.dark ? 0.5 : 0.18) + ';'; }
      if (o.ghost) sg.s += 'opacity: 0.35;';
    });
    return segs;
  }
  /* A strip-level icon button: 28 px square, icon centred. */
  function ib(t, name, o) {
    o = o || {};
    var size = o.size || 16, box = o.box || 28, pad = (box - size) / 2;
    return ico(name, size, o.col || t.mutedFg, { sw: o.sw, s: 'padding: ' + pad + 'px; border-radius: 6px; align-self: center;' + (o.on ? 'background: ' + (t.dark ? '#262A32' : '#E2E2DB') + ';' : '') + (o.s || '') });
  }
  function gap(w) { return S('', 'display: inline-block; flex: none; width: ' + w + 'px;'); }
  function lights(t) {
    var d = function (col) { return S('', 'display: inline-block; flex: none; width: 12px; height: 12px; border-radius: 50%; margin-right: 8px; align-self: center; background: ' + col + ';'); };
    return [gap(14), d('#EC6A5E'), d('#F4BF4F'), d('#61C554'), gap(8)];
  }
  /* About Jnana (moved, the user 14 Dec: "move it to the left bottom corner"): the bare brand glyph (the found-row cube, not the Dock
     tile) at 24 px in a 36 px rail button (the user: "a bit bigger"), at the rail's foot. Rest: the rows in muted ink, the found part (the signature blue strip)
     always in full lapis. Hover and focus: rows in ink, the rail's hover fill; focus adds the 2 px ring. */
  function aboutMark(t, mode) {
    var on = mode === 'hover' || mode === 'focus';
    var paths = MK.map(function (p) { return { d: p[1], f: p[0] === '#2D56C8' ? t.primary : (on ? t.fg : t.mutedFg), st: 'none', sw: 0 }; });
    return { t: '', s: 'display: inline-block; flex: none; width: 24px; height: 24px; padding: 6px; border-radius: 6px;' + (on ? 'background: ' + (t.dark ? '#262A32' : '#E2E2DB') + ';' : '') + (mode === 'focus' ? 'box-shadow: inset 0 0 0 2px ' + t.primary + ';' : ''), svg: true, vb: '297 265 430 480', paths: paths };
  }
  function brand(t, size) {
    var paths = MK.map(function (p) { return { d: p[1], f: p[0] === '#2D56C8' ? t.primary : t.fg, st: 'none', sw: 0 }; });
    return { t: '', s: 'display: inline-block; flex: none; width: ' + size + 'px; height: ' + size + 'px; align-self: center;', svg: true, vb: '300 270 424 470', paths: paths };
  }

  /* ---------- strips ---------- */
  /* The title bar with the connection strip. v old: 34 px bar, 32 px tabs; new: 38 px bar, 36 px tabs. */
  function titleBar(t, v, tabs, o) {
    o = o || {};
    var NEW = v !== 'old', H = NEW ? 38 : 34, isz = NEW ? 16 : 13.125;
    var l = lights(t).concat(NEW ? [gap(4)] : [brand(t, 15), gap(6)]);
    ['panel-left', 'arrow-left', 'arrow-right'].forEach(function (n, i) { l.push(ib(t, n, { size: isz, box: NEW ? 28 : 24, col: i === 2 ? J.alpha(t.mutedFg, 0.45) : (NEW ? t.fg : t.mutedFg) })); });
    l.push(gap(8));
    tabs.forEach(function (tb) { l = l.concat(tab(t, Object.assign({ v: v, kind: 'conn' }, tb))); });
    l.push(ib(t, 'plus', { size: NEW ? 16 : 12, box: NEW ? 28 : 22, col: NEW ? t.fg : t.mutedFg, s: 'margin-left: 4px;' }));
    var r = [ib(t, 'settings-2', { size: isz, box: NEW ? 28 : 24, col: NEW ? t.fg : t.mutedFg })];
    return row(l, r, 'display: flex; align-items: flex-end; height: ' + H + 'px; overflow: hidden; white-space: nowrap;', 'padding-right: 10px; height: ' + H + 'px;',
      'gap: 0; align-items: stretch; height: ' + H + 'px; background: ' + t.chrome + '; border-bottom: 1px solid ' + t.border + ';' + (o.s || ''));
  }
  /* The documents strip under the title bar (one per connection). */
  function docStrip(t, v, tabs, o) {
    o = o || {};
    var NEW = v !== 'old', H = NEW ? 36 : 32;
    var l = [];
    if (o.fadeL) l.push(S('', 'display: inline-block; flex: none; width: 0; height: ' + H + 'px;'));
    tabs.forEach(function (tb) { l = l.concat(tab(t, Object.assign({ v: v }, tb))); });
    var r;
    if (!NEW) {
      l.push(ib(t, 'plus', { size: 12, box: 22, s: 'margin-left: 4px;' }), ib(t, 'square-terminal', { size: 12, box: 22 }));
      r = [ib(t, 'panel-right', { size: 13.125, box: 24 })];
    } else {
      l.push(ib(t, 'plus', { size: 16, box: 28, col: t.fg, s: 'margin-left: 4px;', on: o.plusOn }), ib(t, 'chevron-down', { size: 16, box: 20, col: t.mutedFg, s: 'margin-left: -6px;' }));
      r = [];
      if (o.count) r.push(S(String(o.count), 'align-self: center; font: 500 12px/20px ' + t.sans + '; color: ' + t.mutedFg + '; margin-right: -4px;'));
      if (o.compact) r.push(ib(t, 'list', { col: t.fg, on: o.listOn }), ib(t, 'ellipsis', { col: t.fg }));
      else r.push(ib(t, 'list', { col: t.fg, on: o.listOn }), ib(t, 'columns-2', { col: t.fg }), ib(t, 'external-link', { col: t.fg }), ib(t, 'ellipsis', { col: t.fg }), S('', 'display: inline-block; width: 1px; height: 18px; align-self: center; background: ' + t.border + '; margin: 0 4px;'), ib(t, 'panel-right', { col: t.fg }));
    }
    return row(l, r, 'display: flex; align-items: flex-end; height: ' + H + 'px; overflow: hidden; white-space: nowrap;' + (o.fade ? '-webkit-mask-image: linear-gradient(to right, #000 calc(100% - 40px), transparent);' : ''), 'gap: 2px; padding: 0 8px 0 6px; height: ' + H + 'px;',
      'gap: 0; align-items: stretch; height: ' + H + 'px; background: ' + t.chrome + '; border-bottom: 1px solid ' + t.border + ';');
  }
  /* Tabs alone (no strip controls), for the 1x/2x close-ups. */
  function tabsOnly(t, v, list, z) {
    var l = []; list.forEach(function (tb) { l = l.concat(tab(t, Object.assign({ v: v }, tb))); });
    var H = v === 'old' ? 32 : 36;
    return row(l, [], 'display: flex; align-items: flex-end; height: ' + H + 'px; white-space: nowrap; flex: none;', 'display: none;', 'gap: 0; height: ' + H + 'px; background: ' + t.chrome + '; border-bottom: 1px solid ' + t.border + '; zoom: ' + z + '; width: max-content;');
  }
  /* Today's two strips and the proposal's, with the same tabs (the screenshot of 14 Dec: postgres on localhost, its documents). */
  var DOCS = [
    { kind: 'scratch', title: 'postgres scratch', close: 'none' },
    { kind: 'file', title: 'scratch-delete-me.sql', state: 'dirty' },
    { kind: 'query', title: 'Query 4.sql' },
    { kind: 'table', title: 'jnana_tt' },
    { kind: 'terminal', title: 'Terminal', state: 'open' },
    { kind: 'terminal', title: 'Terminal 2', state: 'run' },
    { kind: 'terminal', title: 'Qa20Bot · Terminal 5', agent: true, active: true, state: 'wait' }
  ];
  function docs(list) { return list.map(function (d) { return Object.assign({}, d); }); }
  var CONN = [{ title: 'postgres on localhost', active: true, agent: true, state: 'open' }, { title: 'shop-prod', env: 'prod', word: ['Production', null] }];
  function conns(t, v) {
    return CONN.map(function (d) { var x = Object.assign({}, d); if (x.word) x.word = [x.word[0], t.red]; if (v === 'old' && x.state === 'open') { x.word = null; } return x; });
  }

  /* ---------- frames and sheets ---------- */
  function body(t, lines) {
    /* A quiet stand-in for the tab's content. */
    return [{ s: 'padding: 18px 20px;', ms: 'display: none;', m: [], bs: 'flex: 1;', rows: (lines || ['The tab’s content']).map(function (x) { return row([S(x, c(t.mutedFg, 'font: 400 13px/20px ' + t.sans + ';'))], [], 'white-space: normal;'); }) }];
  }
  function win(t, o) { return X.frame(t, Object.assign({ noTab: true, items: body(t, o.lines) }, o)); }
  function heading(t, text, o) {
    o = o || {};
    return { s: 'padding: ' + (o.pad || '16px 20px 6px') + ';' + (o.rule ? 'border-top: 1px solid ' + t.border + ';' : ''), ms: 'display: none;', m: [], bs: '', rows: [row([S(text, c(t.fg, 'font: 600 13px/20px ' + t.sans + ';'))], [], 'white-space: normal;')] };
  }
  function para(t, text, o) {
    o = o || {};
    return { s: 'padding: ' + (o.pad || '4px 20px 8px') + ';', ms: 'display: none;', m: [], bs: '', rows: [row([S(text, c(o.col || t.mutedFg, 'font: 400 13px/20px ' + t.sans + ';'))], [], 'white-space: pre-wrap;')] };
  }
  /* A table: cols [[header, width]], rows [[cell…]]. A cell is a string, or a list of one span (kept, sized to the column) or of an
     icon and a span (the renderer nests one level, so the icon rides inside the span, drawn first by row-reverse). */
  function table(t, cols, rows) {
    var cellS = function (w) { return 'flex: none; box-sizing: border-box; width: ' + w + 'px; padding-right: 12px; white-space: normal;'; };
    var cell = function (v, w, head) {
      if (typeof v === 'string' || typeof v === 'number') return S(String(v), cellS(w) + c(head ? t.mutedFg : t.fg, 'font: ' + (head ? 500 : 400) + ' ' + (head ? 12 : 13) + 'px/20px ' + t.sans + ';'));
      if (v.length === 1) { var one = Object.assign({}, v[0]); one.s = (one.s || '') + cellS(w) + 'display: inline-flex; align-items: center;'; return one; }
      var txt = Object.assign({}, v[1]), icon = Object.assign({}, v[0]);
      icon.s = (icon.s || '').replace(/margin-right: [\d.]+px;/, '') + 'margin-right: 0;';
      txt.s = (txt.s || '') + cellS(w) + 'display: inline-flex; flex-direction: row-reverse; justify-content: flex-end; align-items: center; gap: 8px; font: 400 13px/20px ' + t.sans + ';';
      txt.inner = icon; return txt;
    };
    var mk = function (cells, head, first) {
      var l = cells.map(function (v, i) { return cell(v, cols[i][1], head); });
      return { s: 'padding: 7px 20px;' + (first ? '' : 'border-top: 1px solid ' + t.border + ';') + (head ? 'background: ' + t.chrome + ';' : ''), ms: 'display: none;', m: [], bs: 'flex: 1; min-width: 0;',
        rows: [row(l, [], 'display: flex; align-items: center; white-space: normal; overflow: visible;', 'display: none;', 'gap: 0;')] };
    };
    return [mk(cols.map(function (x) { return x[0]; }), true, true)].concat(rows.map(function (r) { return mk(r, false, false); }));
  }

  var MAKE = {};

  /* ---------- the one bar and the connection header (the user, 14 Dec: one tab bar; the connection tabs go; a persistent
     connection header at the top of the left panel) ---------- */
  var WASH = function (t) { return t.dark ? '#21242B' : '#ECECE7'; };
  var CONNS = {
    local: { name: 'postgres on localhost', short: 'localhost', host: 'localhost:5432', env: null, tabs: 4 },
    prod: { name: 'shop-prod', short: 'shop-prod', host: 'db.shop.internal:5432', env: 'prod', tabs: 2 },
    stg: { name: 'staging-db', short: 'staging', host: 'stg.shop.internal:5432', env: 'staging', tabs: 1 }
  };
  function envWord(t, cn) { return cn.env === 'prod' ? ['Production', t.red] : cn.env === 'staging' ? ['Staging', t.ochre] : null; }
  /* A group head in the one bar: a hairline, the engine mark and the connection's short name (Production in red). Shown only
     when the bar holds tabs of more than one connection. */
  function groupHead(t, key, first) {
    var cn = CONNS[key], w = envWord(t, cn);
    var out = [];
    if (!first) out.push(S('', 'display: inline-block; flex: none; width: 1px; height: 20px; align-self: center; background: ' + t.border + '; margin: 0 6px 0 4px;'));
    out.push(ico('postgres', 13, PG(t), { s: 'align-self: center; margin: 0 5px 0 6px;' }));
    out.push(S(cn.short, 'align-self: center; flex: none; font: 500 12px/36px ' + t.sans + '; color: ' + (w && cn.env === 'prod' ? t.red : t.mutedFg) + '; margin-right: 4px;'));
    return out;
  }
  /* The one bar: 38 px, the title bar itself. items: tabs ({…tab options, c: connection key}) or { group: key }. */
  function oneBar(t, items, o) {
    o = o || {};
    /* macOS full screen: no traffic lights, so no 80 px inset (gpui-component title_bar.rs TITLE_BAR_LEFT_PADDING keeps 80 px even
       in full screen today); the sidebar toggle's 28 px button starts 8 px from the edge, so its centre (22 px) sits on the rail's centre line, with the rail icons, the engine mark and About. */
    var l = o.full ? [gap(8)] : lights(t);
    l.push(ib(t, 'panel-left', { col: t.fg, on: o.collapsed }), ib(t, 'arrow-left', { col: t.fg }), ib(t, 'arrow-right', { col: J.alpha(t.mutedFg, 0.45) }));
    if (o.chip) {
      /* Sidebar hidden (⌘B): the header folds into a chip at the bar's left, so the current connection stays in view. */
      var cn = CONNS[o.chip], w = envWord(t, cn);
      l.push(gap(6), { t: '', s: 'display: inline-flex; flex: none; align-items: center; gap: 6px; align-self: center; height: 26px; padding: 0 8px; border: 1px solid ' + t.border + '; border-radius: 6px;', inner: null });
      l.pop();
      l.push(ico('postgres', 14, PG(t), { s: 'align-self: center; margin: 0 6px 0 4px;' }), S(cn.name, 'align-self: center; font: 600 12px/20px ' + t.sans + '; color: ' + t.fg + ';'));
      if (w) l.push(S(w[0], 'align-self: center; font: 500 12px/20px ' + t.sans + '; color: ' + w[1] + '; margin-left: 6px;'));
      l.push(ico('chevron-down', 12, t.mutedFg, { s: 'align-self: center; margin: 0 8px 0 4px;' }));
    }
    l.push(gap(8));
    var multi = items.some(function (x) { return x.group; }), firstG = true;
    items.forEach(function (x) {
      if (x.group) { l = l.concat(groupHead(t, x.group, firstG)); firstG = false; return; }
      var cn = CONNS[x.c || 'local'];
      if (x.kind === 'scratch') { l = l.concat(tab(t, Object.assign({ v: 'new' }, x, { iconOnly: true, close: 'none', state: x.state }))); l.push(S('', 'display: inline-block; flex: none; width: 1px; height: 20px; align-self: center; background: ' + t.border + '; margin: 0 6px 0 2px;')); return; }
      l = l.concat(tab(t, Object.assign({ v: 'new' }, cn.env === 'prod' ? { env: 'prod' } : cn.env === 'staging' ? { env: 'staging' } : {}, x)));
    });
    l.push(ib(t, 'plus', { size: 16, box: 28, col: t.fg, s: 'margin-left: 4px;', on: o.plusOn }), ib(t, 'chevron-down', { size: 16, box: 20, col: t.mutedFg, s: 'margin-left: -6px;' }));
    if (o.hint) l.push(S(o.hint, 'align-self: center; font: 400 12px/20px ' + t.sans + '; color: ' + t.mutedFg + '; margin-left: 10px;'));
    var r = [];
    if (o.count) r.push(S(String(o.count), 'align-self: center; font: 500 12px/20px ' + t.sans + '; color: ' + t.mutedFg + '; margin-right: -4px;'));
    r.push(ib(t, 'list', { col: t.fg, on: o.listOn }));
    if (!o.compact) r.push(ib(t, 'columns-2', { col: t.fg }), ib(t, 'external-link', { col: t.fg }));
    r.push(ib(t, 'ellipsis', { col: t.fg }), S('', 'display: inline-block; width: 1px; height: 18px; align-self: center; background: ' + t.border + '; margin: 0 4px;'), ib(t, o.compact ? 'settings-2' : 'panel-right', { col: t.fg }));
    if (!o.compact) r.push(ib(t, 'settings-2', { col: t.fg }));
    return row(l, r, 'display: flex; align-items: flex-end; height: 38px; overflow: hidden; white-space: nowrap;' + (o.fade ? '-webkit-mask-image: linear-gradient(to right, #000 calc(100% - 40px), transparent);' : ''), 'gap: 2px; padding: 0 8px 0 6px; height: 38px;',
      'gap: 0; align-items: stretch; height: 38px; background: ' + t.chrome + '; border-bottom: 1px solid ' + (o.prod ? t.red : t.border) + ';' + (o.prod ? 'box-shadow: inset 0 2px 0 ' + t.red + ';' : ''));
  }

  /* The connection header: two lines at the top of the left panel, in every view. st: { s: 'ok'|'connecting'|'error'|'down'|'none',
     txn, agent, wait, idle, open (menu open) } */
  function headerRows(t, key, st, o) {
    st = st || {}; o = o || {};
    var cn = key ? CONNS[key] : null, w = cn && envWord(t, cn);
    if (w && st.narrow) w = [w[0] === 'Production' ? 'Prod' : 'Stg', w[1]];
    var L1 = [];
    if (cn) {
      L1.push(ico('postgres', 16, st.s === 'down' ? J.alpha(PG(t), 0.45) : PG(t), { s: 'margin-right: 8px;' }), S(cn.name, c(t.fg, 'font: 600 13px/20px ' + t.sans + '; overflow: hidden; text-overflow: ellipsis;')));
      if (w) L1.push(S(w[0], c(w[1], 'font: 500 12px/20px ' + t.sans + '; margin-left: 8px; flex: none;')));
    } else L1.push(ico('plug', 16, t.mutedFg, { s: 'margin-right: 8px;' }), S('No connection', c(t.mutedFg, 'font: 600 13px/20px ' + t.sans + ';')));
    var R1 = [ib(t, 'chevron-down', { size: 14, box: 22, col: t.fg, on: st.open })];

    var L2 = [], R2 = [], m = 'font: 400 12px/18px ' + t.sans + ';';
    var sep = function () { return S('·', c(t.mutedFg, m + 'margin: 0 6px;')); };
    if (!cn) L2.push(S('Pick a connection or add one', c(t.mutedFg, m)));
    else if (st.s === 'connecting') { var sp = X.spinner(t, t.mutedFg); L2.push(sp, S('Connecting to ' + cn.host + '…', c(t.mutedFg, m))); }
    else if (st.s === 'error') { L2.push(ico('x', 12, t.red, { sw: 3, s: 'margin-right: 6px;' }), S('Can’t connect: bad password', c(t.red, m))); R2.push(S('Retry', c(t.primary, 'font: 500 12px/18px ' + t.sans + ';'))); }
    else if (st.s === 'down') { L2.push(S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; box-sizing: border-box; border: 1.5px solid ' + t.mutedFg + '; margin-right: 6px;'), S('Not connected', c(t.mutedFg, m))); R2.push(S('Connect', c(t.primary, 'font: 500 12px/18px ' + t.sans + ';'))); }
    else {
      if (!st.wait && !st.txn) L2.push(S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; background: ' + t.green + '; margin-right: 6px;'));
      if (st.wait) { L2.push(X.pause(t), S(st.narrow ? 'Waiting' : 'Waiting for you', c(t.ochre, 'font: 500 12px/18px ' + t.sans + ';'))); }
      else if (st.txn) { L2.push(S('', 'display: inline-block; flex: none; width: 9px; height: 9px; box-sizing: border-box; border-radius: 50%; border: 1.75px solid ' + t.ochre + '; margin-right: 6px;'), S(st.narrow ? 'Txn open 2:14' : 'Transaction open 2:14', c(t.ochre, 'font: 500 12px/18px ' + t.sans + ';'))); }
      else L2.push(S(st.idle ? 'Connected · idle, no tabs' : (st.others || st.agent) ? 'Connected' : 'Connected · ' + cn.host, c(t.mutedFg, m + 'overflow: hidden; text-overflow: ellipsis;')));
      if (st.agent && !(st.narrow && st.others)) { var busy = st.txn || st.wait; L2.push(busy ? S('', 'display: inline-block; flex: none; width: 12px;') : sep(), ico('bot', 14, t.primary, { s: 'margin-right: 4px; flex: none;' })); if (!st.narrow) L2.push(S('Qa20Bot', c(t.primary, 'font: 600 12px/18px ' + t.sans + '; flex: none;'))); if (!busy && !st.narrow && !st.others) R2.push(S('Release', c(t.primary, 'font: 500 12px/18px ' + t.sans + ';'))); }
    }
    if (st.others && cn) { var pb = X.pause(t); R2.unshift(pb, S(st.others + (st.narrow ? ' other' : ' other needs you'), c(t.ochre, 'font: 500 12px/18px ' + t.sans + ';'))); }
    var pad = o.pad || '10px 10px 0 14px';
    return [row(L1, R1, 'display: flex; align-items: center; overflow: hidden;', '', 'align-items: center; padding: ' + pad + ';'),
      row(L2, R2, 'display: flex; align-items: center; overflow: hidden;', '', 'align-items: center; padding: 2px 12px 10px 14px; border-bottom: 1px solid ' + t.border + ';' + (o.prodEdge && cn && cn.env === 'prod' ? '' : ''))];
  }
  var TREE = [['folder', 'public', 0], ['table', 'customers', 1], ['table', 'orders', 1], ['table', 'refunds', 1], ['table', 'jnana_tt', 1], ['folder', 'audit', 0]];
  function panelRows(t, key, st, view) {
    var rows = headerRows(t, key, st);
    if (st && st.header) return rows;
    if (st && st.panel) return rows.concat(st.panel);
    var v = view || 'Database';
    rows.push(row([S(v.toUpperCase(), c(t.mutedFg, 'font: 500 11px/16px ' + t.sans + '; letter-spacing: 0.04em;'))], [], '', '', 'padding: 12px 14px 6px;'));
    if (!key) { rows.push(row([S('No connection yet. Its schemas, scripts and agents show here once you pick one.', c(t.mutedFg, 'font: 400 12px/18px ' + t.sans + ';'))], [], 'white-space: normal;', '', 'padding: 4px 14px;')); return rows; }
    if (v === 'Database') TREE.forEach(function (x) { rows.push(row([ico(x[0] === 'folder' ? 'database' : 'table', 14, t.mutedFg, { s: 'margin-right: 8px;' }), S(x[1], c(t.fg, 'font: 400 13px/26px ' + t.sans + ';'))], [], 'display: flex; align-items: center;', '', 'padding: 0 14px 0 ' + (14 + x[2] * 18) + 'px;')); });
    return rows;
  }
  /* A whole window: the one bar, the rail, the left panel with its header, the content. */
  function appWin(t, o) {
    var H = 39, railW = 44, panW = o.panW || 272, SB = o.status ? 26 : 0;
    var top = o.old ? [titleBar(t, 'old', o.oldConns || conns(t, 'old')), docStrip(t, 'old', o.oldDocs || docs(DOCS))] : [oneBar(t, o.tabs || [], o.bar)];
    if (o.old) H = 35 + 33;
    var ov = [];
    var collapsed = o.bar && o.bar.collapsed;
    var rail = { s: 'position: absolute; left: 0; top: ' + H + 'px; bottom: ' + SB + 'px; width: ' + railW + 'px; box-sizing: border-box; padding-top: 6px; background: ' + t.chrome + '; box-shadow: inset -1px 0 0 ' + t.border + ';',
      rows: [['plug', 0], ['database', 1], ['file-text', 0], ['bot', 0]].map(function (x, xi) { var on = o.railSel === undefined ? x[1] : xi === o.railSel; return row([ico(x[0], o.old ? 15 : 18, x[0] === 'bot' ? t.primary : (o.old ? t.fg : (on ? t.fg : t.mutedFg)), { s: 'padding: ' + (o.old ? 8.5 : 9) + 'px; border-radius: 6px;' + (on ? 'background: ' + (t.dark ? '#262A32' : '#E2E2DB') + ';' : '') })], [], 'display: flex; justify-content: center;', 'display: none;', 'gap: 0; justify-content: center; margin-bottom: 2px;'); }) };
    var left = railW;
    if (collapsed && !o.old) {
      /* Panel hidden (⌘B): the rail keeps the connection at its top, its engine mark with the status dot; a click opens the header
         as a popover (switch, edit, disconnect). Nothing goes into the tab bar. */
      var ck = o.conn === undefined ? 'local' : o.conn, ccn = ck && CONNS[ck];
      if (ccn) rail.rows.unshift(row([ico('postgres', 18, PG(t), { s: 'padding: 9px; position: relative;', }), S('', 'display: inline-block; flex: none; width: 7px; height: 7px; border-radius: 50%; background: ' + (ccn.env === 'prod' ? t.red : t.green) + '; box-shadow: 0 0 0 1.5px ' + t.chrome + '; margin: 26px 9px 0 -16px;')], [], 'display: flex; justify-content: center; align-items: flex-start;', 'display: none;', 'gap: 0; justify-content: center; margin-bottom: 6px; padding-bottom: 6px; border-bottom: 1px solid ' + t.border + ';'));
    }
    ov.push(rail);
    if (!o.old) ov.push({ s: 'position: absolute; left: 0; bottom: ' + (SB + 6) + 'px; width: ' + railW + 'px;', rows: [row([aboutMark(t, o.about || 'rest')], [], 'display: flex; justify-content: center;', 'display: none;', 'gap: 0; justify-content: center;')] });
    if (!collapsed) {
      var prow = o.old ? (function () { var r = panelRows(t, 'local', {}, 'Database'); return r.slice(2); })() : panelRows(t, o.conn === undefined ? 'local' : o.conn, Object.assign({}, o.st || {}, o.panel ? { panel: o.panel } : {}), o.view);
      ov.push({ s: 'position: absolute; left: ' + railW + 'px; top: ' + H + 'px; bottom: ' + SB + 'px; width: ' + panW + 'px; box-sizing: border-box; background: ' + WASH(t) + '; border-right: 1px solid ' + t.border + '; overflow: hidden;', rows: prow });
      left = railW + panW;
    } else left = railW;
    var items = [{ s: 'padding: 18px 20px 18px ' + (left + 22) + 'px;', ms: 'display: none;', m: [], bs: 'flex: 1;', rows: o.body || (o.lines || ['The front tab’s content']).map(function (x) { return row([S(x, c(t.mutedFg, 'font: 400 13px/20px ' + t.sans + ';'))], [], 'white-space: normal;'); }) }];
    if (o.status) ov.push({ s: 'position: absolute; left: 0; right: 0; bottom: 0; height: 26px; box-sizing: border-box; padding: 0 12px; background: ' + t.chrome + '; border-top: 1px solid ' + t.border + '; display: flex; align-items: center;', rows: [row(o.status.l || [], o.status.r || [], 'display: flex; align-items: center; gap: 0;', 'display: flex; align-items: center;', 'flex: 1; align-items: center; font: 400 12px/24px ' + t.sans + ';')] });
    return X.frame(t, { w: o.w || W1, h: o.h || 330, noTab: true, cap: o.cap, top: top, items: items, ov: ov.concat(o.ov || []) });
  }
  /* The same documents, now in one bar, each with its connection. */
  function oneDocs() {
    return docs(DOCS).map(function (d) { var x = Object.assign({}, d); x.c = 'local'; x.tw = 150; if (x.kind === 'scratch') x.title = 'localhost scratch'; return x; });
  }
  function dlg(t, title, body2, buttons, pos) {
    return { s: 'position: absolute; ' + pos + ' width: 420px; padding: 16px 18px 14px; background: ' + t.popover + '; border: 1px solid ' + t.border + '; border-radius: 10px; box-shadow: 0 16px 40px ' + J.alpha('#000000', t.dark ? 0.5 : 0.18) + '; z-index: 4;',
      rows: [row([S(title, c(t.fg, 'font: 600 14px/20px ' + t.sans + ';'))], [], 'white-space: normal;'), row([S(body2, c(t.mutedFg, 'font: 400 13px/20px ' + t.sans + ';'))], [], 'white-space: pre-line;', '', 'margin-top: 6px;'), row([], buttons, '', 'gap: 0;', 'justify-content: flex-end; margin-top: 14px;')] };
  }
  function menu(t, rows, o) {
    o = o || {};
    var rs = rows.map(function (m) {
      if (m === '-') return row([], [], '', '', 'height: 1px; background: ' + t.border + '; margin: 4px 0;');
      if (m.head) return row([S(m.head, c(t.mutedFg, 'font: 500 11px/24px ' + t.sans + '; letter-spacing: 0.04em; text-transform: uppercase;'))], [], '', '', 'padding: 4px 14px 0;');
      var l = [];
      if (m.icon) l.push(ico(m.icon, 16, m.col || (o.kinds !== false && khue(t, ICOKIND[m.icon], true)) || t.fg, { s: 'margin-right: 10px;' }));
      l.push(S(m.label, c(m.dim ? t.mutedFg : (!m.icon && m.col) ? m.col : t.fg, 'font: ' + (m.b ? 600 : 400) + ' 13px/30px ' + t.sans + '; overflow: hidden; text-overflow: ellipsis;')));
      if (m.word) l.push(S(m.word[0], c(m.word[1], 'font: 500 12px/30px ' + t.sans + '; margin-left: 8px;')));
      var r = m.key ? [S(m.key, c(t.mutedFg, 'font: 400 12px/30px ' + t.sans + ';'))] : (m.right || []);
      return row(l, r, 'display: flex; align-items: center;', '', 'align-items: center; height: 30px; padding: 0 10px; margin: 0 4px; border-radius: 6px;' + (m.sel ? 'background: ' + t.sel + ';' : ''));
    });
    if (o.search) rs.unshift(row([ico('search', 14, t.mutedFg, { s: 'margin-right: 8px;' }), S(o.search, c(t.mutedFg, 'font: 400 13px/20px ' + t.sans + ';'))], [], 'display: flex; align-items: center;', '', 'margin: 4px 8px 6px; padding: 6px 8px; border: 1px solid ' + t.primary + '; border-radius: 6px;'));
    if (o.title) rs.unshift(row([S(o.title, c(t.mutedFg, 'font: 500 11px/24px ' + t.sans + '; letter-spacing: 0.04em; text-transform: uppercase;'))], [], '', '', 'padding: 4px 14px 0;'));
    return { s: 'position: absolute; ' + o.pos + ' width: ' + (o.w || 280) + 'px; padding: 4px 0; background: ' + t.popover + '; border: 1px solid ' + t.border + '; border-radius: 8px; box-shadow: 0 10px 28px ' + J.alpha('#000000', t.dark ? 0.45 : 0.14) + '; z-index: 3;', rows: rs };
  }
  var ring = function (t) { return S('', 'display: inline-block; width: 9px; height: 9px; box-sizing: border-box; border-radius: 50%; border: 1.75px solid ' + t.ochre + ';'); };
  var spin = function (t) { var s = X.spinner(t, TIME(t)); s.s += 'margin: 0;'; return s; };
  var bars = function (t) { var s = X.pause(t); s.s += 'margin: 0;'; return s; };
  /* ---------- PL: the plan ---------- */
  MAKE.plan = function (t) {
    var items = [
      heading(t, 'The task', { pad: '18px 20px 6px' }),
      para(t, 'The blueprint for tabs in Jnana, redrawn on the user’s call of 14 Dec: "The dual tab bar design is not working out well … Let us maintain just one tab bar". Proposal: the connection strip goes, and so does the idea of a connection tab. One bar of document tabs (terminals, SQL files, tables, scratch, result history) sits in the title bar. The current connection moves to a persistent two-line header at the top of the left panel, above every view (Connections, Database, Scripts, Agent): its name and environment, its live status, a ▾ to switch, edit, open a terminal on it or disconnect. Agreed with the user (14 Dec): the bar shows only the current connection’s tabs; each connection keeps its own set and stays connected behind; switching (header ▾, ⌃⌘1–9, Show in Terminal) swaps the whole bar and restores that connection’s last active tab. No grouping, no mixed tabs.'),
      heading(t, 'The one bold idea: readable at a glance'),
      para(t, 'Fewer bars, bigger marks. Every tab leads with a 16 px kind icon at 1.33 px strokes (today 11.25 px at 0.94 px), in full ink on the front tab, with 13 px titles; the header names the connection at 13 px 600 beside a 16 px engine mark. State marks get their own slot instead of replacing the icon. Every icon is bare, the agent included. Restraint everywhere else: no tinted tabs, no per-connection colours; while Production is current the bar is framed by red lines (a 2 px top edge, a full-strength hairline below, the red front line) on its normal ground: no red background.'),
      heading(t, 'Colour'),
      para(t, '• Jnana’s tokens only (crates/ui/src/themes/jnana.json): the bar on title_bar (#EFEFEA · #1B1E24), the front tab on background, the left panel on sidebar (#ECECE7 · #21242B), inks foreground and muted_foreground, the border hairline.\n• Icons: muted ink on back tabs (5.4:1 light, 6.3:1 dark), full ink on the front tab (14.8:1 · 13.6:1). Today’s colours pass 3:1; size and stroke are what fail.\n• Colour keeps its meanings: lapis = agent and the front line, steel blue = running, ochre = waits on you, open transaction and Staging, red = Production and errors, green = connected. ✓✓ never appears on a tab.'),
      heading(t, 'Type'),
      para(t, '• Tab titles 13 px Inter (today 12 px), 500 on the front tab. Header: connection 13 px 600, status 12 px. • Middle ellipsis for long names, as today.'),
      heading(t, 'Layout'),
      para(t, '• Kind hues: Terminal violet, Query and SQL file magenta, Table olive; scratch and Result history in ink; the state marks keep ochre, red, steel blue, lapis and green to themselves (KD2–KD4).\n• One bar: 38 px (today 34 + 32 = 66 px of bars): the editor gains 28 px.\n• Tab: 12 px in, 16 px icon, (4 px, 16 px lapis bot when an agent owns it), 8 px, title, 16 px state slot, 16 px close in a 34 px slot. 120–260 px wide; icon-only 40 px when narrow.\n• Right end of the bar, as in the Claude app’s side pane: tab count and list, Split, Pop out, ⋯, then Table details and Settings.\n• Scratch is pinned: every connection always has it, first, icon only (40 px), no ×, set apart by a hairline; the fewest tabs a bar can show is scratch and +.\n• + : a click opens a Query tab (⌘T); its ▾ offers Terminal (⌃`), Query (⌘T), Table or view… (⌘⌥T).\n• About Jnana: the bare brand mark at the rail’s foot (24 px, rows muted at rest, the blue strip always full lapis); the title bar starts with the sidebar toggle after the traffic lights.\n• Header: 2 lines, 60 px, the full width of the left panel; ⌘B hides the panel; the rail’s top then keeps the connection’s engine mark and status dot, which opens the header as a popover.'),
      heading(t, 'Principles'),
      para(t, '1. One place for tabs, one place for the connection.\n2. Kind first: the icon names the tab before the title does.\n3. Bare glyphs only (GL board): one stroke, one optical size; meaning by colour and weight, never by a tile or ring.\n4. One mark per tab, in its own slot; the tooltip lists the rest.\n5. Switching swaps the bar, never re-points a tab: a tab keeps its connection for life, and work in flight on the others goes on and reaches you through the header, the switcher and the status bar.\n6. Nothing moves while you work: agents’ tabs never take the front while you type.'),
      heading(t, 'Checked against the brief and against generic defaults'),
      para(t, '• Brief: one bar; connection tabs gone; current connection always shown with switch, edit and status in a persistent header; left panel below unchanged; readable 16 px icons; the agent bare; before and after on every board; entry points with a clash check; both themes; the app icon.\n• Defaults avoided: no pill tabs, no coloured tab grounds, no per-connection rainbow, no close on every tab at rest, no emoji. The Claude app’s look and logo are not copied; only its structure.')
    ];
    var f = X.sheet(t, { w: W1, h: 1250, noTab: true, items: items });
    return { kicker: 'Phase 21 · plan · approved 14 Dec 2026', title: 'One bar of tabs, one header for the connection', sub: 'Approved by the user on 14 Dec 2026, with app icon direction A (ink tile) and the left panels board (PN). This canvas is the master blueprint for tabs: every later tab-bar change is drawn here first. The left panels in full (PN) follow the behaviours. Inventory (IN), before and after with anatomy (PR), kinds and the bar’s controls (KD), behaviours (BH), states (ST), entry points (EP), other icons (IC), icon consistency (GL) and the app icon (AI) follow.', frames: [f] };
  };
  /* ---------- IN: inventory and problems ---------- */
  MAKE.inventory = function (t) {
    var today = win(t, { w: W1, h: 160, cap: 'Today, from the code and the running app (14 Dec): the title bar’s connection strip and the documents strip', top: [titleBar(t, 'old', conns(t, 'old')), docStrip(t, 'old', docs(DOCS))] });
    var zoom = function (v, cap, h, z) {
      var r1 = tabsOnly(t, v, z === 2 ? docs(DOCS).slice(4, 6) : docs(DOCS).slice(3, 7), z);
      return win(t, { w: W2, h: h, cap: cap, top: [r1], lines: [] });
    };
    var m = X.sheet(t, { w: W2, h: 680, noTab: true, cap: 'Measured from the code', items: table(t, [['', 180], ['Today', 250], ['Where', 262]], [
      ['Tab height', '32 px (both strips)', 'tab_line.rs TAB_HEIGHT'],
      ['Title bar', '34 px', 'gpui-component TITLE_BAR_HEIGHT'],
      ['Kind icon', '11.25 px (xsmall = 0.75 rem)', 'workspace.rs:2349, icon.rs'],
      ['Icon stroke', '0.94 px (Lucide 2 on 24 at 11.25 px)', 'icons.rs: Lucide stroke 2'],
      ['Icon colour', 'muted_foreground, front tab too', 'workspace.rs:2349'],
      ['Icon contrast', cr(t.mutedFg, t.chrome) + ' on the strip, ' + cr(t.mutedFg, t.bg) + ' on the front tab', 'jnana.json'],
      ['Engine mark', '13.1 px (0.875 rem), engine colour', 'workspace.rs:1996'],
      ['Title', '12 px (0.8 rem), one weight', 'TAB_LABEL_SIZE'],
      ['Title ink', 'tab.foreground ' + cr(t.mutedFg, t.chrome) + ' · active ' + cr(t.fg, t.bg), 'jnana.json tab.*'],
      ['Running', 'xsmall Spinner replaces the icon', 'workspace.rs:2335'],
      ['Close', 'xsmall ghost ×, front tab and hover', 'tab_close :3933'],
      ['Strip buttons', '+ and New terminal xsmall (12 px)', 'workspace.rs:2418-2466']
    ]) });
    var p = X.sheet(t, { w: W2, h: 680, noTab: true, cap: 'Problems', items: [
      para(t, '1. Icons are 11.25 px with 0.94 px strokes: below one device pixel at 1×, so each stroke anti-aliases to about half its ink. They read as grey smudges, not kinds; the colour (5.4:1) is not the fault.', { pad: '14px 20px 6px', col: t.fg }),
      para(t, '2. The front tab’s icon stays muted: only the title and the line say which tab is in front.', { col: t.fg }),
      para(t, '3. Running replaces the icon with a spinner: the kind disappears exactly when you look for it.', { col: t.fg }),
      para(t, '4. State marks are scattered: an Uncommitted pill on the connection tab, a pin on terminals, an unsaved dot, a new-results dot, the bot replacing the terminal icon. No Waiting mark on tabs at all.', { col: t.fg }),
      para(t, '5. The documents strip scrolls with no list and no edge cue: the first tab is cut to "items" in the screenshot.', { col: t.fg }),
      para(t, '6. The agent’s file and table tabs carry no agent mark; only its terminal does (by replacing the icon).', { col: t.fg }),
      para(t, '7. No reopen-closed-tab, no reorder, no split or pop out; the tab menu is a chevron on the front query tab only.', { col: t.fg }),
      para(t, '8. Titles at 12 px sit below the body size used everywhere else (13 px).', { col: t.fg }),
      para(t, '9. Two bars to manage: the connection strip and, under it, the front connection’s documents. Changing connection swaps the whole lower strip, and the current connection’s state (Uncommitted, agent) is shown on a tab you are not looking at (the user, 14 Dec: “too complicated to manage in a daily routine”).', { col: t.fg })
    ] });
    return { kicker: 'Phase 21 · inventory', title: 'Today’s tabs, measured', sub: 'Drawn from crates/app/src/workspace.rs, conn_tabs.rs, crates/ui/src/tab_line.rs and the running app. IN2 and IN3: the same four tabs at 1× and 2×.', frames: [today, zoom('old', 'Today at 1×', 140, 1), zoom('old', 'Today at 2× (the same pixels, magnified)', 140, 2), m, p] };
  };

  /* ---------- PR: before and after, anatomy ---------- */
  var LOC = [{ kind: 'scratch', title: 'localhost scratch', close: 'none' }, { kind: 'terminal', title: 'Terminal', state: 'open' }, { kind: 'file', title: 'Query 4.sql', active: true }, { kind: 'terminal', title: 'Qa20Bot · Terminal 5', agent: true, state: 'wait' }];
  var PRODT = [{ kind: 'scratch', title: 'shop-prod scratch', close: 'none', c: 'prod' }, { kind: 'terminal', title: 'Terminal', c: 'prod', active: true }, { kind: 'table', title: 'orders', c: 'prod', state: 'ro' }];
  function cp(list, extra) { return list.map(function (x) { return Object.assign({}, x, extra || {}); }); }
  var sbSeg = function (t, parts) { return parts; };
  function statusOthers(t) {
    var pb = X.pause(t);
    return { l: [S('PostgreSQL 16.16 · shop-prod · public', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))], r: [pb, S('postgres on localhost: Qa20Bot waits for you', c(t.ochre, 'font: 500 12px/24px ' + t.sans + ';'))] };
  }
  MAKE.proposal = function (t) {
    var before = appWin(t, { old: true, h: 360, cap: 'Before: two bars (connections, then that connection’s documents) above a left panel with no connection in it' });
    var after = appWin(t, { h: 360, cap: 'After (agreed): one bar holding the current connection’s tabs only; the connection lives in the header at the top of the left panel; About Jnana moves to the rail’s foot (bottom left), and the title bar starts with the sidebar toggle', tabs: oneDocs(), bar: { count: 7 }, st: { agent: true, wait: true } });
    var after2 = appWin(t, { h: 360, cap: 'After, switched to shop-prod: the bar now holds shop-prod’s own tabs (its last active tab in front), edged in red while Production is current (2 px red top edge, red hairline below, red front line; the bar’s ground stays the normal title-bar colour); localhost keeps running behind and the header says it needs you', tabs: PRODT, bar: { count: 3, prod: true }, conn: 'prod', st: { others: 1 }, status: statusOthers(t) });
    var hz = function (key, st) { var rs = headerRows(t, key, st); return { s: 'padding: 16px 20px 6px;', ms: 'display: none;', m: [], bs: 'width: 272px; zoom: 2; background: ' + WASH(t) + '; border: 1px solid ' + t.border + '; border-radius: 4px;', rows: rs }; };
    var anatH = X.sheet(t, { w: W1, h: 560, noTab: true, cap: 'The header at 2×: line 1 who (engine mark 16 px, name 13 px 600, environment word, ▾); line 2 how (status, or the open transaction or Waiting, then the agent holding it, or another connection that needs you; Release shows when there is room, and is always in the ▾)', items: [hz('local', { txn: true, agent: true }), hz('prod', { others: 1 }),
      para(t, 'It is the left panel’s first block, above the view’s own title, 60 px tall and always there: in Connections, Database, Scripts and Agent alike, and every view below it shows this connection. The ▾ (or a click on line 1, or ⌘⇧O) opens the switcher (BH1). “1 other needs you” with the two ochre bars appears on line 2 when a connection that is not current needs you; a click switches there and brings the waiting tab to the front.', { col: t.fg })] });
    var one = row(tab(t, { v: 'new', kind: 'scratch', title: 'scratch', iconOnly: true, close: 'none' }).concat([S('', 'display: inline-block; flex: none; width: 1px; height: 20px; align-self: center; background: ' + t.border + '; margin: 0 6px 0 2px;')]).concat(tab(t, { v: 'new', kind: 'terminal', title: 'Qa20Bot · Terminal 5', agent: true, active: true, state: 'wait' })), [], 'display: flex; height: 36px;', '', 'gap: 0; zoom: 3; background: ' + t.chrome + '; width: max-content;');
    var pb = oneBar(t, PRODT, { prod: true, compact: true }); pb.s += 'zoom: 1.5; width: 966px;';
    var anat = X.sheet(t, { w: W1, h: 560, noTab: true, cap: 'The pinned scratch and a tab at 3×, and the bar while Production is current at 1.5×', items: [{ s: 'padding: 24px 20px 8px;', ms: 'display: none;', m: [], bs: '', rows: [one] },
      para(t, 'Scratch, pinned: the 16 px notebook icon alone in a 40 px tab, no ×, then a hairline; it can’t be closed, moved or renamed, and is always first. Then a tab: 12 px in · 16 px kind icon (Lucide, stroke 2 = 1.33 px) · 4 px · 16 px bot in lapis when an agent owns the tab (bare, same stroke) · 8 px · title 13 px, 500 in front · 16 px state slot (here the two ochre Waiting bars) · 16 px close in a 34 px slot · 36 px tall · 2 px front line (lapis; red on Production, ochre on Staging). No per-tab connection cue: every tab in the bar belongs to the header’s connection.', { col: t.fg }),
      { s: 'padding: 16px 20px 8px; overflow: hidden;', ms: 'display: none;', m: [], bs: '', rows: [pb] },
      para(t, 'Production stays unmistakable without a mark on every tab and without tinting the bar (the user, 14 Dec: no red background): red lines only. A 2 px red top edge across the whole bar, the hairline below the bar in full-strength red (it was 50 % while the wash carried the signal; with the wash gone it goes to 100 %), the red front line on the active tab, and Production in red on the header. Three red lines framing the tabs read at a glance in both themes (red on the bar: ' + cr(t.red, t.chrome) + '). Staging: the ochre front line and word only.', { col: t.fg })] });
    var states = function () {
      var r = function (label, o) { return [heading(t, label, { pad: '12px 20px 4px' }), { s: 'padding: 2px 20px 10px;', ms: 'display: none;', m: [], bs: '', rows: [row(tab(t, Object.assign({ v: 'new', kind: 'query', title: 'Late refunds.sql' }, o)), [], 'display: flex; height: 36px;', '', 'gap: 0; background: ' + t.chrome + '; width: max-content;')] }]; };
      return X.sheet(t, { w: W2, h: 700, noTab: true, cap: 'Rest, hover, front, focus, Production front, window not key', items: [].concat(
        r('Rest: muted icon and title, no close', {}), r('Hover: ink, a quiet fill, the close appears', { hover: true }), r('Front: ground colour, ink, 500, lapis line', { active: true }),
        r('Keyboard focus: a 2 px lapis ring inside the tab', { focus: true, hover: true }), r('Front on Production: the red line', { active: true, env: 'prod' }), r('Front, window not key: the line turns muted', { active: true, inactiveWin: true })) });
    };
    var con = X.sheet(t, { w: W2, h: 700, noTab: true, cap: 'Contrast and the height (this theme)', items: table(t, [['', 210], ['Today', 220], ['Proposed', 262]], [
      ['Icon size · stroke', '11.25 px · 0.94 px', '16 px · 1.33 px'],
      ['Back-tab icon', cr(t.mutedFg, t.chrome) + ' (muted)', cr(t.mutedFg, t.chrome) + ' (muted, now legible)'],
      ['Front-tab icon', cr(t.mutedFg, t.bg) + ' (muted)', cr(t.fg, t.bg) + ' (ink)'],
      ['Header name', '—', cr(t.fg, WASH(t)) + ', 13 px 600'],
      ['Header status', '—', cr(t.mutedFg, WASH(t)) + ', 12 px'],
      ['Title', '12 px', '13 px, 500 in front'],
      ['Running', 'spinner replaces the icon', 'icon stays; steel-blue spinner in the slot'],
      ['Bars', '34 + 32 = 66 px', '38 px (−28 px)'],
      ['Left panel', 'views only', '+ 60 px header (the panel scrolls below it)'],
      ['Tab width', '128–300 px (8–20 rem)', '120–260 px; icon-only 40 px when narrow']
    ]) });
    return { kicker: 'Phase 21 · before and after', title: 'Two bars become one; the connection moves to the left panel', sub: 'Agreed with the user (14 Dec): one bar showing only the current connection’s tabs; switching the connection swaps the whole bar. Each connection keeps its own tabs and stays connected behind.', frames: [before, after, after2, anatH, anat, states(), con] };
  };

  /* ---------- KD: kinds, the + menu, the bar's right end ---------- */
  MAKE.kinds = function (t) {
    var kinds = [['scratch', 'Scratch (pinned)', 'Icon only, first, set apart by a hairline, no ×; one per connection, always there; its name in the tooltip', 'notebook-pen'], ['query', 'Query (untitled)', 'Its statement’s name, else “Query 4”', 'file-code'], ['file', 'SQL file', 'The file name, “Query 4.sql”', 'file-text'], ['table', 'Table', 'The table name; schema in the tooltip', 'table'], ['terminal', 'Terminal', '“Terminal 2”; an agent’s “Qa20Bot · Terminal 5”', 'square-terminal'], ['history', 'Result history', '“Results · late refunds”', 'layers']];
    var krows = kinds.map(function (k) { return [[ico(k[3], 11.25, t.mutedFg, { s: 'margin-right: 8px;' }), S('11.25', c(t.mutedFg, 'font: 400 12px/20px ' + t.sans + ';'))], [ico(k[3], 16, khue(t, k[0], true) || t.fg, { s: 'margin-right: 8px;' }), S('16', c(t.mutedFg, 'font: 400 12px/20px ' + t.sans + ';'))], k[1], k[2]]; });
    var kt = X.sheet(t, { w: W1, h: 300, noTab: true, cap: 'Six kinds, one icon each (the app’s own Lucide set): before (11.25 px, muted) and after (16 px, in the kind’s hue)', items: table(t, [['Before', 160], ['After', 160], ['Kind', 260], ['Title', 884]], krows) });
    var kc = function () {
      var B = t.bg, CH = t.chrome;
      var rowsK = ['scratch', 'terminal', 'query', 'file', 'table', 'history'].map(function (k) {
        var nm = KIND[k], h = KHUE[k], a = khue(t, k, true) || t.fg, b = khue(t, k, false) || t.mutedFg;
        var title = { scratch: 'Scratch', terminal: 'Terminal', query: 'Query', file: 'SQL file', table: 'Table or view', history: 'Result history' }[k];
        return [[ico(nm, 16, a), S(title, c(t.fg))], [ico(nm, 16, b), S('back tab', c(t.mutedFg))], h ? h[2] + ' ' + a + ' / ' + b : (k === 'scratch' ? 'Ink: permanent, pinned, needs no colour to be found' : 'Ink: an archive, quieter than live work'), cr(a, B) + ' on the tab · ' + cr(b, CH) + ' on the bar'];
      });
      var sw = function (col) { return S('', 'display: inline-block; flex: none; width: 14px; height: 14px; border-radius: 3px; background: ' + col + ';'); };
      var rowsS = [['Ochre', t.ochre, 'Wrote · uncommitted ○ · waiting bars'], ['Red', t.red, 'Errors · Production lines'], ['Steel blue', TIME(t), 'Running (spinner, run time)'], ['Lapis', t.primary, 'The agent · the brand · the active line'], ['Green', t.green, 'Committed'], ['Code cyan', X.codeCol(t), 'Code mode: the braces-and-play mark on a code run’s head in the Agent panel']].map(function (x) { return [[sw(x[1]), S(x[0], c(t.fg))], '—', 'State, reserved: ' + x[2], x[1] + ' (' + cr(x[1], CH) + ' on the bar)']; });
      var sh = X.sheet(t, { w: W1, h: 460, noTab: true, cap: 'Kind hues against the reserved state colours (this theme). Kind hues come from three free arcs: violet, magenta, olive; none sits near ochre, red, steel blue, lapis or green', items: table(t, [['Kind / state', 260], ['Back tab', 170], ['Hue (active / back)', 520], ['Contrast (≥ 3:1)', 514]], rowsK.concat(rowsS)) });
      var lab = function (x) { return row([S(x, c(t.mutedFg, 'font: 500 12px/20px ' + t.sans + ';'))], [], '', 'display: none;', 'padding: 12px 0 4px 2px;'); };
      var bar = function (tt, items, o) { return oneBar(tt, items, o || { count: 5 }); };
      var DOC = oneDocs();
      var cv = X.sheet(t, { w: W1, h: 250, noTab: true, cap: 'Not colour alone: each kind keeps its own glyph. The same bar as seen with full colour vision, simulated deuteranopia and protanopia (Machado 2009, severity 1): the glyphs still tell the kinds apart. Magenta and olive stay apart by lightness; violet drifts toward the agent’s lapis, so the terminal glyph and the bot’s own shape carry it', top: [lab('Full colour'), bar(t, DOC), lab('Deuteranopia (simulated)'), bar(simTheme(t, CVD.deut), DOC), lab('Protanopia (simulated)'), bar(simTheme(t, CVD.prot), DOC)], items: [] });
      var busy = [{ kind: 'scratch', title: 'localhost scratch', iconOnly: true }, { kind: 'terminal', title: 'Terminal', state: 'open' }, { kind: 'query', title: 'Late refunds', state: 'run' }, { kind: 'terminal', title: 'Qa20Bot · Terminal 5', agent: true, state: 'wait', active: true }, { kind: 'file', title: 'Query 4.sql', state: 'dirty' }, { kind: 'table', title: 'refunds', state: 'fail' }, { kind: 'query', title: 'Orders by day', state: 'run', agent: true }];
      var bz = X.sheet(t, { w: W1, h: 130, noTab: true, cap: 'State marks win: in a busy bar the kind icons keep their hue at the tab’s left, quiet and fixed; the marks (○ ochre, spinner steel blue, Waiting bars, lapis bot, ✕ red) sit in their own slot by the title and are the only thing that moves or changes', top: [lab('Busy: open transaction, two runs, an agent waiting, unsaved, a failure'), bar(t, busy, { count: 7 })], items: [] });
      return [sh, cv, bz];
    };
    var plusMenu = menu(t, [
      { icon: 'square-terminal', label: 'Terminal', key: '⌃`' }, { icon: 'file-code', label: 'Query', key: '⌘T' }, { icon: 'table', label: 'Table or view…', key: '⌘⌥T' }], { pos: 'left: 560px; top: 40px;', w: 320, title: 'New tab on postgres on localhost' });
    var f1 = appWin(t, { h: 400, cap: 'The + : a plain click opens a Query tab at once (the default, = ⌘T as today); its ▾ (or a long press) offers the three kinds: Terminal, Query, Table or view… (a picker of tables and views, then a grid tab)', tabs: oneDocs().slice(0, 5), bar: { count: 5, plusOn: true }, ov: [plusMenu] });
    var listMenu = menu(t, [
      { icon: 'notebook-pen', label: 'localhost scratch' }, { icon: 'square-terminal', label: 'Terminal', right: [ring(t)] }, { icon: 'file-code', label: 'Query 4.sql' }, { icon: 'square-terminal', label: 'Qa20Bot · Terminal 5', sel: true, right: [bars(t)] }, '-',
      { head: 'Recently closed' }, { icon: 'file-code', label: 'Refunds by reason', key: '⌘⇧T', dim: true }], { pos: 'right: 120px; top: 40px;', w: 300, search: 'Find a tab on postgres on localhost' });
    var f2 = appWin(t, { h: 440, cap: 'The bar’s right end: tab count and list (this connection’s tabs, with marks), Split, Pop out, ⋯, Table details, Settings', tabs: cp(LOC), bar: { count: 4, listOn: true }, st: { txn: true, agent: true }, ov: [listMenu] });
    var paneMenu = menu(t, [
      { label: 'Rename tab…', key: 'F2' }, { label: 'Duplicate tab' }, { label: 'Copy SQL' }, '-',
      { icon: 'columns-2', label: 'Split right', key: '⌘⌥\\' }, { icon: 'external-link', label: 'Pop out into a window' }, '-',
      { label: 'Close other tabs' }, { label: 'Close tabs to the right' }, { label: 'Close tab', key: '⌘W' }], { pos: 'right: 56px; top: 40px;', w: 300 });
    var f3 = appWin(t, { w: W2, h: 470, cap: '⋯ and the tab’s context menu: one list for every kind. “Move to connection” goes: a tab keeps its connection', tabs: cp(LOC).slice(2), bar: { count: 2, compact: true, collapsed: true }, ov: [paneMenu] });
    var ctl = X.sheet(t, { w: W2, h: 470, noTab: true, cap: 'The controls, before and after', items: table(t, [['Control', 170], ['Before', 210], ['After', 312]], [
      [[ico('plus', 16, t.fg, { s: 'margin-right: 6px;' }), S('New', c(t.fg))], '+ New query (12 px); title bar + New connection', 'Click: new Query (⌘T). ▾: Terminal ⌃`, Query ⌘T, Table or view… ⌘⌥T'],
      [[ico('square-terminal', 16, t.fg, { s: 'margin-right: 6px;' }), S('Terminal', c(t.fg))], 'Its own button', 'In the + menu and the header ▾ (⌃` unchanged)'],
      [[ico('list', 16, t.fg, { s: 'margin-right: 6px;' }), S('List', c(t.fg))], 'none', 'This connection’s tabs, with marks'],
      [[ico('columns-2', 16, t.fg, { s: 'margin-right: 6px;' }), S('Split', c(t.fg))], 'none', 'Split right: two tabs side by side'],
      [[ico('external-link', 16, t.fg, { s: 'margin-right: 6px;' }), S('Pop out', c(t.fg))], 'none', 'The tab in its own window'],
      [[ico('ellipsis', 16, t.fg, { s: 'margin-right: 6px;' }), S('More', c(t.fg))], 'Tab menu ▾ on the front query tab', 'One menu for every kind, = the context menu'],
      [[ico('panel-right', 16, t.fg, { s: 'margin-right: 6px;' }), S('Details', c(t.fg))], 'Table details toggle', 'Unchanged, after a hairline']
    ]) });
    return { kicker: 'Phase 21 · kinds and the bar', title: 'Six kinds, each its glyph and hue, a + by kind, the controls on the right', sub: 'Proposal. Inspired by the Claude app’s side pane: one strip of mixed kinds, a + that opens a tab of a kind, and pane controls at the strip’s right end, in Jnana’s icons and ink.', frames: [kt].concat(kc()).concat([f1, f2, f3, ctl]) };
  };

  /* ---------- BH: behaviours ---------- */
  function switcher(t, o) {
    o = o || {};
    var cnt = function (x) { return S(x, c(t.mutedFg, 'font: 400 12px/30px ' + t.sans + '; margin-right: 10px;')); };
    var k = function (x) { return S(x, c(t.mutedFg, 'font: 400 12px/30px ' + t.sans + '; margin-left: 10px; width: 34px; text-align: right;')); };
    var cur = o.cur || 'local';
    var rowsL = [
      { head: 'Connected' },
      { icon: 'postgres', col: PG(t), label: 'postgres on localhost', b: cur === 'local', sel: cur === 'local', right: [cnt('4 tabs')].concat(cur === 'local' ? [ring(t)] : [bars(t), S('', 'display: inline-block; width: 6px;'), ring(t)]).concat([k('⌃⌘1')]) },
      { icon: 'postgres', col: PG(t), label: 'shop-prod', b: cur === 'prod', sel: cur === 'prod', word: ['Production', t.red], right: [cnt('3 tabs'), o.prodWait ? bars(t) : spin(t), k('⌃⌘2')] },
      { icon: 'postgres', col: PG(t), label: 'staging-db', word: ['Staging', t.ochre], right: [cnt('no tabs'), k('⌃⌘3')] },
      { head: 'Recent' }, { icon: 'postgres', col: J.alpha(PG(t), 0.5), label: 'analytics replica', dim: true }, { icon: 'postgres', col: J.alpha(PG(t), 0.5), label: 'billing (read only)', dim: true },
      { label: 'All connections…', key: '⌘⇧O' }, { icon: 'plus', label: 'New connection…', key: '⌘N' }, '-',
      { label: 'Edit ' + CONNS[cur].name + '…' }, { icon: 'square-terminal', label: 'New terminal here', key: '⌃`' }, { label: 'Disconnect', col: t.red }];
    return menu(t, rowsL, { pos: o.pos || 'left: 52px; top: 100px;', w: 380, search: 'Switch connection…' });
  }
  MAKE.behaviour = function (t) {
    var f1 = appWin(t, { h: 520, cap: 'The switcher (header ▾, ⌘⇧O, ⌘K “Switch connection”): connected first, each with its tab count, its live marks (Waiting bars, ○ open transaction, running spinner) and ⌃⌘1–9; then recent, then all. Picking one swaps the bar to that connection’s scratch and tabs and restores its last active tab.', tabs: cp(LOC), bar: { count: 4 }, st: { txn: true, open: true }, ov: [switcher(t)] });
    var sA = appWin(t, { w: W2, h: 330, cap: 'Switching with work in flight, 1 of 2: on localhost, Terminal holds an open transaction and Qa20Bot waits for you', tabs: cp(LOC).map(function (x) { var y = Object.assign({}, x); if (y.kind === 'scratch') y.iconOnly = true; return y; }), bar: { count: 4, compact: true }, st: { txn: true, agent: true } });
    var sB = appWin(t, { w: W2, h: 330, cap: '2 of 2: ⌃⌘2 to shop-prod. The bar is replaced (shop-prod scratch, then its tabs) in one frame (no animation; nothing slides); nothing is cancelled; localhost keeps its transaction and its card, and says so', tabs: PRODT, bar: { count: 3, compact: true, prod: true }, conn: 'prod', st: { others: 1 }, status: statusOthers(t) });
    var many = oneDocs().slice(1).concat([{ kind: 'query', title: 'Refund audit' }, { kind: 'query', title: 'Orders by day' }, { kind: 'query', title: 'Customers 4410' }, { kind: 'terminal', title: 'Terminal 3' }]);
    many.forEach(function (x) { x.tw = 120; });
    var f3 = appWin(t, { h: 280, cap: 'Overflow: tabs shrink to 120 px, then the bar scrolls; the edge fades, the count says how many, the list finds any tab', tabs: many, bar: { count: 10, fade: true } });
    var narrow = oneDocs().filter(function (d, i) { return i === 0 || i > 2; }).map(function (d) { var y = Object.assign({}, d); if (!y.active) y.iconOnly = true; return y; });
    var f4 = appWin(t, { w: W2, h: 330, cap: 'Narrow window with the panel hidden (⌘B): the rail stays; its top shows the current connection’s engine mark with a status dot (click: the header as a popover, with switch, edit and disconnect), About Jnana at its foot; the bar keeps only tabs, pinned scratch first, back tabs icon only', tabs: narrow, bar: { count: 5, compact: true, collapsed: true } });
    var f7 = appWin(t, { w: W2, h: 300, panW: 236, cap: 'The fewest tabs a connection can have: its scratch and the +. Switched to staging-db for the first time, or after closing its other tabs: scratch is in front; the connection stays connected and listed in the switcher', tabs: [{ kind: 'scratch', title: 'staging-db scratch', c: 'stg', active: true }], bar: { compact: true }, conn: 'stg', st: {}, lines: ['staging-db scratch: write here, or + for a Terminal, Query or Table.'], status: { l: [S('⌘W on scratch: “The scratch tab stays open.” Nothing closes.', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))] } });
    var cT = [{ kind: 'terminal', title: 'Terminal', state: 'open', active: true, hoverX: true }, { kind: 'file', title: 'Query 4.sql' }];
    var f5 = appWin(t, { w: W2, h: 360, cap: 'Closing a tab with an open transaction: today’s question (txn.rs), unchanged', tabs: cT, bar: { compact: true, collapsed: true }, ov: [dlg(t, 'Transaction open on 6652 of postgres on localhost', 'Commit or roll back before closing this tab. Cancel keeps it open.', [X.btn(t, 'Cancel'), X.btn(t, 'Roll back'), X.btn(t, 'Commit', 'warning')], 'left: 150px; top: 90px;')] });
    var f6 = appWin(t, { w: W2, h: 360, cap: 'Disconnect (header ▾): one question for the whole connection, naming what is at stake; then its tabs close', tabs: cp(LOC).slice(1), bar: { compact: true, collapsed: true }, ov: [dlg(t, 'Disconnect postgres on localhost?', 'Its 4 tabs close.\n○ Terminal has an open transaction: it rolls back.\n• Query 4.sql isn’t saved.\nQa20Bot loses the connection.', [X.btn(t, 'Cancel'), X.btn(t, 'Review tabs'), X.btn(t, 'Disconnect', 'danger')], 'left: 150px; top: 70px;')] });
    var f8 = appWin(t, { w: W2, h: 300, panW: 236, cap: 'Restore after restart: the last current connection comes back with its tabs, held; until it connects the header says so. The others’ tabs return when you switch to them.', tabs: oneDocs().slice(0, 4).map(function (d) { var y = Object.assign({}, d); delete y.state; return y; }), bar: { compact: true }, st: { s: 'down' }, lines: ['Nothing runs until you choose Connect (today’s rule: held).'] });
    var f9 = appWin(t, { w: W2, h: 300, panW: 236, cap: 'First run, no connection yet: the header asks for one; no scratch until there is a connection; the + opens the connection picker', tabs: [], bar: { compact: true }, conn: null, lines: ['Pick a connection, or add one (⌘N). The + opens the same picker.'] });
    var ag = appWin(t, { h: 330, cap: 'Agent panel “Show in Terminal 5” while shop-prod is current: it switches to localhost first (the bar swaps, its last tab set aside), then fronts Terminal 5 and flashes the block. An agent opening a terminal on a connection that is not current does not switch: the tab joins that connection’s set and its row in the switcher shows the bot.', tabs: cp(LOC).map(function (x) { var y = Object.assign({}, x); y.active = y.agent; return y; }), bar: { count: 4 }, st: { agent: true, wait: true } });
    return { kicker: 'Phase 21 · behaviours', title: 'Switching, work in flight, overflow, closing, restoring, first run, agents', sub: 'Agreed model: switching the connection swaps the whole bar to that connection’s own tabs. The swap has no animation: the bar, header and panel change in one frame, so the eye lands on the new name at once (and Reduce motion changes nothing).', frames: [f1, sA, sB, f3, f4, f7, f5, f6, f8, f9, ag] };
  };

  /* ---------- ST: states ---------- */
  MAKE.states = function (t) {
    var hs = function (label, oldTab, key, st, note) {
      var r1 = row(tab(t, Object.assign({ v: 'old', kind: 'conn', title: CONNS[key].name }, oldTab)), [], 'display: flex; height: 32px;', '', 'gap: 0; background: ' + t.chrome + '; width: max-content;');
      return X.sheet(t, { w: 346, h: 300, noTab: true, cap: label, items: [
        { s: 'padding: 12px 16px 4px;', ms: 'display: none;', m: [], bs: '', rows: [row([S('Before: the connection tab', c(t.mutedFg, 'font: 500 12px/18px ' + t.sans + ';'))], []), r1] },
        { s: 'padding: 8px 16px 4px;', ms: 'display: none;', m: [], bs: '', rows: [row([S('After: the header', c(t.mutedFg, 'font: 500 12px/18px ' + t.sans + ';'))], [])] },
        { s: 'padding: 0 16px;', ms: 'display: none;', m: [], bs: 'width: 272px; background: ' + WASH(t) + '; border: 1px solid ' + t.border + ';', rows: headerRows(t, key, st) },
        para(t, note, { pad: '8px 16px 10px' })] });
    };
    var H = [
      hs('Connected', { active: true }, 'local', {}, 'Green dot and the host.'),
      hs('Connecting', {}, 'local', { s: 'connecting' }, 'A muted spinner: not a statement, so never steel blue.'),
      hs('Error', { word: ['Failed', t.red] }, 'local', { s: 'error' }, 'The reason in red, Retry beside it.'),
      hs('Production', { active: true, env: 'prod', word: ['Production', t.red] }, 'prod', {}, 'The word in red on line 1, always; the bar is framed by red lines, its ground unchanged (PR5).'),
      hs('Transaction open', { active: true, state: 'open' }, 'local', { txn: true }, 'Today’s Uncommitted pill becomes the ochre ○ and how long it has been open; a click goes to its tab.'),
      hs('Agent active', { agent: true }, 'local', { agent: true }, 'The bare bot and the agent’s name in lapis, Release on the right.'),
      hs('Waiting for you', {}, 'local', { wait: true, agent: true }, 'The two ochre bars; a click goes to the waiting card. Today nothing shows.'),
      hs('Another connection needs you', { title: 'shop-prod' }, 'prod', { others: 1 }, 'Line 2 gains the ochre bars and “1 other needs you”: a card, a transaction near its auto-rollback, a failed run or an agent asking, on a connection that isn’t current. A click switches there.')
    ];
    var D = function (o) { return Object.assign({ kind: 'terminal', title: 'Terminal 2' }, o); };
    var pair = function (label, oldO, newO, note) {
      var r1 = row(tab(t, Object.assign({ v: 'old' }, oldO)), [], 'display: flex; height: 32px;', '', 'gap: 0; background: ' + t.chrome + '; width: max-content;');
      var r2 = row(tab(t, Object.assign({ v: 'new' }, newO)), [], 'display: flex; height: 36px;', '', 'gap: 0; background: ' + t.chrome + '; width: max-content;');
      return { s: 'padding: 10px 20px; border-top: 1px solid ' + t.border + '; display: flex; align-items: center; gap: 20px;', ms: 'flex: none; width: 170px;', m: [X.line([S(label, c(t.fg, 'font: 500 13px/20px ' + t.sans + ';'))], '')], bs: 'flex: 1; display: flex; flex-direction: column; gap: 6px;', rows: [r1, r2, row([S(note, c(t.mutedFg, 'font: 400 12px/18px ' + t.sans + ';'))], [], 'white-space: normal;')] };
    };
    var doc = X.sheet(t, { w: W1, h: 1200, noTab: true, cap: 'A tab: before and after', items: [
      pair('Scratch', { kind: 'scratch', title: 'postgres scratch', close: 'none' }, { kind: 'scratch', title: 'scratch', iconOnly: true, close: 'none', state: 'dirty' }, 'Pinned: icon only, no ×, always first. It carries marks like any tab (here unsaved text). ⌘W on it does nothing but say “The scratch tab stays open.” in the status bar.'),
      pair('Running', D({ state: 'run' }), D({ state: 'run' }), 'The kind stays; the steel-blue spinner (800 ms, still under Reduce motion) sits in the slot.'),
      pair('Waiting for you', D({ title: 'Qa20Bot · Terminal 5', agent: true }), D({ title: 'Qa20Bot · Terminal 5', agent: true, state: 'wait' }), 'The two still ochre bars: an Allow card, a typed name, a held write. Today nothing shows.'),
      pair('Uncommitted', D({ state: 'open' }), D({ state: 'open' }), 'The ochre ○.'),
      pair('Agent working', D({ title: 'Qa20Bot · Terminal 5', agent: true, state: 'run' }), D({ title: 'Qa20Bot · Terminal 5', agent: true, state: 'run' }), 'Kind, then the bare lapis bot, spinner in the slot: who and what at once.'),
      pair('Unsaved', { kind: 'file', title: 'Query 4.sql', state: 'dirty' }, { kind: 'file', title: 'Query 4.sql', state: 'dirty' }, 'An 8 px ink dot; hover turns it into the ×.'),
      pair('New results', { kind: 'query', title: 'Late refunds' }, { kind: 'query', title: 'Late refunds', state: 'fresh' }, 'A 7 px lapis dot on a back tab whose query finished.'),
      pair('Read-only', { kind: 'table', title: 'refunds' }, { kind: 'table', title: 'refunds', state: 'ro' }, 'A muted lock.'),
      pair('Production front', D({ active: true, env: 'prod' }), D({ active: true, env: 'prod' }), 'The red front line, as today; the bar’s red top edge and red hairline say the rest.')
    ] });
    /* the switcher's rows, every live state */
    var sw = X.frame(t, { w: W2, h: 520, noTab: true, cap: 'The switcher’s rows while shop-prod is current: localhost shows the bars (a card waits) and ○ (open transaction); each row’s marks are its tabs’ marks, highest first', top: [oneBar(t, PRODT, { prod: true, compact: true, count: 3 })], items: body(t, []), ov: [switcher(t, { cur: 'prod', pos: 'left: 20px; top: 50px;' })] });
    var sbF = appWin(t, { w: W2, h: 520, panW: 236, cap: 'The status bar names the other connection that needs you; a click switches there and fronts the tab', tabs: PRODT, bar: { count: 3, compact: true, prod: true }, conn: 'prod', st: { others: 1 }, status: statusOthers(t), lines: ['Also surfaced the same way: a transaction on localhost 60 s from its auto-rollback (“rolls back in 0:58”), a failed run, an agent asking.'] });
    return { kicker: 'Phase 21 · states', title: 'The header’s states, the tab’s states, connections that need you', sub: 'Agreed model. The connection’s states move from its tab to the header; a tab’s own marks stay as approved (✓✓ never on a tab). Priority in the slot: Waiting > Running > Uncommitted > error > unsaved > new results > read-only. A connection that isn’t current reaches you through the header, its switcher row and the status bar.', frames: H.concat([doc, sw, sbF]) };
  };

  /* ---------- LN: line 2 says who waits, and for what (QA Run 5, 15 Dec: "Waiting for you · Qa21Bot" in four situations) ---------- */
  CONNS.shop = { name: 'Shop', short: 'Shop', host: 'localhost:5432', env: null, tabs: 3 };
  MAKE.line2 = function (t, opt) {
    /* opt.noToday (phase 21b only, the user 16 Dec: no before mocks): hide the “Today (QA Run 5)” cells and shorten those cards.
       Phase 21 passes nothing, so its board is unchanged. */
    var NO_TODAY = !!(opt && opt.noToday), TODAY_H = 100;
    var B ='font: 500 12px/18px ' + t.sans + ';', M = 'font: 400 12px/18px ' + t.sans + ';';
    var och = function (x) { return S(x, c(t.ochre, B + 'white-space: nowrap;')); };
    var bot = function (name) { var a = [ico('bot', 14, t.primary, { s: 'margin-right: 4px; flex: none;' })]; if (name) a.push(S(name, c(t.primary, 'font: 600 12px/18px ' + t.sans + '; flex: none; margin-right: 4px;'))); return a; };
    var pz = function () { var p = X.pause(t); return p; };
    var rg = function () { return S('', 'display: inline-block; flex: none; width: 9px; height: 9px; box-sizing: border-box; border-radius: 50%; border: 1.75px solid ' + t.ochre + '; margin-right: 6px;'); };
    /* Line 2 by form. n = narrow (< 220 px). */
    var L2 = function (form, n) {
      if (form === 'today') return [pz(), och(n ? 'Waiting' : 'Waiting for you'), S('', 'display: inline-block; width: 12px;')].concat(bot(n ? null : 'Qa21Bot'));
      if (form === 'own') return [rg(), och(n ? 'Txn open 2:14' : 'Transaction open 2:14 · 1 write')];
      if (form === 'ok') return n ? [pz(), och('Waiting'), S('', 'display: inline-block; width: 8px;')].concat(bot()) : [pz()].concat(bot('Qa21Bot'), [och('waits for your OK')]);
      if (form === 'commit') return n ? [pz(), och('Waiting'), S('', 'display: inline-block; width: 8px;')].concat(bot()) : [pz()].concat(bot(L2.short ? null : 'Qa21Bot'), [och(L2.short ? 'Waits for your Commit' : 'waits for your Commit')]);
      if (form === 'agentTxn') return n ? [rg()].concat(bot(), [och('Txn 0:12')]) : [rg()].concat(bot('Qa21Bot'), [S('·', c(t.mutedFg, M + 'margin: 0 6px 0 2px;')), och('Transaction open 0:12')]);
      return [];
    };
    var head = function (form, n, others) {
      var rs = headerRows(t, 'shop', { narrow: n });
      /* With a named wait on the left, the right end shortens to "1 other" at every width, so the left keeps its words. */
      var R = others ? [pz(), och(n || form === 'ok' || form === 'commit' || form === 'agentTxn' ? '1 other' : '1 other needs you')] : [];
      L2.short = !!others; var left = L2(form, n); L2.short = false;
      rs[1] = row(left, R, 'display: flex; align-items: center; overflow: hidden;', 'display: flex; align-items: center; flex: none; margin-left: 10px;', 'align-items: center; padding: 2px 12px 10px 14px; border-bottom: 1px solid ' + t.border + ';');
      return rs;
    };
    var box = function (rows, w) { return { s: 'padding: 0;', ms: 'display: none;', m: [], bs: 'width: ' + w + 'px; zoom: 1.25; background: ' + WASH(t) + '; border: 1px solid ' + t.border + '; border-radius: 4px; overflow: hidden;', rows: rows }; };
    var lab = function (x) { return row([S(x, c(t.mutedFg, 'font: 500 12px/18px ' + t.sans + ';'))], [], 'white-space: normal;', '', 'padding: 10px 0 4px;'); };
    var status = function (pill) {
      var l = [S('PostgreSQL 16 · Shop · public', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + '; white-space: nowrap;'))];
      var r = pill ? pill : [S('no agent words', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + '; font-style: italic;'))];
      return row(l, r, 'display: flex; align-items: center;', 'display: flex; align-items: center; gap: 0;', 'align-items: center; height: 26px; padding: 0 12px; background: ' + t.chrome + '; border-top: 1px solid ' + t.border + ';');
    };
    var pillW = function (x) { return [pz(), S(x, c(t.ochre, 'font: 500 12px/24px ' + t.sans + '; white-space: nowrap;'))]; };
    var card = function (o) {
      var items = [{ s: 'padding: 12px 20px 0;', ms: 'display: none;', m: [], bs: '', rows: [row([S(o.when, c(t.fg, 'font: 400 13px/20px ' + t.sans + ';'))], [], 'white-space: normal;')] }];
      if (o.today && !NO_TODAY) { items.push({ s: 'padding: 4px 20px 0;', ms: 'display: none;', m: [], bs: '', rows: [lab('Today (QA Run 5): the same words as every other row on this board')] }); items.push(Object.assign(box(head('today', false), 272), { s: 'padding: 0 20px;' })); }
      items.push({ s: 'padding: 4px 20px 0;', ms: 'display: none;', m: [], bs: '', rows: [lab('Line 2, normal width')] });
      items.push(Object.assign(box(head(o.form, false, o.others), 272), { s: 'padding: 0 20px;' }));
      items.push({ s: 'padding: 4px 20px 0;', ms: 'display: none;', m: [], bs: '', rows: [lab('Line 2, narrow panel (under 220 px)')] });
      items.push(Object.assign(box(head(o.form, true, o.others), 200), { s: 'padding: 0 20px;' }));
      items.push({ s: 'padding: 4px 20px 0;', ms: 'display: none;', m: [], bs: '', rows: [lab('Status bar, its right end')] });
      items.push({ s: 'padding: 0 20px;', ms: 'display: none;', m: [], bs: 'width: 560px; border: 1px solid ' + t.border + '; border-radius: 4px; overflow: hidden;', rows: [status(o.pill)] });
      items.push(para(t, o.click, { pad: '12px 20px 14px', col: t.fg }));
      return X.sheet(t, { w: W2, h: (o.h || 520) - (o.today && NO_TODAY ? TODAY_H : 0), noTab: true, cap: o.cap, items: items });
    };
    var plan = X.sheet(t, { w: W1, h: 330, noTab: true, cap: 'The rule: the pause mark means someone waits for you to decide; the ring means a transaction is open. Line 2 names who and what.', items: [
      heading(t, 'Plan (frontend-design process)', { pad: '14px 20px 4px' }),
      para(t, '• Colour: the approved tokens only. Ochre for both states (they both need you sooner or later); the agent’s name and bot in lapis, as everywhere; muted for the connection’s plain state. No new colour.\n• Type: line 2 as built, 12 px; the state words 500, the agent’s name 600. Narrow keeps the mark and one word, as today.\n• Layout: unchanged. Line 2 is one line; “1 other needs you” stays at its right end. Only the mark and the words change.\n• The one bold idea: the mark tells you what kind of thing it is before you read: two bars = someone waits for your decision (an OK, a Commit or Roll back); a ring = a transaction is open and nobody waits. The words then say who and for what, in the same words as the place the click lands (the Allow card says OK, the Commit bar says Commit or Roll back).\n• Restraint: no new component, no new line, no new colour, no new shortcut.', { col: t.fg }),
      heading(t, 'Checked against the brief and against generic defaults', { rule: true, pad: '12px 20px 4px' }),
      para(t, '• Every QA Run 5 situation drawn (LN2 to LN5), plus the agent’s own transaction (LN6) and both at once (LN7); normal and narrow; the status bar for each.\n• Defaults avoided: no generic “Waiting for you” when we know who and for what; no pause mark when nobody waits; no agent name on your own transaction.', { col: t.fg })
    ] });
    var f = [
      card({ cap: 'Your own transaction, nobody waiting (QA Run 5, case 1)', when: 'Autocommit unticked; you typed an UPDATE in your terminal. No agent is waiting.', today: true, form: 'own', pill: null,
        click: 'Click: brings your terminal forward at its prompt (today’s behaviour). No pause mark, no agent name: nothing waits, and the transaction is yours.', h: 560 }),
      card({ cap: 'An agent’s write card waits for Allow or Deny (case 2)', when: 'Qa21Bot sent a write; its card in the terminal waits for Allow or Deny.', today: true, form: 'ok', pill: pillW('Qa21Bot is waiting for your OK on Shop'),
        click: 'Click: opens the waiting step (the card, in its terminal, in front). The words match the card (“Allow”) and the status bar (“your OK”).', h: 560 }),
      card({ cap: 'An agent’s held write waits for your Commit or Roll back (case 3)', when: 'Qa21Bot’s write ran inside a transaction it can’t finish; the Commit bar says “Qa21Bot is waiting for your Commit or Roll back · Bump row 3”.', today: true, form: 'commit', pill: pillW('Qa21Bot is waiting for your Commit or Roll back on Shop'),
        click: 'Click: brings the terminal with the Commit bar forward. Status bar fixed: it said “waiting for your OK on Shop” here; it now says Commit or Roll back, as the Commit bar does.', h: 580 }),
      card({ cap: 'After the agent stopped its run: only your transaction is left (case 4)', when: 'You stopped Qa21Bot’s run; your own UPDATE is still uncommitted.', today: true, form: 'own', pill: null,
        click: 'Same as LN2: the ring and “Transaction open”, no agent name, no pause mark. Click: your terminal at its prompt.', h: 560 }),
      card({ cap: 'The agent’s own open transaction, nobody waits (C8/C9)', when: 'Qa21Bot ran BEGIN and an UPDATE in its terminal and is still working; nothing asks you yet.', form: 'agentTxn', pill: [rg(), S('Qa21Bot has a transaction open on Shop', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + '; white-space: nowrap;'))],
        click: 'Click: brings the agent’s terminal forward (where the transaction is). Same words as the Agent panel’s hold line, which says “Holds a transaction open: UPDATE, 1 row” under Qa21Bot. When it ends or asks you, line 2 changes to LN3 or LN4’s form.', h: 500 }),
      card({ cap: 'Both at once, and another connection needs you', when: 'Your UPDATE is open and Qa21Bot’s held write waits for your Commit; shop-prod also needs you.', form: 'commit', others: true, pill: pillW('Qa21Bot is waiting for your Commit or Roll back on Shop'),
        click: 'The wait wins line 2 (priority: Waiting > Running > Uncommitted, as ST). Your transaction still shows its ring on your terminal’s tab. “1 other needs you” stays at the end, shortened to “1 other”; beside it the left drops the agent’s name and keeps the bot and the words (as narrow drops the name today). A click there switches to shop-prod.', h: 500 })
    ];
    var notes = X.sheet(t, { w: W1, h: 300, noTab: true, cap: 'What each click does, the words that must match, and the Agent panel’s hold line', items: table(t, [['Line 2 says', 300], ['A click goes to', 420], ['Same words as', 420], ['New?', 320]], [
      ['○ Transaction open 2:14 · 1 write', 'Your terminal, at its prompt', 'The status bar’s “Transaction open”; your tab’s ring', 'Words: “· 1 write” added. Mark: unchanged'],
      ['⏸ Qa21Bot waits for your OK', 'The waiting step: the card in its terminal', 'The card (Allow / Deny); status bar “waiting for your OK”', 'Words new (was “Waiting for you · Qa21Bot”)'],
      ['⏸ Qa21Bot waits for your Commit', 'The terminal with the Commit bar', 'The Commit bar (“waiting for your Commit or Roll back”); status bar fixed to match', 'Words new; status bar wording fixed'],
      ['○ Qa21Bot · Transaction open 0:12', 'The agent’s terminal', 'The Agent panel hold line (“Holds a transaction open: …”)', 'New form (was not drawn)'],
      ['Agent panel row: “Waiting for you”', 'Unchanged', 'Stays as it is: inside the Agent panel the agent is already named', 'No change']
    ]).concat([para(t, 'Behaviour fix, no drawing: the Agent panel’s title-line hold text must not say Qa21Bot “Holds a transaction open” for your own transaction. It says that only for a transaction the agent began (LN6); your own shows in line 2 (LN2) and on your terminal’s tab.', { pad: '10px 20px 12px', col: t.fg })]) });
    var ep = X.sheet(t, { w: W1, h: 210, noTab: true, cap: 'Entry points: nothing new opens; each existing click lands where the words point', items: table(t, [['Entry point', 360], ['Opens', 560], ['New?', 540]], [
      ['Line 2 (click)', 'Your terminal; the waiting step; the Commit bar’s terminal; the agent’s terminal (per form above)', 'The landing is today’s, except the agent’s own transaction (new form)'],
      ['Status bar agent words (click)', 'The same place as line 2', 'Wording fixed for the held write'],
      ['“1 other needs you” (click)', 'Switches to that connection and fronts its tab', 'Unchanged'],
      ['Shortcuts', 'None added; no clash', '—']
    ]) });
    return { kicker: 'Phase 21 · line 2 states', title: 'Line 2 says who waits, and for what', sub: 'QA Run 5 (15 Dec): line 2 read “Waiting for you · Qa21Bot” with the pause mark in four different situations, and the status bar said “waiting for your OK” for a held write that waits for Commit or Roll back. Proposal, waiting for the user’s approval: the pause mark only when someone waits for your decision, and the words say who and for what, matching the place a click lands.', frames: [plan].concat(f, [notes, ep]) };
  };

  /* ---------- EP: entry points ---------- */
  MAKE.entry = function (t) {
    var moved = [
      ['Connection tab ×, context menu Close', 'Header ▾ Disconnect (closes its tabs, asks first)', 'moved'],
      ['Connection tab context: Reconnect · Edit · Duplicate · New terminal', 'Header ▾: Retry/Connect · Edit connection… · New terminal here; Duplicate in the switcher’s row menu', 'moved'],
      ['Connection tab context: Close and forget tabs', 'Header ▾ Disconnect → “Forget these tabs” checkbox', 'moved'],
      ['Clicking a connection tab', 'The switcher (header ▾, ⌘⇧O) or ⌃⌘1–9: swaps the bar', 'moved'],
      ['Title bar + (Connections palette)', 'Switcher → New connection… (⌘N)', 'moved'],
      ['Uncommitted chip on the connection tab', 'Header line 2 (current) · switcher row ○ and status bar (others)', 'moved'],
      ['Agent bot on the connection tab', 'Header line 2 (current) · switcher row bot (others)', 'moved'],
      ['⌘[ ⌘] Previous/Next connection tab', '⌃⌘[ ⌃⌘] previous/next connection (swaps the bar); ⌘[ ⌘] go to Back/Forward, the title-bar buttons, as in Safari and Finder', 'changed'],
      ['About Jnana: the brand mark at the title bar’s top left', 'The same button at the rail’s foot, bottom left, above the status bar (opens the About popover)', 'moved'],
      ['Production / Staging word on the tab', 'Header line 1, and the bar’s red lines while Production is current', 'moved']
    ];
    var mv = X.sheet(t, { w: W1, h: 560, noTab: true, cap: 'Where the connection tab’s actions go', items: table(t, [['Today', 520], ['Proposed', 720], ['', 224]], moved.map(function (r) { return [r[0], r[1], [S(r[2], c(r[2] === 'moved' ? t.primary : t.ochre, 'font: 500 13px/20px ' + t.sans + ';'))]]; })) });
    var rows = [
      ['⌘T · + · palette “New query tab”', 'Query tab on the current connection', 'same'],
      ['+ (click)', 'A Query tab on the current connection (the default kind)', 'same'],
      ['+ ▾ (or long press)', 'Terminal ⌃` · Query ⌘T · Table or view… ⌘⌥T', 'new'],
      ['⌘⌥T · + ▾ Table or view…', 'A picker of the connection’s tables and views, then a grid tab (an open one comes to the front)', 'new'],
      ['⌃` · + ▾ · header ▾ New terminal here', 'Terminal on the current connection', 'changed'],
      ['⌘O · Scripts panel · drop a file', 'File tab on the current connection', 'same'],
      ['Database panel: table (↵, double-click)', 'Table tab; an open one comes to the front', 'same'],
      ['Header ▾ · ⌘⇧O · ⌘K “Switch connection” · ⌃⌘1–9 · ⌃⌘[ ⌃⌘]', 'Another connection: its scratch and tabs replace the bar, its last active tab in front (its scratch if it has no other)', 'changed'],
      ['Header “1 other” · switcher row marks · status bar segment', 'The connection that needs you, then its waiting tab', 'new'],
      ['⌘N · switcher New connection…', 'Connection dialog, then a terminal on it (it becomes current)', 'same'],
      ['Agent: open_terminal · open_file · open_table', 'A tab in that connection’s set, with the bare bot; the bar switches only if it is current and you are not typing', 'changed'],
      ['Agent panel: Show in Terminal N · a row’s connection', 'Switch to that connection first, then front the tab and flash the block', 'changed'],
      ['Status bar: Transaction open', 'Its connection, then the tab holding it', 'changed'],
      ['Tab list (bar, right)', 'Any of this connection’s tabs; recently closed below', 'new'],
      ['⌘⇧T', 'Reopen this connection’s last closed tab', 'new'],
      ['Restore', 'The last current connection’s scratch and tabs, held until it connects', 'same'],
      ['Connecting a connection for the first time', 'Its scratch, in front', 'same']
    ];
    var ep = X.sheet(t, { w: W1, h: 760, noTab: true, cap: 'Where a tab or a connection opens from', items: table(t, [['Entry', 520], ['Opens', 660], ['Status', 284]], rows.map(function (r) { return [r[0], r[1], [S(r[2], c(r[2] === 'new' ? t.primary : r[2] === 'same' ? t.mutedFg : t.ochre, 'font: 500 13px/20px ' + t.sans + ';'))]]; })) });
    var clash = X.sheet(t, { w: W1, h: 790, noTab: true, cap: 'Shortcut clash check (crates/ui/src/actions.rs)', items: table(t, [['Key', 200], ['Bound today', 400], ['Proposed', 864]], [
      ['⌘T', 'NewTab', 'Same (listed above): the + default, a Query tab.'],
      ['⌘W', 'CloseTab', 'Same; on scratch it closes nothing and says “The scratch tab stays open.” in the status bar.'],
      ['⌘⌥T', 'free (⌘⌥E, ⌘⌥S are bound; T is not)', 'New Table tab: the table and view picker.'],
      ['⌘N', 'NewConnection', 'Same.'],
      ['⌘K', 'OpenPalette', 'Same; the palette gains “Switch connection”.'],
      ['⌘B', 'ToggleSidebar', 'Same; with the panel hidden the rail’s top keeps the connection mark, which opens the header as a popover.'],
      ['⌘⇧O', 'ShowConnectionsView', 'Opens the switcher (the Connections view stays in the rail).'],
      ['⌘[ ⌘]', 'Prev/NextConnectionTab (actions.rs:221–222, globally and in Input)', 'Rebind to Back/Forward (NavigateBack/Forward), the title-bar ← →: the macOS convention (Safari, Finder, Mail). ⌃- ⌃⇧- stay as aliases. Connection tabs no longer exist, so nothing is lost.'],
      ['⌃⌘[ ⌃⌘]', 'free (no ctrl-secondary bindings)', 'Previous/next connected connection, in the switcher’s order (swaps the bar).'],
      ['⌘⇧[ ⌘⇧]', 'Prev/NextQueryTab', 'Same: previous/next tab, the macOS convention for tabs (Safari, Terminal).'],
      ['⌃⌘1 … ⌃⌘9', 'free (macOS: ⌃⌘F, ⌃⌘Q, ⌃⌘Space are the system’s; digits are free)', 'Switch to connection N in the switcher’s order. Elsewhere: Ctrl+Alt+1…9.'],
      ['⌘1 … ⌘9', 'RunStatementN (query tabs)', 'Kept; not used for tabs or connections.'],
      ['⌃1 … ⌃9', 'RunStatementN on Linux and Windows (secondary = Ctrl)', 'Rejected for switching: it would clash off macOS.'],
      ['⌘⇧T', 'free', 'Reopen closed tab.'],
      ['⌘⌥\\', 'free', 'Split right.']
    ]) });
    return { kicker: 'Phase 21 · entry points', title: 'Every door into a tab or a connection, and where the connection tab’s doors go', sub: 'Agreed model. Status: same = as built; changed = the door stays, what it opens changes; moved = from the connection tab to the header or switcher; new = proposed here.', frames: [mv, ep, clash] };
  };

  /* ---------- IC: other icons ---------- */
  MAKE.icons = function (t) {
    var rail = function (v, sel) {
      var NEW = v === 'new', size = NEW ? 18 : 15, box = NEW ? 36 : 32, sw = 2;
      var items = [['plug', 'Connections'], ['database', 'Database'], ['file-text', 'Scripts'], ['bot', 'Agent']];
      var it = { s: 'width: ' + (NEW ? 44 : 40) + 'px; height: 240px; box-sizing: border-box; padding: 6px 0; display: flex; flex-direction: column; align-items: center; gap: 4px; background: ' + t.chrome + '; border-right: 1px solid ' + t.border + ';', ms: 'display: none;', m: [], bs: 'flex: 1; display: flex; flex-direction: column;',
        rows: items.map(function (x, i) { var on = i === sel; return row([ico(x[0], size, x[0] === 'bot' ? t.primary : (NEW ? (on ? t.fg : t.mutedFg) : t.fg), { s: 'padding: ' + ((box - size) / 2) + 'px; border-radius: 6px;' + (on ? 'background: ' + (t.dark ? '#262A32' : '#E2E2DB') + ';' : '') + (on && NEW ? 'box-shadow: inset 2px 0 0 ' + t.primary + ';' : '') })], [], 'display: flex;', '', 'gap: 0;'); }) };
      if (NEW) it.rows.push(row([aboutMark(t, 'rest')], [], 'display: flex; justify-content: center;', 'display: none;', 'gap: 0; justify-content: center; margin-top: auto;'));
      return it;
    };
    var rb = X.sheet(t, { w: 346, h: 300, noTab: true, cap: 'Activity rail, before: 15 px in 32 px', items: [rail('old', 0)] });
    var ra = X.sheet(t, { w: 346, h: 300, noTab: true, cap: 'After: 18 px in 36 px, rail 44 px; About Jnana 24 px at the foot', items: [rail('new', 0)] });
    var zr = function (v) { var r = rail(v, 0); r.s += 'zoom: 2;'; return X.sheet(t, { w: 346, h: 560, noTab: true, cap: (v === 'new' ? 'After' : 'Before') + ' at 2×', items: [r] }); };
    var ab = X.sheet(t, { w: W1, h: 300, noTab: true, cap: 'About Jnana moves from the title bar’s top left to the rail’s foot, above the status bar: 24 px bare glyph in a 36 px button (10 px from each rail edge), at rest, hover and keyboard focus (2×)', items: [
      (function () { var r = { s: 'padding: 16px 20px 8px; display: flex; gap: 40px; align-items: center;', ms: 'display: none;', m: [], bs: 'display: flex; gap: 48px; align-items: center; zoom: 2;', rows: ['rest', 'hover', 'focus'].map(function (m) { return row([aboutMark(t, m), S(m === 'rest' ? 'Rest: muted rows, lapis strip' : m === 'hover' ? 'Hover: ink rows' : 'Focus: + ring', c(t.mutedFg, 'font: 400 11px/18px ' + t.sans + '; margin-left: 8px;'))], [], 'display: flex; align-items: center;', 'display: none;', 'gap: 0;'); }) }; return r; })(),
      para(t, 'Same button, same action: it opens the About popover, as today (workspace.rs:1816–1825); accessible label and tooltip “About Jnana”. At rest its rows are muted (' + cr(t.mutedFg, t.chrome) + ' on the rail) so it sits below Connections, Database, Scripts and Agent, while the found part, the signature blue strip, stays in full lapis (' + cr(t.primary, t.chrome) + ') at every state: the bare-icon rule removes containers, not brand colour. At 24 px the strip is about 3 × 5 px, legible in both themes; on hover or focus the rows turn to ink. The rail stays when ⌘B hides the panel, so the mark stays too. Freed top left: nothing moves in; after the traffic lights come the sidebar toggle, Back and Forward, then the tabs start 28 px further left.', { col: t.fg })] });
    var hdr = X.sheet(t, { w: W1, h: 220, noTab: true, cap: 'Title bar and strip icons. Before (top two rows): today’s two bars, 13 px (title bar) and 12 px (strip buttons). After (bottom row): the one bar, 16 px everywhere, ink, 28 px targets', top: [titleBar(t, 'old', conns(t, 'old')), docStrip(t, 'old', docs(DOCS).slice(4, 7)), (function () { var b = oneBar(t, cp(LOC), { count: 4 }); b.s += 'margin-top: 16px;'; return b; })()], items: [] });
    var m = X.sheet(t, { w: W1, h: 360, noTab: true, cap: 'Measured and proposed', items: table(t, [['Where', 300], ['Today', 420], ['Proposed', 744]], [
      ['Activity rail', '15 px (Button default = size_4), stroke 1.25 px, ink; rail 40 px', '18 px, stroke 1.5 px; rail 44 px; front view ink + lapis edge, others muted (' + cr(t.mutedFg, t.chrome) + ')'],
      ['About Jnana (brand mark)', 'Title bar, top left, 15 px, full colour', 'Rail foot, 24 px in 36 px (larger than the 18 px rail icons: the app’s signature); rows muted at rest, ink on hover; the blue strip always full lapis'],
      ['Title bar: sidebar, back, forward, gear', 'small ghost = 13.1 px', '16 px, ink; forward at 45 % when there is nowhere to go'],
      ['Strip: +, New terminal, details', 'xsmall = 12 px', '16 px in 28 px targets; New terminal moves into + ▾'],
      ['Agent panel row icons', 'xsmall 12 px', 'Unchanged here (phase 20 owns it); listed for a later pass'],
      ['The rule', 'Sizes vary 11–15 px by button size', 'Chrome icons 16 px, the rail 18 px; never under 14 px for anything you click']
    ]) });
    return { kicker: 'Phase 21 · other icons', title: 'The rest of the chrome at the tabs’ scale', sub: 'The same complaint applies outside the tabs: the rail and the title bar draw 12–15 px icons. One rule: 16 px in the chrome, 18 px on the rail.', frames: [rb, ra, zr('old'), zr('new'), ab, hdr, m] };
  };

  /* ---------- AI: the app icon ---------- */
  function rr(x, y, w, h, r) { return 'M' + (x + r) + ' ' + y + 'h' + (w - 2 * r) + 'a' + r + ' ' + r + ' 0 0 1 ' + r + ' ' + r + 'v' + (h - 2 * r) + 'a' + r + ' ' + r + ' 0 0 1 -' + r + ' ' + r + 'h-' + (w - 2 * r) + 'a' + r + ' ' + r + ' 0 0 1 -' + r + ' -' + r + 'v-' + (h - 2 * r) + 'a' + r + ' ' + r + ' 0 0 1 ' + r + ' -' + r + 'z'; }
  function scale(d, k, cx, cy) { return d.replace(/(-?\d+(?:\.\d+)?) (-?\d+(?:\.\d+)?)/g, function (m, a, b) { return (cx + (parseFloat(a) - cx) * k).toFixed(2) + ' ' + (cy + (parseFloat(b) - cy) * k).toFixed(2); }); }
  /* v: { tile, edge, ink, lit, k (glyph scale), thick (stroke in 1024 units), shadow } */
  function appIcon(v, size) {
    var paths = [{ d: rr(100, 100, 824, 824, 185), f: v.tile, st: v.edge || 'none', sw: v.edge ? 2 : 0 }];
    MK.forEach(function (p) { var lit = p[0] === '#2D56C8'; var col = lit ? v.lit : v.ink; paths.push({ d: scale(p[1], v.k || 1, 512, 506), f: col, st: v.thick ? col : 'none', sw: v.thick || 0 }); });
    return { t: '', s: 'display: inline-block; flex: none; width: ' + size + 'px; height: ' + size + 'px;' + (v.shadow ? 'filter: drop-shadow(0 ' + Math.max(0.5, size / 64) + 'px ' + Math.max(0.6, size / 40) + 'px rgba(0,0,0,0.28));' : ''), svg: true, vb: '0 0 1024 1024', paths: paths };
  }
  var NOW_L = { tile: '#F7F7F4', edge: '#DADAD2', ink: '#1E222B', lit: '#2D56C8' };
  var NOW_D = { tile: '#17191E', edge: '#2C3039', ink: '#E4E2DC', lit: '#7D9BF0' };
  var DIR = [
    ['A · Ink tile', 'The paper-and-ink of the app turned round: an ink tile (#1E222B), the rows in paper, the found row in light lapis. Glyph to 64 % of the tile (today 48 %), the Dock shadow. One icon for both Docks.', { tile: '#1E222B', ink: '#EFEDE7', lit: '#8EA9F5', k: 1.32, shadow: true }],
    ['B · Deep lapis tile', 'A deep lapis tile (#142554), rows in paper, the signature strip in bright lapis (#7D9BF0, the dark theme’s primary), so the strip stays blue and still the only colour change. Loudest on both Docks.', { tile: '#142554', ink: '#F7F7F4', lit: '#7D9BF0', k: 1.32, shadow: true }],
    ['C · Paper tile, small-size cut', 'Keeps today’s paper tile but adds what it lacks: a Rule-coloured 6 px edge, the shadow, the glyph at 66 % with rows thickened by 22 units so seams close to a hairline at 16–32 px. Needs the brand rule “one drawing at every size” relaxed for ≤ 32 px.', { tile: '#F7F7F4', edge: '#C9C9C0', ink: '#1E222B', lit: '#2D56C8', k: 1.36, thick: 22, shadow: true }]
  ];
  MAKE.appicon = function (t) {
    var sizes = [16, 32, 64, 128, 512];
    var dock = function (v, bg, label, sz) {
      return { s: 'padding: 18px 20px; background: ' + bg + '; display: flex; align-items: flex-end; gap: 28px;', ms: 'display: none;', m: [], bs: 'display: flex; align-items: flex-end; gap: 28px;',
        rows: (sz || sizes).map(function (s) { return row([appIcon(v, s)], [], 'display: flex; align-items: flex-end;', '', 'gap: 0; flex-direction: column; align-items: center;'); }).concat([row([S(label, 'font: 500 12px/18px ' + t.sans + '; color: ' + (bg === '#2A2A2D' ? '#B8B8BC' : '#55555A') + ';')], [], '', '', 'align-self: flex-end;')]) };
    };
    var LIGHT = '#E9E9EC', DARK = '#2A2A2D';
    var now = X.sheet(t, { w: W1, h: 1240, noTab: true, cap: 'Today: brand/icons/macos/jnana-macos.svg (light Dock) and jnana-macos-dark.svg (dark Dock) at 16, 32, 64, 128 and 512 px', items: [dock(NOW_L, LIGHT, 'Light Dock'), dock(NOW_D, DARK, 'Dark Dock')] });
    var why = X.sheet(t, { w: W1, h: 300, noTab: true, cap: 'Why it reads faint', items: table(t, [['', 260], ['Measured', 1204]], [
      ['Tile on the light Dock', 'Paper #F7F7F4 on a light Dock: ' + cr('#F7F7F4', LIGHT) + '. The tile has no shape there; its 2-unit edge is 0.06 px at 32 px.'],
      ['Glyph in its tile', 'The cube spans 394 of 824 units: 48 % of the tile. Most macOS app glyphs fill 60–70 %.'],
      ['Rows at small sizes', 'Each row is 55 units thick: 1.7 px at 32 px, 0.9 px at 16 px; the 6-unit seams vanish into grey.'],
      ['The found row', '88 × 55 units of lapis: under 3 px at 32 px, so the brand’s one colour is lost first.'],
      ['Depth', 'No shadow and no tile shading: macOS icons sit on a soft shadow; this one lies flat in the Dock.']
    ]) });
    var dirs = DIR.map(function (d) {
      return X.sheet(t, { w: W1, h: 470, noTab: true, cap: (d[0].indexOf('A ·') === 0 ? 'CHOSEN (the user, 14 Dec 2026) · ' : 'Not taken (alternative) · ') + d[0] + ' — ' + d[1], items: [dock(d[2], LIGHT, 'Light Dock', [16, 32, 64, 128, 256]), dock(d[2], DARK, 'Dark Dock', [16, 32, 64, 128])] });
    });
    var side = X.sheet(t, { w: W1, h: 230, noTab: true, cap: 'Before and after at 32 px, the size that matters (Dock default 48 at 1×, Finder lists 16–32)', items: [{ s: 'padding: 18px 20px; display: flex; gap: 40px; align-items: center; background: ' + LIGHT + ';', ms: 'display: none;', m: [], bs: 'display: flex; gap: 40px;',
      rows: [NOW_L].concat(DIR.map(function (d) { return d[2]; })).map(function (v, i) { return row([appIcon(v, 32), appIcon(v, 48)], [S(['Today', 'A', 'B', 'C'][i], 'font: 500 12px/18px ' + t.sans + '; color: #55555A;')], 'display: flex; gap: 14px; align-items: center;', '', 'gap: 12px; align-items: center;'); }) },
      { s: 'padding: 18px 20px; display: flex; gap: 40px; align-items: center; background: ' + DARK + ';', ms: 'display: none;', m: [], bs: 'display: flex; gap: 40px;',
      rows: [NOW_D].concat(DIR.map(function (d) { return d[2]; })).map(function (v, i) { return row([appIcon(v, 32), appIcon(v, 48)], [S(['Today', 'A', 'B', 'C'][i], 'font: 500 12px/18px ' + t.sans + '; color: #B8B8BC;')], 'display: flex; gap: 14px; align-items: center;', '', 'gap: 12px; align-items: center;'); }) }] });
    return { kicker: 'Phase 21 · app icon · A chosen', title: 'The Dock icon: today, why it is faint, three directions; A chosen', sub: 'All three keep Jnana’s mark (a found row) and its signature blue strip, as the rail’s About mark does; none borrows another app’s icon. Tile: the macOS 824-unit rounded square on the 1024 grid, glyph inside the safe area. A recommended: it reads at 16 px on both Docks and needs no brand-rule change.', frames: [now, why, side].concat(dirs) };
  };


  /* ---------- GL: one rule for every icon (the user, 14 Dec: "All icons used in the app are bare icons, except for the agent icon.
     It is boxed in.") ---------- */
  /* Today's marks as agent_mark.rs draws them: a 16 px tile (square, radius 3, lapis border at 35/30 %, lapis fill at 8/6 %; You round,
     border, muted fill) holding the glyph at 11.25 px. */
  function boxed(t, kind) {
    var you = kind === 'you', a = t.dark;
    return ico(you ? 'user' : 'bot', 11.25, you ? t.fg : t.primary, { s: 'padding: 1.375px; border: 1px solid ' + (you ? t.border : J.alpha(t.primary, a ? 0.35 : 0.3)) + '; background: ' + (you ? t.muted : J.alpha(t.primary, a ? 0.08 : 0.06)) + '; border-radius: ' + (you ? '50%' : '3px') + '; margin-right: 6px;' });
  }
  function bare(t, kind, size) { return ico(kind === 'you' ? 'user' : 'bot', size || 16, kind === 'you' ? t.fg : t.primary, { s: 'margin-right: 6px;' }); }
  function who(t, kind, v, name) {
    var nm = kind === 'you' ? 'You' : (name || 'Qa20Bot');
    var col = kind === 'you' ? t.fg : (v === 'new' ? t.primary : t.fg);
    return [v === 'new' ? bare(t, kind) : boxed(t, kind), S(nm, c(col, 'font: 600 13px/20px ' + t.sans + ';'))];
  }
  function strip(t, spans, o) { o = o || {}; return { s: 'padding: ' + (o.pad || '10px 20px') + ';' + (o.bg ? 'background: ' + o.bg + ';' : '') + (o.rule ? 'border-top: 1px solid ' + t.border + ';' : ''), ms: 'display: none;', m: [], bs: '', rows: [row(spans, o.r || [], 'display: flex; align-items: center;' + (o.ls || ''), '', 'align-items: center;')] }; }
  function label(t, text) { return S(text, c(t.mutedFg, 'display: inline-block; flex: none; width: 92px; font: 500 12px/20px ' + t.sans + ';')); }
  MAKE.glyphs = function (t) {
    var LOC = [
      ['Terminal margin, agent block', 'terminal/src/tab/view.rs:1771 → AgentDetails (Mark) → AgentMark', 'boxed'],
      ['Terminal margin, your block', 'terminal/src/tab/view.rs:1717 → YouMark', 'circled'],
      ['Terminal notes · commit wait', 'terminal/src/tab/view.rs:669, :1002 → AgentMark', 'boxed'],
      ['Terminal strip · “About Qa20Bot”', 'view.rs:2197 (strip), agent_details.rs:336 (popover head)', 'boxed'],
      ['Agent panel rows', 'app/src/workspace/agent_ui.rs:808 (agent), :809 (You), ui/system/event_row.rs:333', 'boxed · circled'],
      ['Agent panel run heads', 'agent_ui.rs:1020, ui/system/rail_head.rs:60', 'boxed'],
      ['Status bar pill', 'app/src/workspace/agent_status_ui.rs:494–496, agents/mod.rs:1843', 'boxed, in a tinted pill'],
      ['Query and table agent strips', 'query/src/tab/agent_ui.rs:378, table_query/agent.rs:352', 'boxed'],
      ['Legend', 'ui/system/legend.rs:38', 'boxed'],
      ['Tab “Qa20Bot · Terminal 5”', 'app/src/workspace.rs:1962 (connection tab), inner tab icon', 'bare already, 11.25 px'],
      ['Activity rail, tab kinds, title bar', 'workspace.rs:2783–2830, :2349; Button icons', 'bare (11–15 px)']
    ];
    var srcLine = function (k) { return k.indexOf('bare') === 0 ? t.green : k.indexOf('circled') === 0 ? t.ochre : t.red; };
    var inv = X.sheet(t, { w: W1, h: 470, noTab: true, cap: 'Where the agent mark (and You) sit in a container today, from the code', items: table(t, [['Where', 330], ['Code', 760], ['Today', 374]], LOC.map(function (r) { return [r[0], r[1], [S(r[2], c(srcLine(r[2]), 'font: 500 13px/20px ' + t.sans + ';'))]]; })) });
    var src = X.sheet(t, { w: W1, h: 200, noTab: true, cap: 'Where the box comes from: crates/ui/src/system/agent_mark.rs', items: [
      para(t, 'AgentMark: a 16 px (size_4) square, corner radius × 0.5, a 1 px border in Tone::Agent.line (lapis at 35 % dark, 30 % light), filled with Tone::Agent.faint (lapis at 8 % / 6 %), and inside it the Bot glyph at xsmall = 11.25 px in lapis. One component, so every place above changes at once.', { pad: '14px 20px 6px', col: t.fg }),
      para(t, 'YouMark: the same 16 px, but round (rounded_full), a 1 px border in theme.border, filled with theme.muted, and the User glyph at 11.25 px in ink. The user named the agent’s box; You is in a container too, so the two are consistent with each other but with nothing else in the app.', { col: t.fg }),
      para(t, 'Everything else is bare: the rail’s 15 px icons, the tabs’ 11.25 px kinds, the title bar’s 13 px buttons. The box also shrinks the glyph: the bot is drawn at 11.25 px to fit a 16 px tile, so it is the faintest icon of all.', { col: t.fg })] });
    var lineup = function (v) {
      var sp = [label(t, v === 'new' ? 'Proposed' : 'Today')];
      var rail = v === 'new' ? 18 : 15, kind = v === 'new' ? 16 : 11.25;
      [['plug', rail, t.fg], ['database', rail, t.fg], ['file-text', rail, t.fg], ['bot', rail, t.primary]].forEach(function (x) { sp.push(ico(x[0], x[1], x[2], { s: 'margin-right: 12px;' })); });
      sp.push(S('rail', c(t.mutedFg, 'font: 400 12px/20px ' + t.sans + '; margin-right: 28px;')));
      ['square-terminal', 'file-code', 'table'].forEach(function (n) { sp.push(ico(n, kind, v === 'new' ? t.fg : t.mutedFg, { s: 'margin-right: 12px;' })); });
      sp.push(S('tab kinds', c(t.mutedFg, 'font: 400 12px/20px ' + t.sans + '; margin-right: 28px;')));
      sp.push(v === 'new' ? bare(t, 'you') : boxed(t, 'you'), S('You', c(t.mutedFg, 'font: 400 12px/20px ' + t.sans + '; margin-right: 22px;')));
      sp.push(v === 'new' ? bare(t, 'agent') : boxed(t, 'agent'), S('Agent', c(t.mutedFg, 'font: 400 12px/20px ' + t.sans + ';')));
      return sp;
    };
    var lu = X.sheet(t, { w: W1, h: 250, noTab: true, cap: 'Side by side at 1× and 2×: the rail, tab kinds, You and the agent, today and proposed', items: [strip(t, lineup('old'), { pad: '14px 20px 8px' }), strip(t, lineup('new'), { pad: '8px 20px 12px' }),
      (function () { var it = strip(t, lineup('old').slice(1), { pad: '10px 20px', rule: true }); it.rows[0].s += 'zoom: 2;'; return it; })(), (function () { var it = strip(t, lineup('new').slice(1), { pad: '10px 20px' }); it.rows[0].s += 'zoom: 2;'; return it; })()] });
    /* side by side: before / after in four places */
    var place = function (title, before, after) {
      var z2 = function (sp, lab) { var it = strip(t, [label(t, lab)].concat(sp), { pad: '8px 20px' }); it.rows[0].s += 'zoom: 2;'; it.s += 'overflow: hidden;'; return it; };
      var cl = function (list) { return list.map(function (x) { var y = Object.assign({}, x); if (y.inner) y.inner = Object.assign({}, y.inner); return y; }); };
      return X.sheet(t, { w: W2, h: 300, noTab: true, cap: title, items: [strip(t, [label(t, 'Before')].concat(before), { pad: '14px 20px 8px' }), strip(t, [label(t, 'After')].concat(after), { pad: '8px 20px 12px' }),
        z2(cl(before), 'Before 2×'), z2(cl(after), 'After 2×')] });
    };
    var time = function (s) { return S(s, c(t.mutedFg, 'font: 400 12px/18px ' + t.sans + '; margin-left: 14px;')); };
    var tabRow = function (v, o) { return tab(t, Object.assign({ v: v, kind: 'terminal', title: 'Qa20Bot · Terminal 5', active: true }, o)); };
    var pill = function (v) {
      var sp = v === 'new' ? [bare(t, 'agent'), S('Qa20Bot', c(t.primary, 'font: 600 12px/22px ' + t.sans + ';')), S(' · idle on postgres on localhost', c(t.mutedFg, 'font: 400 12px/22px ' + t.sans + ';'))]
        : [boxed(t, 'agent'), S('Qa20Bot · idle on postgres on localhost', c(t.primary, 'font: 400 12px/22px ' + t.sans + ';'))];
      if (v !== 'new') { sp[0].s += 'margin-left: 6px;'; sp[sp.length - 1].s += 'padding-right: 8px;'; }
      return [{ t: '', s: 'display: inline-flex; align-items: center; height: 22px; border-radius: 5px;' + (v !== 'new' ? 'background: ' + J.alpha(t.primary, t.dark ? 0.08 : 0.06) + '; border: 1px solid ' + J.alpha(t.primary, t.dark ? 0.35 : 0.3) + ';' : '') }].slice(0, 0).concat(v !== 'new' ? [S('', 'display: inline-block; width: 0;')] : []).concat(sp.map(function (x, i) { if (v !== 'new') x.s += 'background: ' + J.alpha(t.primary, t.dark ? 0.08 : 0.06) + '; height: 22px; display: inline-flex; align-items: center;' + (i === 0 ? 'border-radius: 5px 0 0 5px; padding-left: 6px; margin-left: 0;' : '') + (i === sp.length - 1 ? 'border-radius: 0 5px 5px 0;' : ''); return x; }));
    };
    var p1 = place('In the terminal margin: who ran it', who(t, 'agent', 'old').concat([time('23:28:13')]), who(t, 'agent', 'new').concat([time('23:28:13')]));
    var p1b = place('…and your block beside it', who(t, 'you', 'old').concat([time('23:27:51')]), who(t, 'you', 'new').concat([time('23:27:51')]));
    var p2 = place('In the Agent panel: a row and a run head', who(t, 'agent', 'old').concat([S('Check build 5: Running', c(t.fg, 'font: 400 13px/20px ' + t.sans + '; margin-left: 10px;'))]), who(t, 'agent', 'new').concat([S('Check build 5: Running', c(t.fg, 'font: 400 13px/20px ' + t.sans + '; margin-left: 10px;'))]));
    var p3 = place('On the tab', [row(tabRow('old', { agent: true }), [], 'display: flex; height: 32px;', '', 'gap: 0; background: ' + t.chrome + ';')].map(function (r) { return { t: '', s: 'display: inline-flex;', inner: null }; }).slice(0, 0).concat(tabRow('old', { agent: true })), tabRow('new', { agent: true }));
    var p4 = place('In the status bar', pill('old'), pill('new'));
    /* at a glance, 12 to 16 px */
    var sizes = [12, 14, 16];
    var glance = function (bgc, nm) {
      var sp = [label(t, nm)];
      sizes.forEach(function (z) { sp.push(ico('bot', z, t.primary, { s: 'margin-right: 8px;' }), ico('user', z, t.fg, { s: 'margin-right: 22px;' })); });
      sp.push(S('Bot ' + cr(t.primary, bgc) + ' · You ' + cr(t.fg, bgc), c(t.mutedFg, 'font: 400 12px/20px ' + t.sans + '; margin-left: 10px;')));
      return strip(t, sp, { bg: bgc, pad: '14px 20px' });
    };
    var g = X.sheet(t, { w: W2, h: 380, noTab: true, cap: 'Agent vs You, bare, at 12, 14 and 16 px', items: [glance(t.bg, 'Page'), glance(t.chrome, 'Strip'), (function () { var it = glance(t.bg, '2×'); it.rows[0].s += 'zoom: 2;'; it.rows[0].l.pop(); return it; })(), para(t, 'They part three ways at once, none of them a container: the shape (a square head with an antenna and eyes vs a round head and shoulders), the colour (lapis vs ink) and the name beside it (Qa20Bot in lapis 600, You in ink 600). Even at 12 px the antenna and the round head are distinct; in greyscale shape and name still part them.', { pad: '10px 20px 12px', col: t.fg })] });
    var rule = X.sheet(t, { w: W2, h: 380, noTab: true, cap: 'The rule for every icon', items: [
      para(t, '1. Bare glyphs. No tile, ring, circle or tinted square behind an icon.\n2. One drawing: Lucide on its 24 grid, stroke 2, so 1.33 px at 16 px; never scaled down to fit a box.\n3. One optical size per place: 16 px in rows, strips, tabs and the status bar; 18 px on the rail; never under 14 px for anything you click or read as a name.\n4. Meaning by colour and weight only: lapis = agent, ink = you and the front, muted = the rest, ochre, red, steel blue as approved. The name beside a mark carries 600.\n5. Containers belong to controls (a button’s hover fill, a chip that opens a menu), never to an icon.', { pad: '14px 20px 10px', col: t.fg })] });
    var EXC = [
      ['App icon tile', 'brand/icons/macos', 'Keep: macOS wants the tile (AI board)'],
      ['AllowChip (“Claude Code: edits”)', 'ui/system/allow_chip.rs:92–94', 'Keep the chip (a menu button), drop its agent fill: border only, bare icon'],
      ['“isn’t connected” power disc', 'app/src/workspace/restore_ui.rs:567–573', 'Change: a bare 32 px power glyph in danger, no tinted circle'],
      ['Empty states’ icon tile', 'gpui-component empty.rs:217 (EmptyMedia Icon: 32 px muted rounded square)', 'Change: bare 24 px muted glyph (empty_state.rs:68 already does it in its small form)'],
      ['Error callout, Oracle advice', 'history/src/render.rs:945, connections/src/dialog/render.rs:1338', 'Keep: panels around text, not around an icon'],
      ['Status dots, ○ Uncommitted, Waiting bars', 'StatusMark, term marks', 'Keep: they are marks, not containers'],
      ['The mockups’ own agent face', 'phase 18 and 20 lib/term.js mark()', 'Change both canvases together once this is approved (term.js stays identical across them)']
    ];
    var ex = X.sheet(t, { w: W1, h: 420, noTab: true, cap: 'Other boxed or circled icons: keep or change', items: table(t, [['What', 330], ['Code', 560], ['Call', 574]], EXC) });
    return { kicker: 'Phase 21 · icon consistency', title: 'Every icon bare, the agent included', sub: 'The agent mark is the one icon in a box (and You the one in a circle). Proposed: one rule for every icon. The agent still stands apart from You by its own glyph, the lapis it already uses and its name, not by a container.', frames: [inv, src, lu, p1, p1b, p2, p3, p4, g, rule, ex] };
  };

  /* ---------- numbering ---------- */
  var CODE = { plan: 'PL', inventory: 'IN', proposal: 'PR', kinds: 'KD', behaviour: 'BH', panels: 'PN', states: 'ST', line2: 'LN', entry: 'EP', icons: 'IC', glyphs: 'GL', appicon: 'AI' };
  var H = {panels: 5730, plan: 1540, inventory: 1380, proposal: 3570, kinds: 3140, behaviour: 3270, states: 2820, line2: 3080, entry: 2510, icons: 1900, glyphs: 3430, appicon: 3850};
  function numbered(name, b) {
    (b.frames || []).forEach(function (f, i) { f.cap = CODE[name] + (i + 1) + (f.cap ? '  ·  ' + f.cap : ''); if (f.capS) f.capS = f.capS.replace('display: none;', ''); });
    return b;
  }
  /* ---------- PN: the full window with each left panel open (the user 14 Dec: "there are no views with the connection panel,
     agent panel or file panel open at all"). One bar, the header, the rail with About at its foot, the status bar. ---------- */
  MAKE.panels = function (t) {
    var Y = t.syn || { kw: t.primary, kwW: 600, tbl: t.fg, tblW: 600, str: t.fg, num: t.fg, com: t.mutedFg };
    var MONO = 'font: 400 12.5px/21px ' + t.mono + '; white-space: pre;';
    var sql = function (parts) { return row(parts.map(function (p) { var k = p[1] || 'id', col = k === 'kw' ? Y.kw : k === 'tbl' ? Y.tbl : k === 'str' ? Y.str : k === 'num' ? Y.num : k === 'com' ? Y.com : k === 'mut' ? t.mutedFg : k === 'ochre' ? t.ochre : t.fg; return S(p[0], c(col, MONO + (k === 'kw' ? 'font-weight: ' + Y.kwW + ';' : k === 'tbl' ? 'font-weight: ' + (Y.tblW || 600) + ';' : k === 'com' ? 'font-style: italic;' : ''))); }), [], 'display: flex;', 'display: none;', 'gap: 0;'); };
    var m12 = 'font: 400 12px/18px ' + t.sans + ';';
    var lab = function (x, r) { return row([S(x.toUpperCase(), c(t.mutedFg, 'font: 500 11px/16px ' + t.sans + '; letter-spacing: 0.04em;'))], r || [], 'display: flex; align-items: center;', 'display: flex; align-items: center;', 'align-items: center; padding: 12px 12px 6px 14px;'); };
    var it = function (icon, col, label, o) {
      o = o || {};
      var L = [];
      if (o.chev !== undefined) L.push(ico(o.chev ? 'chevron-down' : 'chevron-right', 12, t.mutedFg, { s: 'margin-right: 4px;' }));
      if (icon) L.push(ico(icon, o.isz || 14, col, { s: 'margin-right: 8px;' }));
      L.push(S(label, c(o.dim ? t.mutedFg : t.fg, 'font: ' + (o.b ? 600 : 400) + ' 13px/' + (o.lh || 26) + 'px ' + t.sans + '; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0;')));
      if (o.word) L.push(S(o.word[0], c(o.word[1], 'font: 500 12px/26px ' + t.sans + '; margin-left: 6px; flex: none;')));
      return row(L, o.right || [], 'display: flex; align-items: center; overflow: hidden; min-width: 0;', 'display: flex; align-items: center; gap: 6px; flex: none;', 'align-items: center; padding: 0 12px 0 ' + (14 + (o.ind || 0) * 16) + 'px; margin: 0 6px; border-radius: 6px;' + (o.sel ? 'background: ' + t.sel + ';' : o.hover ? 'background: ' + (t.dark ? '#262A32' : '#E2E2DB') + ';' : '') + (o.lh ? 'padding-top: 3px; padding-bottom: 3px;' : ''));
    };
    var mut = function (x) { return S(x, c(t.mutedFg, m12)); };
    var kbd = function (x) { return S(x, c(t.mutedFg, m12)); };
    var chk = function () { return ico('check', 14, t.primary, { sw: 2.5 }); };
    var sb = function (l, r) { return { l: [S(l, c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))], r: r || [] }; };
    var sbWait = function (who) { var pb = X.pause(t); return [pb, S(who, c(t.ochre, 'font: 500 12px/24px ' + t.sans + ';'))]; };
    /* the tabs: pinned scratch, two terminals, a query, a table (mixed kinds, with hues) */
    var MIX = function (active, extra) {
      var l = [{ kind: 'scratch', title: 'localhost scratch', close: 'none', iconOnly: true }, { kind: 'terminal', title: 'Terminal', state: 'open' }, { kind: 'terminal', title: 'Qa20Bot · Terminal 5', agent: true, state: 'wait' }, { kind: 'query', title: 'Late refunds' }, { kind: 'table', title: 'orders' }].concat(extra || []);
      return l.map(function (x, i) { var y = Object.assign({}, x); if (i === active) y.active = true; return y; });
    };
    var PGSB = 'PostgreSQL 16.16 · postgres on localhost · public';

    /* PN1 Connections */
    var connList = function (cur, o) {
      o = o || {};
      var pg = PG(t), dim = J.alpha(PG(t), 0.5);
      var rL = cur === 'local' ? [ring(t), bars(t), chk()] : [ring(t), bars(t)];
      var rP = cur === 'prod' ? [chk()] : [o.hoverProd ? kbd('⌃⌘2') : S('', '')];
      return [lab('Connections', [ib(t, 'plus', { size: 14, box: 22 })]),
        row([S('Connected', c(t.mutedFg, m12))], [], '', '', 'padding: 2px 14px 2px 14px;'),
        it('postgres', pg, 'postgres on localhost', { sel: cur === 'local', b: cur === 'local', right: rL }),
        it('postgres', pg, 'shop-prod', { sel: cur === 'prod', b: cur === 'prod', hover: o.hoverProd, word: ['Production', t.red], right: rP }),
        it('postgres', pg, 'staging-db', { word: ['Staging', t.ochre] }),
        row([S('Not connected', c(t.mutedFg, m12))], [], '', '', 'padding: 10px 14px 2px 14px;'),
        it('postgres', dim, 'analytics replica', { dim: true }),
        it('postgres', dim, 'billing (read only)', { dim: true, right: [ico('lock', 12, t.mutedFg)] }),
        it('plus', t.mutedFg, 'New connection…', { dim: true, right: [kbd('⌘N')] })];
    };
    var lateSQL = [sql([['-- jnana: Late refunds', 'com']]), sql([['SELECT', 'kw'], [' r.id, r.order_id, r.amount, r.created_at']]), sql([['FROM', 'kw'], [' '], ['refunds', 'tbl'], [' r']]), sql([['WHERE', 'kw'], [' r.status = '], ["'pending'", 'str'], [' '], ['AND', 'kw'], [' r.created_at < now() - '], ["interval '7 days'", 'str'], [';']]), sql([[' ']]), sql([['14 rows · 38 ms', 'mut']])];
    var f1 = appWin(t, { h: 470, railSel: 0, status: sb(PGSB), cap: 'Connections panel open. The header stays the one place that names the current connection and its live state; the list below is every connection, the current one marked in place (selected fill, bold, ✓), never repeated as its own row. Each connected row carries its live marks (○ open transaction, Waiting bars), as the switcher does; tab counts stay in the switcher, so names fit. Click a row (or ⌃⌘1–9) to switch; the hovered row shows its shortcut', tabs: MIX(3), bar: { count: 5 }, st: { txn: true, agent: true }, panel: connList('local', { hoverProd: true }), body: lateSQL });
    var prodT = [{ kind: 'scratch', title: 'shop-prod scratch', close: 'none', iconOnly: true, c: 'prod' }, { kind: 'terminal', title: 'Terminal', c: 'prod', active: true }, { kind: 'query', title: 'Refunds by reason', c: 'prod' }, { kind: 'table', title: 'orders', c: 'prod', state: 'ro' }];
    var f2 = appWin(t, { h: 470, railSel: 0, status: { l: [S('PostgreSQL 16.16 · shop-prod · public', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))], r: sbWait('postgres on localhost: Qa20Bot waits for you') }, cap: 'Switching from the panel: one click on shop-prod. In the same frame the header turns to shop-prod (Production in red), the bar is replaced by shop-prod’s scratch and tabs (its last front tab restored) with the red Production lines, and the ✓ moves in the list. localhost stays connected: its row keeps ○ and the Waiting bars, the header says “1 other needs you”, the status bar names it', tabs: prodT, bar: { count: 4, prod: true }, conn: 'prod', st: { others: 1 }, panel: connList('prod'), body: [sql([['shop-prod=# ', 'mut'], ['SELECT', 'kw'], [' reason, count(*) '], ['FROM', 'kw'], [' '], ['refunds', 'tbl'], [' '], ['GROUP BY', 'kw'], [' 1;']]), sql([[' reason        | count', 'mut']]), sql([['---------------+-------', 'mut']]), sql([[' damaged       |   212']]), sql([[' late delivery |   148']]), sql([[' wrong size    |    97']]), sql([['(3 rows)', 'mut']])] });

    /* PN3 Database */
    var tree = [lab('Database', [ib(t, 'search', { size: 14, box: 22 })]),
      it('database', t.mutedFg, 'public', { chev: true }),
      it('folder-open', t.mutedFg, 'Tables  6', { chev: true, ind: 1 }),
      it('table', t.mutedFg, 'customers', { ind: 2 }), it('table', khue(t, 'table', true), 'orders', { ind: 2, sel: true, b: true }), it('table', t.mutedFg, 'order_items', { ind: 2 }), it('table', t.mutedFg, 'payments', { ind: 2 }), it('table', t.mutedFg, 'refunds', { ind: 2 }), it('table', t.mutedFg, 'jnana_tt', { ind: 2 }),
      it('folder', t.mutedFg, 'Views  2', { chev: false, ind: 1 }), it('folder', t.mutedFg, 'Functions  4', { chev: false, ind: 1 }),
      it('database', t.mutedFg, 'audit', { chev: false })];
    var grid = function () {
      var W = [70, 110, 110, 100, 190];
      var line = function (cells, head, sel) { return row(cells.map(function (x, i) { return S(x, c(head ? t.mutedFg : t.fg, 'flex: none; width: ' + W[i] + 'px; box-sizing: border-box; padding: 0 10px; font: ' + (head ? '500 12px/28px ' + t.sans : '400 12.5px/28px ' + t.mono) + ';' + (i === 3 ? 'text-align: right;' : ''))); }), [], 'display: flex;', 'display: none;', 'gap: 0; border-bottom: 1px solid ' + t.border + ';' + (head ? 'background: ' + t.chrome + ';' : '') + (sel ? 'background: ' + t.sel + ';' : '')); };
      return [line(['id', 'customer_id', 'status', 'total', 'created_at'], true), line(['10481', '4410', 'shipped', '86.40', '2026-12-14 09:12']), line(['10482', '3127', 'pending', '212.00', '2026-12-14 09:20'], false, true), line(['10483', '4410', 'refunded', '19.99', '2026-12-14 09:31']), line(['10484', '2288', 'shipped', '54.10', '2026-12-14 09:44']), line(['10485', '5012', 'pending', '130.75', '2026-12-14 10:02']), row([S('orders · 48,210 rows · sorted by id', c(t.mutedFg, m12 + 'padding-top: 10px;'))], [], '', '', '')];
    };
    var f3 = appWin(t, { h: 470, railSel: 1, status: sb(PGSB, [S('Row 2 of 48,210', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))]), cap: 'Database explorer open. The tree belongs to the header’s connection; the table open in the front tab is selected in the tree and its icon takes the table hue, the same as on its tab. Double-click a table: its grid tab (or ⌘⌥T, the picker)', tabs: MIX(4), bar: { count: 5 }, st: { txn: true, agent: true }, panel: tree, body: grid() });

    /* PN4 Scripts */
    var fhue = khue(t, 'file', true);
    var files = [lab('Scripts', [ib(t, 'plus', { size: 14, box: 22 })]), row([S('~/shop-sql', c(t.mutedFg, m12))], [], '', '', 'padding: 0 14px 6px;'),
      it('folder-open', t.mutedFg, 'fixes', { chev: true }),
      it('file-text', fhue, 'refund_backfill.sql', { ind: 1, sel: true, b: true, right: [S('', 'display: inline-block; width: 7px; height: 7px; border-radius: 50%; background: ' + t.fg + ';')] }),
      it('file-text', t.mutedFg, 'cleanup_tt.sql', { ind: 1 }),
      it('folder-open', t.mutedFg, 'reports', { chev: true }),
      it('file-text', fhue, 'orders_by_day.sql', { ind: 1 }), it('file-text', t.mutedFg, 'late_refunds.sql', { ind: 1 }), it('file-text', t.mutedFg, 'top_customers.sql', { ind: 1 }),
      it('folder', t.mutedFg, 'archive', { chev: false }),
      row([S('Files open in a tab show the file hue; the front one is selected; ● unsaved.', c(t.mutedFg, m12))], [], 'white-space: normal;', '', 'padding: 12px 14px; margin-top: 8px; border-top: 1px solid ' + t.border + ';')];
    var fileTabs = MIX(5, [{ kind: 'file', title: 'refund_backfill.sql', state: 'dirty' }, { kind: 'file', title: 'orders_by_day.sql' }]).filter(function (x) { return x.title !== 'Late refunds'; });
    var f4 = appWin(t, { h: 470, railSel: 2, status: sb(PGSB, [S('Ln 6, Col 31 · UTF-8', c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))]), cap: 'Scripts panel open: the folder of .sql files under the header. refund_backfill.sql is open as the front SQL-file tab (unsaved ●); a click on a file opens it or brings its tab forward, it never opens twice', tabs: fileTabs, bar: { count: 6 }, st: { txn: true, agent: true }, panel: files, body: [sql([['-- jnana: Backfill refund reasons', 'com']]), sql([['BEGIN', 'kw'], [';']]), sql([['UPDATE', 'kw'], [' '], ['refunds', 'tbl'], [' '], ['SET', 'kw'], [' reason = '], ["'late delivery'", 'str']]), sql([['WHERE', 'kw'], [' reason '], ['IS NULL', 'kw']]), sql([['  '], ['AND', 'kw'], [' order_id '], ['IN', 'kw'], [' ('], ['SELECT', 'kw'], [' id '], ['FROM', 'kw'], [' '], ['orders', 'tbl'], [' '], ['WHERE', 'kw'], [' shipped_at > promised_at);']]), sql([['COMMIT', 'kw'], [';']])] });

    /* PN5 Agent: the phase 20 Activity list */
    var ACT = function (o) {
      o = o || {};
      var P = 'padding: 8px 12px 8px 14px;', pr = 'font: 400 13px/20px ' + t.sans + ';';
      var ic = function (ch, col) { return S(ch, c(col, 'display: inline-block; width: 16.75px; font-weight: 600; flex: none; ' + m12)); };
      var bot = function () { return ico('bot', 14, t.primary, { s: 'margin-right: 6px;' }); };
      var you = function () { return ico('user', 14, t.fg, { s: 'margin-right: 6px;' }); };
      var code = function () { return X.codeMark(t, 14); };
      var head = function (who, title, at, l2, sel, first) { return { r: [row([who, S(title, c(t.fg, pr + 'font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0;'))], [S(at, c(t.mutedFg, m12 + 'font-variant-numeric: tabular-nums;'))], 'display: flex; align-items: center; overflow: hidden; min-width: 0;', 'flex: none;', 'align-items: center; ' + P + 'padding-bottom: 0;' + (first ? '' : 'border-top: 1px solid ' + t.border + ';') + (sel ? 'background: ' + t.sel + ';' : '')), row(l2, [], 'display: flex; align-items: center;', 'display: none;', 'padding: 0 12px 8px 34px;' + (sel ? 'background: ' + t.sel + ';' : ''))] }; };
      var step = function (n, title, st, o2) { o2 = o2 || {}; return row([S(String(n), c(t.mutedFg, m12 + 'width: 16px; flex: none; font-variant-numeric: tabular-nums;')), S(title, c(t.fg, pr + 'overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0;'))], st, 'display: flex; align-items: center; overflow: hidden; min-width: 0;', 'display: flex; align-items: center; flex: none;', 'align-items: center; padding: 3px 12px 3px ' + (o2.bar ? 31 : 34) + 'px;' + (o2.bar ? 'border-left: 3px solid ' + t.ochre + ';' : '') + (o2.sel ? 'background: ' + t.sel + ';' : '')); };
      var tm = function (x) { return S('◷ ' + x, c(TIME(t), m12 + 'font-variant-numeric: tabular-nums;')); };
      var open = function (w) { return o.narrow ? [ic('○', t.ochre)] : [ic('○', t.ochre), S(w || 'Uncommitted', c(t.ochre, m12 + 'font-weight: 500;'))]; };
      var wait = function () { var b = X.pause(t); b.s += 'margin-right: 6px;'; return o.narrow ? [b] : [b, S('Waiting for you', c(t.ochre, m12 + 'font-weight: 500;'))]; };
      var ok = function () { return [S('✓', c(t.green, m12 + 'font-weight: 600; letter-spacing: -4.5px;')), S('✓', c(t.primary, m12 + 'font-weight: 800; padding-right: 4px;'))]; };
      var spn = function () { var s = X.spinner(t, TIME(t)); s.s += 'margin-right: 6px;'; return s; };
      var rows = [];
      /* the agent header (phase 20): mark, name, status word; what it holds; filters */
      rows.push(row([ico('bot', 16, t.primary, { s: 'margin-right: 8px;' }), S('Qa20Bot', c(t.fg, pr + 'font-weight: 600;'))], o.running ? [spn(), S('Running', c(TIME(t), m12 + 'font-weight: 500;'))] : wait(), 'display: flex; align-items: center;', 'display: flex; align-items: center;', 'align-items: center; padding: 12px 12px 2px 14px;'));
      rows.push(row([S(o.narrow ? 'Terminal 5' : o.running ? 'Holds Terminal 5 · 14:02' : 'Holds Terminal 5 · a transaction', c(t.mutedFg, m12 + 'overflow: hidden; text-overflow: ellipsis; white-space: nowrap;'))], [S('Release…', c(t.primary, m12 + 'font-weight: 500;'))], 'display: flex; overflow: hidden; min-width: 0;', 'flex: none;', 'padding: 0 12px 8px 38px;'));
      var seg = function (x, on, n) { return S(x + (n ? ' ' : ''), c(on ? t.fg : t.mutedFg, m12 + 'font-weight: ' + (on ? 600 : 400) + '; padding: 2px 8px; border-radius: 5px;' + (on ? 'background: ' + (t.dark ? '#262A32' : '#E2E2DB') + ';' : ''))); };
      var fl = [seg('All', true), seg('Needs you', false)];
      if (!o.running) fl.push(S('1', c(t.ochre, m12 + 'font-weight: 600; margin: 0 6px 0 -4px;')));
      if (o.narrow) fl.push(ico('chevron-down', 12, t.mutedFg, { s: 'margin-left: 2px;' })); else fl.push(seg('Changes'), seg('Problems'));
      rows.push(row(fl, [], 'display: flex; align-items: center; gap: 2px;', 'display: none;', 'padding: 0 12px 8px 10px; border-bottom: 1px solid ' + t.border + ';'));
      if (o.running) {
        var h0 = head(code(), 'Orders by day, last 30', '14:21', [S('Run c86', c(t.mutedFg, m12 + 'margin-right: 12px;')), spn(), S('3.1 s', c(TIME(t), m12))], false, true);
        rows = rows.concat(h0.r, [step(1, 'Orders by day', [spn(), S('3.1 s', c(TIME(t), m12))])]);
      }
      var strip = [S('Run c85', c(t.mutedFg, m12 + 'margin-right: 12px;')), tm('0.2 s'), S('', 'display: inline-block; width: 8px;'), ic('○', t.ochre), o.running ? ic('✓', t.green) : bars(t)];
      var h1 = head(code(), 'Fix late refunds', '14:06', strip, false, !o.running);
      rows = rows.concat(h1.r);
      rows.push(step(1, 'Late refunds this week', [tm('0.21 s')]));
      rows.push(step(2, 'Update on refunds', open(), { bar: true }));
      if (o.running) rows.push(step(3, 'Commit', o.narrow ? [ic('✓', t.green)] : [ic('✓', t.green), S('Committed', c(t.green, m12 + 'font-weight: 500;'))], { bar: true }));
      else {
        rows.push(step(3, 'Commit', wait(), { bar: true, sel: true }));
        rows.push(row([S('Qa20Bot asks to commit the 14 rows it changed. Answer in Terminal 5.', c(t.fg, m12))], [], 'white-space: normal;', '', 'padding: 0 12px 6px 47px; border-left: 3px solid ' + t.ochre + '; background: ' + t.sel + ';'));
        rows.push(row([S('Show in Terminal 5  ↵', c(t.primary, m12 + 'font-weight: 500;'))], [], '', '', 'padding: 0 12px 8px 47px; border-left: 3px solid ' + t.ochre + '; background: ' + t.sel + ';'));
      }
      var h2 = head(you(), 'Refunds by reason', '13:58', [ok(), tm('0.4 s')]);
      var h3 = head(code(), 'Customers with two refunds', '13:41', [S('Run c84 · 3 steps', c(t.mutedFg, m12 + 'margin-right: 12px;')), ok()]);
      return rows.concat(h2.r, h3.r);
    };
    var term5 = [sql([['shop=# ', 'mut'], ['-- jnana: Update on refunds', 'com']]), sql([['shop=# ', 'mut'], ['UPDATE', 'kw'], [' '], ['refunds', 'tbl'], [' '], ['SET', 'kw'], [' status = '], ["'approved'", 'str']]), sql([['shop-# ', 'mut'], ['WHERE', 'kw'], [' status = '], ["'pending'", 'str'], [' '], ['AND', 'kw'], [' created_at < now() - '], ["interval '7 days'", 'str'], [';']]), sql([['UPDATE 14', 'mut']]), sql([['shop=*# ', 'ochre'], ['COMMIT', 'kw'], [';']]),
      row([(function () { var b = X.pause(t); b.s += 'margin-right: 8px;'; return b; })(), S('Qa20Bot waits for you: commit 14 changed rows in refunds?', c(t.fg, 'font: 500 13px/20px ' + t.sans + ';'))], [X.btn(t, 'Roll back'), X.btn(t, 'Commit', 'warning')], 'display: flex; align-items: center;', 'display: flex; gap: 8px;', 'align-items: center; margin-top: 12px; padding: 10px 12px; border: 1px solid ' + t.border + '; border-left: 3px solid ' + t.ochre + '; border-radius: 6px; max-width: 760px;')];
    var f5 = appWin(t, { h: 520, railSel: 3, status: { l: [S(PGSB, c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))], r: sbWait('Qa20Bot waits for you') }, cap: 'Agent panel open: the phase 20 Activity list under the header. The agent header (bare bot, name, Waiting for you; what it holds, Release…), the filters, then runs: a run head with its icon strip, its steps one level in, the write steps on the ochre transaction line (3 px), the waiting step selected with its one line of detail. The front tab is the agent’s terminal, its bare bot after the terminal glyph, Waiting bars in its state slot', tabs: MIX(2), bar: { count: 5 }, st: { txn: true, agent: true, wait: true }, panel: ACT(), body: term5 });

    /* PN6 Agent panel while another connection needs you */
    var sw = switcher(t, { cur: 'local', pos: 'left: 52px; top: 100px;', prodWait: true });
    var f6 = appWin(t, { h: 560, railSel: 3, status: { l: [S(PGSB, c(t.mutedFg, 'font: 400 12px/24px ' + t.sans + ';'))], r: sbWait('shop-prod: OpsBot waits for you') }, cap: 'Agent panel open while another connection needs you: here Qa20Bot is running, nothing waits; on shop-prod OpsBot waits. Header line 2 says “1 other needs you” (Waiting bars, ochre); the switcher (open from ▾) marks shop-prod’s row with the bars; the status bar names it. One click on the row, or on the status bar, switches and selects the waiting step', tabs: MIX(2).map(function (x) { var y = Object.assign({}, x); if (y.agent) y.state = 'run'; if (y.kind === 'terminal' && !y.agent) delete y.state; return y; }), bar: { count: 5 }, st: { agent: true, others: 1, open: true }, panel: ACT({ running: true }), body: term5.slice(0, 4), ov: [sw] });

    /* PN7–8 at the narrowest sidebar (12.5 rem = 188 px, workspace.rs:3762) */
    var nar = { narrow: true };
    var f7 = appWin(t, { w: W2, h: 470, panW: 188, railSel: 0, status: sb('PostgreSQL 16.16 · localhost'), cap: 'Narrowest sidebar (188 px = 12.5 rem, workspace.rs:3762), Connections. Below 220 px: the environment word shortens to Prod / Stg (same colour, never hidden), line 2 keeps the dot and “1 other” with the bars; list rows keep their marks, the name ellipsizes last-first', tabs: MIX(3).map(function (x) { var y = Object.assign({}, x); if (!y.active && y.kind !== 'scratch') y.iconOnly = true; return y; }), bar: { count: 5, compact: true }, conn: 'prod', st: Object.assign({ others: 1 }, nar), panel: [lab('Connections', [ib(t, 'plus', { size: 14, box: 22 })]), it('postgres', PG(t), 'postgres on localhost', { right: [ring(t), bars(t)] }), it('postgres', PG(t), 'shop-prod', { sel: true, b: true, word: ['Prod', t.red], right: [chk()] }), it('postgres', PG(t), 'staging-db', { word: ['Stg', t.ochre] })], body: lateSQL.slice(0, 4) });
    var f8 = appWin(t, { w: W2, h: 470, panW: 188, railSel: 3, status: sb('PostgreSQL 16.16 · localhost'), cap: 'Narrowest sidebar, Agent. Header line 2: “Txn open 2:14” (or “Waiting”) and “1 other”; the bot steps out of line 2 when both are there (the agent header holds it), else it stays without its name. Agent header: bot, name, bars. Filters fold to All, Needs you and a ▾. Steps keep their icons (○, bars, ✓) and drop the state words, which come back in the selected row’s detail. Titles ellipsize; marks and times never do', tabs: MIX(2).map(function (x) { var y = Object.assign({}, x); if (!y.active && y.kind !== 'scratch') y.iconOnly = true; return y; }), bar: { count: 5, compact: true }, st: Object.assign({ agent: true, txn: true, others: 1 }, nar), panel: ACT({ narrow: true }), body: term5.slice(0, 3) });

    /* PN9–12: macOS full screen (the user: "where the app is in full screen and the max window buttons are not visible") */
    var menuBar = { s: 'position: absolute; left: 0; right: 0; top: 0; height: 24px; box-sizing: border-box; padding: 0 14px; background: ' + (t.dark ? 'rgba(40,42,48,0.92)' : 'rgba(246,246,244,0.94)') + '; border-bottom: 1px solid ' + t.border + '; box-shadow: 0 4px 14px ' + J.alpha('#000000', t.dark ? 0.4 : 0.12) + '; z-index: 5; display: flex; align-items: center;',
      rows: [row(['Jnana', 'File', 'Edit', 'View', 'Connection', 'Query', 'Window', 'Help'].map(function (x, i) { return S(x, c(t.fg, 'font: ' + (i === 0 ? 700 : 400) + ' 13px/24px ' + t.sans + '; margin-right: 18px;')); }), [S('Mon 14 Dec  14:22', c(t.fg, 'font: 400 13px/24px ' + t.sans + ';'))], 'display: flex; align-items: center;', 'display: flex;', 'align-items: center; width: 100%;')] };
    var f9 = appWin(t, { h: 470, railSel: 1, status: sb(PGSB), cap: 'Full screen, panel open: no traffic lights and no inset for them. The bar starts 8 px from the edge, so the sidebar toggle sits on the rail’s centre line (x = 22 px, with the rail icons and About); Back, Forward, the pinned scratch and the tabs follow, 72 px further left than in a window (80 px inset today → 8 px). Rail with About Jnana at its foot, the header and the status bar are unchanged', tabs: MIX(3), bar: { count: 5, full: true }, st: { txn: true, agent: true }, body: lateSQL });
    var f10 = appWin(t, { w: W2, h: 380, status: sb(PGSB), cap: 'Full screen with the panel hidden (⌘B): the rail keeps the connection mark at its top and About at its foot; the rail’s engine mark, the sidebar toggle, the rail icons and About share one centre line (x = 22 px); the 72 px go to tabs', tabs: MIX(3), bar: { count: 5, full: true, compact: true, collapsed: true }, st: { txn: true, agent: true }, body: lateSQL.slice(0, 4) });
    var f11 = appWin(t, { w: W2, h: 380, status: sb(PGSB), cap: 'Pointer at the top edge: macOS slides the menu bar down over the tab bar (24 px, its own animation). It covers the bar only while the pointer is there and leaves on its own; the bar does not move or reflow under it, and no tab is hidden for good', tabs: MIX(3), bar: { count: 5, full: true, compact: true }, st: { txn: true, agent: true }, body: lateSQL.slice(0, 4), ov: [menuBar] });
    var cmpLab = function (x) { return row([S(x, c(t.mutedFg, 'font: 500 12px/20px ' + t.sans + ';'))], [], '', 'display: none;', 'padding: 12px 0 4px 2px;'); };
    var f12 = X.sheet(t, { w: W1, h: 300, noTab: true, cap: 'In and out of full screen, measured: the only thing that changes is the bar’s left inset, 80 px in a window (the traffic lights) and 8 px in full screen (the toggle’s centre on the rail’s centre line, x = 22 px), so everything from the sidebar toggle on moves 72 px in the same frame macOS finishes its own full-screen animation. No gap: today the 80 px stay reserved in full screen, an empty strip where the lights were (title_bar.rs keeps TITLE_BAR_LEFT_PADDING); the proposal reads the window’s full-screen state. No jump: the bar height (38 px), the rail, the header and the status bar do not change, so nothing below the bar moves', top: [cmpLab('Window: 80 px for the traffic lights'), oneBar(t, MIX(3), { count: 5 }), cmpLab('Full screen: 8 px, the same row 72 px to the left; the toggle centred over the rail (x = 22)'), oneBar(t, MIX(3), { count: 5, full: true }), cmpLab('Today in full screen (for contrast): the 80 px stay, empty'), (function () { var b = oneBar(t, MIX(3), { count: 5, full: true }); b.s = (b.s || '') + 'padding-left: 72px;'; return b; })()], items: [] });
    return { kicker: 'Phase 21 · the left panels · approved 14 Dec 2026', title: 'The full window with each left panel open', sub: 'Approved by the user on 14 Dec 2026, with the narrow-sidebar rules and full screen. Every rail panel: every rail panel: Connections, Database, Scripts, Agent; then macOS full screen. Same one bar (pinned scratch, kind hues), same two-line header, the rail with About Jnana at its foot, the status bar. Content from the shop database.', frames: [f1, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12] };
  };
  /* The builders, for canvases that extend this one (phase 21b: panel headers). */
  window.P21 = { ico: ico, ib: ib, tab: tab, oneBar: oneBar, headerRows: headerRows, appWin: appWin, PG: PG, TIME: TIME, khue: khue, CONNS: CONNS, WASH: WASH, heading: heading, para: para, table: table, menu: menu, gap: gap, ring: ring, bars: bars, spin: spin, W1: W1, W2: W2 };
  window.BOARDS = { make: function (name, t, opt) { var fn = MAKE[name]; if (!fn) throw new Error('No board ' + name); var b = fn(t, opt); b.h = H[name]; return numbered(name, b); }, names: Object.keys(CODE), H: H };
})();
