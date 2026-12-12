/* Jnana design system for mockups: the one source of tokens, tones and icons.
   Every component in this canvas reads from window.JN; copy this file with any component you reuse.
   Values mirror crates/ui/src/themes/jnana.json and crates/ui/src/tokens.rs. Dark first. */
(function () {
  var THEMES = {
    dark: {
      bg: '#17191E', chrome: '#1B1E24', muted: '#262A32', border: '#2C3039', faint: '#3A3F4A',
      fg: '#E4E2DC', mutedFg: '#9AA0AB', popover: '#1E2128', primary: '#7D9BF0', onPrimary: '#10131A',
      green: '#6CC3A9', ochre: '#E0AE5C', red: '#F07C72', info: '#7D9BF0', dark: true
    },
    light: {
      bg: '#F7F7F4', chrome: '#EFEFEA', muted: '#E5E5DF', border: '#DADAD2', faint: '#DADAD2',
      fg: '#1E222B', mutedFg: '#5B616C', popover: '#FBFBF9', primary: '#2D56C8', onPrimary: '#FFFFFF',
      green: '#2E8070', ochre: '#8F5A0D', red: '#B3362F', info: '#2D56C8', dark: false
    }
  };
  /* Token strengths: the only opacities a tone may use. */
  var STRENGTH = { tint: { dark: 0.16, light: 0.12 }, faint: { dark: 0.08, light: 0.06 }, line: { dark: 0.35, light: 0.30 } };
  function alpha(hex, a) {
    var h = hex.replace('#', '');
    return 'rgba(' + parseInt(h.slice(0, 2), 16) + ',' + parseInt(h.slice(2, 4), 16) + ',' + parseInt(h.slice(4, 6), 16) + ',' + a + ')';
  }
  function circ(cx, cy, r) { return 'M' + (cx - r) + ' ' + cy + 'a' + r + ' ' + r + ' 0 1 0 ' + (2 * r) + ' 0a' + r + ' ' + r + ' 0 1 0 ' + (-2 * r) + ' 0'; }
  var C = circ(12, 12, 10);
  /* Lucide paths, named as in gpui-kit IconName / Jnana AppIcon. */
  var ICONS = {
    terminal: ['M4 17l6-6-6-6', 'M12 19h8'],
    success: [C, 'm9 12 2 2 4-4'],
    error: [C, 'm15 9-6 6', 'm9 9 6 6'],
    warning: ['m21.7 18-8-14a2 2 0 0 0-3.4 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.7-3', 'M12 9v4', 'M12 17h.01'],
    info: [C, 'M12 16v-4', 'M12 8h.01'],
    agent: ['M12 8V4H8', 'M4 8h16v12H4z', 'M2 14h2', 'M20 14h2', 'M15 13v2', 'M9 13v2'],
    muted: [circ(12, 12, 4)],
    clock: [C, 'M12 6v6l4 2'],
    stop: [C, 'M9 9h6v6H9z'],
    ask: ['M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z', 'M9.5 8.2a2.5 2.5 0 1 1 3.4 2.4c-.6.3-.9.8-.9 1.4', 'M12 14.5h.01'],
    database: ['M4.5 5.5a7.5 2.8 0 1 0 15 0a7.5 2.8 0 1 0-15 0', 'M4.5 5.5v6.5c0 1.6 3.4 2.8 7.5 2.8s7.5-1.2 7.5-2.8V5.5', 'M4.5 12v6.5c0 1.6 3.4 2.8 7.5 2.8s7.5-1.2 7.5-2.8V12'],
    merge: [circ(18, 18, 3), circ(6, 6, 3), 'M6 21V9a9 9 0 0 0 9 9'],
    ban: [C, 'm4.9 4.9 14.2 14.2'],
    flask: ['M10 2v7.31', 'M14 9.3V2', 'M8.5 2h7', 'M14 9.3a6.5 6.5 0 1 1-4 0'],
    undo: ['M3 7v6h6', 'M21 17a9 9 0 0 0-9-9 9 9 0 0 0-6 2.3L3 13'],
    search: [circ(11, 11, 8), 'm21 21-4.3-4.3'],
    file: ['M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z', 'M14 2v4a2 2 0 0 0 2 2h4'],
    release: ['m19 5 3-3', 'm2 22 3-3', 'M6.3 20.3a2.4 2.4 0 0 0 3.4 0L12 18l-6-6-2.3 2.3a2.4 2.4 0 0 0 0 3.4Z', 'm18 12-6-6 2.3-2.3a2.4 2.4 0 0 1 3.4 0l2.6 2.6a2.4 2.4 0 0 1 0 3.4Z'],
    table: ['M3 3h18v18H3z', 'M3 9h18', 'M3 15h18', 'M12 3v18'],
    download: ['M12 15V3', 'M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4', 'm7 10 5 5 5-5'],
    power: ['M12 2v10', 'M18.4 6.6a9 9 0 1 1-12.77.04'],
    edit: ['M12 20h9', 'M16.4 3.6a2.1 2.1 0 1 1 3 3L7 19l-4 1 1-4Z'],
    plan: ['M3 3v18h18', 'M7 15l4-4 3 3 5-6'],
    eye: ['M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z', circ(12, 12, 3)],
    plug: ['M12 22v-5', 'M9 8V2', 'M15 8V2', 'M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z'],
    leave: ['M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4', 'm16 17 5-5-5-5', 'M21 12H9'],
    person: [circ(12, 8, 4), 'M4 21a8 8 0 0 1 16 0'],
    inbox: ['M22 12h-6l-2 3h-4l-2-3H2', 'M5.5 5.1 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.5-6.9A2 2 0 0 0 16.8 4H7.2a2 2 0 0 0-1.7 1.1z'],
    chevronRight: ['m9 18 6-6-6-6'],
    chevronDown: ['m6 9 6 6 6-6'],
    close: ['M18 6 6 18', 'm6 6 12 12'],
    braces: ['M8 3H7a2 2 0 0 0-2 2v5a2 2 0 0 1-2 2 2 2 0 0 1 2 2v5c0 1.1.9 2 2 2h1', 'M16 21h1a2 2 0 0 0 2-2v-5c0-1.1.9-2 2-2a2 2 0 0 1-2-2V5a2 2 0 0 0-2-2h-1'],
    message: ['M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z', 'M8 8h8', 'M8 12h5'],
    copy: ['M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H10a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2z', 'M4 16a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2'],
    link: ['M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71', 'M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71'],
    check: ['M20 6 9 17l-5-5'],
    settings: ['M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z', circ(12, 12, 3)],
    none: []
  };
  /* The one tone list. fg: text and icon; tint: background at the tint strength; faint and line: the agent's strip and box. */
  function tones(t) {
    var mode = t.dark ? 'dark' : 'light';
    function mk(fg, icon, opts) {
      opts = opts || {};
      return {
        fg: fg, icon: icon,
        tint: opts.tint || alpha(fg, STRENGTH.tint[mode]),
        faint: opts.faint || alpha(fg, STRENGTH.faint[mode]),
        line: opts.line || alpha(fg, STRENGTH.line[mode])
      };
    }
    return {
      muted: mk(t.mutedFg, 'muted', { tint: t.muted, faint: t.chrome, line: t.border }),
      normal: mk(t.fg, 'none', { tint: t.muted, faint: t.chrome, line: t.border }),
      success: mk(t.green, 'success'),
      warning: mk(t.ochre, 'warning'),
      danger: mk(t.red, 'error'),
      info: mk(t.info, 'info'),
      agent: mk(t.primary, 'agent')
    };
  }
  function theme(name) {
    var t = THEMES[name === 'light' ? 'light' : 'dark'];
    var out = {};
    for (var k in t) out[k] = t[k];
    out.tone = tones(t);
    out.sel = out.tone.agent.tint;
    out.sans = 'Inter, system-ui, sans-serif';
    out.mono = "'JetBrains Mono', ui-monospace, monospace";
    return out;
  }
  function icon(name) {
    var p = ICONS[name] || [];
    return { p0: p[0] || '', p1: p[1] || '', p2: p[2] || '', p3: p[3] || '', p4: p[4] || '', p5: p[5] || '' };
  }
  window.JN = { theme: theme, icon: icon, alpha: alpha, STRENGTH: STRENGTH, ICONS: ICONS, TONES: ['muted', 'normal', 'success', 'warning', 'danger', 'info', 'agent'] };
})();
