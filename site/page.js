// Jnana's product page and its download page. Both work without this file:
// every button is then a plain link, and the download page links the zip.
//
// What it adds: on a Mac, Download starts the zip on the download page; on
// another system it says that Jnana is for a Mac and offers the link instead.
{
  const mac = (navigator.userAgentData?.platform === 'macOS' || /Macintosh/.test(navigator.userAgent)) && navigator.maxTouchPoints < 2;
  document.documentElement.dataset.system = mac ? 'mac' : 'other';

  const flash = (button, words) => {
    const was = button.dataset.was ??= button.textContent;
    button.textContent = words;
    setTimeout(() => { button.textContent = was; }, 2000);
  };
  const copy = async (button, text) => {
    try {
      await navigator.clipboard.writeText(text);
      flash(button, 'Copied');
    } catch {
      flash(button, 'Couldn’t copy');
    }
  };

  // The small menu closes after a choice and on Esc.
  const menu = document.querySelector('.menu');
  menu?.addEventListener('click', (e) => { if (e.target.closest('a')) menu.open = false; });
  menu?.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape') return;
    menu.open = false;
    menu.querySelector('summary').focus();
  });

  for (const button of navigator.clipboard ? document.querySelectorAll('[data-copy]') : []) {
    button.hidden = false;
    button.addEventListener('click', () => copy(button, document.getElementById(button.dataset.copy).textContent));
  }

  // The home page: the button's words where the file is of no use.
  const get = document.getElementById('get');
  if (get && !mac) get.textContent = 'Get it for your Mac';

  // The download page. "#start" is set by the buttons alone, and taken away
  // at once, so that a reload or a way back never starts a second download.
  const zip = document.getElementById('zip');
  if (zip && mac && location.hash === '#start') {
    history.replaceState(null, '', location.pathname);
    document.documentElement.dataset.started = '';
    document.title = 'Jnana is downloading';
    const start = () => location.assign(zip.href);
    if (document.readyState === 'complete') start(); else addEventListener('load', start, { once: true });
  }

  const send = document.getElementById('send');
  send?.addEventListener('click', async () => {
    const url = new URL('./', location.href).href;
    if (!navigator.share) return copy(send, url);
    try { await navigator.share({ title: 'Jnana, an AI SQL client for the Mac', url }); } catch { /* closed again */ }
  });

  const soon = document.getElementById('soon');
  document.getElementById('donate')?.addEventListener('click', () => {
    soon.textContent = 'Not yet: donations open soon. Thank you for wanting to.';
  });
}
