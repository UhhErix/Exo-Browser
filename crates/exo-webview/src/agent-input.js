// Only unattended pages. Install at document creation in the same isolated
// world as the runner, before page code can suppress a capture listener.
(() => {
  if (self !== top || globalThis.__exoInput) return;
  let check = null, onFocus, onReset, timer, probe;
  // WebView2 can acknowledge a key without dispatching it after load
  // but before the first paint. Even requestAnimationFrame runs too
  // soon. Only an early key needs an observer, scoped to that attempt.
  let rendered = false, waiting;
  function beforeKey() {
    if (!rendered) rendered = performance.getEntriesByType('paint').length > 0;
    if (rendered) return null;
    return new Promise(resolve => {
      const observer = new PerformanceObserver(() => {
        if (waiting === finish) finish(true);
      });
      const finish = ready => {
        observer.disconnect();
        clearTimeout(timer);
        waiting = null;
        rendered = ready;
        resolve(ready);
      };
      waiting = finish;
      timer = setTimeout(reset, 1500);
      observer.observe({ type: 'paint', buffered: true });
    });
  }
  function reset(cancel = false) {
    clearTimeout(timer);
    waiting?.(false);
    check = null;
    onFocus = null;
    onReset?.(cancel);
    onReset = null;
  }
  function capture(event) {
    if (event === probe) {
      probe = null;
      event.stopImmediatePropagation();
      return;
    }
    if (!event.isTrusted) return;
    // Never let a late dispatch use a new or unarmed document. An input
    // event is only evidence; there is nothing to cancel by then.
    const after = event.type === 'input';
    let allowed = false;
    try { allowed = check?.(event) === true; }
    finally {
      if (!allowed && !after) {
        event.preventDefault();
        event.stopImmediatePropagation();
      }
    }
  }
  const signal = 'exo-agent-input-check';
  function focusChanged(event) { if (event.isTrusted) onFocus?.(); }
  function leave(event) { if (event.isTrusted) reset(true); }
  function protect() {
    for (const type of ['keydown', 'keypress', 'beforeinput', 'input', 'keyup']) {
      addEventListener(type, capture, true);
    }
    addEventListener('focus', focusChanged, true);
    addEventListener('blur', focusChanged, true);
    addEventListener('pagehide', leave, true);
  }
  // On a document rewrite, invalidate the original action and suppress
  // late input. Only a fresh navigation can restore the original probe
  // and guarantee our priority over site listeners.
  addEventListener(signal, capture, true);
  protect();
  new MutationObserver(records => {
    // Removing a comment or doctype leaves our window listeners intact.
    if (!records.some(record => record.removedNodes.length) || protectedWindow()) return;
    reset(true);
    protect();
  }).observe(document, { childList: true });
  function protectedWindow() {
    // document.open() can erase a window's listeners without replacing
    // its JS context. A probe must reach our own registered listener.
    probe = new Event(signal);
    dispatchEvent(probe);
    const reached = !probe;
    probe = null;
    return reached;
  }
  function arm(verify, focus, expire) {
    reset();
    if (!protectedWindow()) return false;
    check = verify;
    onFocus = focus;
    onReset = expire;
    timer = setTimeout(reset, 5000);
    return true;
  }
  // After release approval the native caller owns cleanup. An expiry
  // between that check and keyUp would drop the focus watcher. A receipt,
  // document change or retirement of this agent page ends the watch.
  function beginRelease() {
    if (!check || !protectedWindow()) return false;
    clearTimeout(timer);
    return true;
  }
  Object.defineProperty(globalThis, '__exoInput', { value: { arm, reset, beforeKey, beginRelease } });
})();
