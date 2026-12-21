// Exo's look inside pages: a thin, quiet scrollbar in place of the system one, and a page that
// paints no background of its own gets the one its colour scheme asks for (the view behind every
// page is black, so a plain page would otherwise show black under black text).
(() => {
  if (window.__exoLook) return;
  window.__exoLook = true;
  const css = `
/* A page's own scrollbar-color would switch Chromium back to the system bar with arrows. */
html, body { scrollbar-color: auto !important; }
::-webkit-scrollbar { width: 12px; height: 12px; background: transparent; }
::-webkit-scrollbar-track, ::-webkit-scrollbar-track-piece { background: transparent; }
::-webkit-scrollbar-thumb {
  background-color: rgba(140, 140, 140, 0.42);
  border: 4px solid transparent;
  border-radius: 12px;
  background-clip: padding-box;
  min-height: 36px;
  min-width: 36px;
}
::-webkit-scrollbar-thumb:hover { background-color: rgba(170, 170, 170, 0.62); border-width: 3px; }
::-webkit-scrollbar-thumb:active { background-color: rgba(200, 200, 200, 0.78); border-width: 3px; }
::-webkit-scrollbar-button, ::-webkit-scrollbar-corner { display: none; width: 0; height: 0; background: transparent; }
`;
  const add = () => {
    if (document.getElementById('__exo_look')) return;
    const style = document.createElement('style');
    style.id = '__exo_look';
    style.textContent = css;
    // First in <head>, so any scrollbar rule of the page's own comes later and wins.
    const head = document.head || document.documentElement;
    if (!head) return false;
    head.insertBefore(style, head.firstChild);
    return true;
  };
  if (!add()) document.addEventListener('readystatechange', add, { once: true });

  const clear = (c) => !c || c === 'transparent' || /rgba\([^)]*,\s*0\)$/.test(c);
  const canvas = () => {
    const root = document.documentElement, body = document.body;
    if (!root) return;
    if (clear(getComputedStyle(root).backgroundColor) && (!body || clear(getComputedStyle(body).backgroundColor))) {
      root.style.setProperty('background-color', 'Canvas');
    }
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', canvas, { once: true });
  else canvas();
})();