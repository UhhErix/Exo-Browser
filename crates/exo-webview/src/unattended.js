// WebView2 applies this document-start script to the top-level document
// and child frames, including those in another renderer.
(() => {
  const noop = function () {};
  try { Object.defineProperty(window, 'print', { value: noop, writable: false, configurable: false }); }
  catch (_) { window.print = noop; }
  if (self === top) {
    // The isolated runner can signal a stuck release even when a page
    // keeps replacing frames in microtasks. WebView2's bridge is in this
    // world. The host validates the one-use value against that page's
    // accepted keyDown; ordinary web messages cannot close another page.
    const port = globalThis.chrome?.webview;
    if (port?.postMessage) {
      const post = port.postMessage.bind(port);
      const stop = Function.call.bind(Event.prototype.stopImmediatePropagation);
      const detail = Function.call.bind(Object.getOwnPropertyDescriptor(CustomEvent.prototype, 'detail').get);
      addEventListener('exo-abort-key', event => {
        let nonce;
        try { nonce = detail(event); } catch (_) { return; }
        if (typeof nonce !== 'string' || nonce.length !== 64) return;
        stop(event);
        post('exo-abort-key:' + nonce);
      }, true);
    }
    return;
  }
  // The agent targets only the main frame. A page can move focus into a
  // child between the check and native input. Events there don't bubble
  // to the top-level guard.
  // Keep the original native methods: a child can replace its Event
  // prototype after startup. Re-register on document root changes as
  // document.open() removes listeners without replacing the Window.
  const prevent = Function.call.bind(Event.prototype.preventDefault);
  const stop = Function.call.bind(Event.prototype.stopImmediatePropagation);
  const listen = addEventListener.bind(window);
  function block(event) {
    if (!event.isTrusted) return;
    prevent(event);
    stop(event);
  }
  function protect() {
    listen('keydown', block, true);
    listen('keypress', block, true);
    listen('beforeinput', block, true);
    listen('keyup', block, true);
  }
  protect();
  new MutationObserver(protect).observe(document, { childList: true });
})();
