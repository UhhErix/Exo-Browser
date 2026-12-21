/*
 * Exo Browser: shortcuts the page leaves alone go back to the browser.
 * Keys web apps use (Ctrl+K, Ctrl+B, Ctrl+D...) reach the page first, as in Chrome; when the
 * page doesn't take one (preventDefault), the browser acts on it. The browser only accepts a
 * key the engine saw pressed a moment before, so a page can't fake one.
 */
(function () {
  "use strict";
  try {
    if (window.__exoKeysInstalled) return;
    window.__exoKeysInstalled = true;

    // Use this frame's own WebView channel, including across origins. An
    // embedding site must not see which shortcuts its child editor consumes.
    var bridge = window.chrome && window.chrome.webview;
    if (!bridge || typeof bridge.postMessage !== "function") return;
    // The host passes a per-WebView nonce only to this document-start
    // closure. Bind the native sender before page code runs. A sibling
    // cannot manufacture our capture or learn the nonce from an ack.
    var post = bridge.postMessage.bind(bridge);
    var hasFocus = document.hasFocus.bind(document);
    function send(message) {
      try { post("exo-key:__EXO_KEY_NONCE__:" + message); } catch (e) {}
    }

    // WebView2 reports a user gesture for a new window, but omits the
    // mouse button. Only suggest a disposition; Chromium still owns the
    // click, its cancellation, and whether to request a window at all.
    var suggested = null;
    function linkClick(e) {
      if (!e.isTrusted) return;
      var href = "";
      if ((e.button === 1 || (e.button === 0 && e.ctrlKey)) &&
          !e.defaultPrevented && !e.altKey && !e.metaKey && !e.shiftKey) {
        try {
          var path = e.composedPath();
          for (var i = 0; i < path.length; ++i) {
            var el = path[i];
            if (el.localName !== "a" && el.localName !== "area") continue;
            if ((el.protocol === "http:" || el.protocol === "https:") && !el.username && !el.password &&
                typeof el.href === "string" && el.href.length <= 32768) href = el.href;
            break;
          }
        } catch (e) {}
      }
      // An ordinary click following a canceled one withdraws the hint.
      if (href || suggested) send("background:" + href);
      suggested = null;
      if (href) {
        var ticket = suggested = {};
        setTimeout(function () {
          // A site can cancel after our capture listener, including inside
          // a frame. A newer click may already have replaced this one.
          if (suggested === ticket && e.defaultPrevented) {
            suggested = null;
            send("background:");
          }
        }, 0);
      }
    }
    window.addEventListener("click", linkClick, true);
    window.addEventListener("auxclick", linkClick, true);

    // The host acknowledges capture with the physical press's ticket. Both
    // halves can be delayed independently. Blurring clears the frame's half,
    // so even capture delayed until the next focus cannot claim a new key.
    var nextPress = Math.floor(Math.random() * 0x10000000000000);
    var pending = new Map();
    function finish(id, record) {
      if (!record.released || !record.ticket || pending.get(id) !== record) return;
      pending.delete(id);
      send("return" + record.sequence + ":" + record.ticket);
    }
    bridge.addEventListener("message", function (event) {
      if (typeof event.data !== "string") return;
      var match = /^exo-key:ack:(\d+):(\d+)$/.exec(event.data);
      if (!match) return;
      var record = pending.get(match[1]);
      if (!record) return;
      record.ticket = match[2];
      finish(match[1], record);
    });
    window.addEventListener(
      "keydown",
      function (e) {
        if (!e.isTrusted || !e.ctrlKey || e.altKey || e.metaKey || !hasFocus() || activeViewer()) return;
        var k = e.keyCode;
        if (k === 16 || k === 17 || k === 18) return;
        var id = String(++nextPress);
        var record = { sequence: ":" + k + ":" + (e.shiftKey ? 1 : 0) + ":" + id };
        if (pending.size >= 8) pending.delete(pending.keys().next().value);
        pending.set(id, record);
        send("down" + record.sequence);
        setTimeout(function () {
          if (e.defaultPrevented) { pending.delete(id); return; }
          record.released = true;
          finish(id, record);
        }, 0);
      },
      // Capture even if an editor later stops propagation.
      true
    );
    window.addEventListener("pagehide", function () { pending.clear(); });

    // A PDF can be the top document, an iframe (even with no .pdf in
    // its URL), or an embed. Only give a page first refusal if the frame
    // with the keys runs this script. Never guess from a URL or a timeout:
    // a busy editor can take a while to preventDefault.
    var topLevel = window.top === window;
    var keysHere = document.contentType !== "application/pdf";
    var child = null;
    var announced;

    function activeViewer() {
      var el = document.activeElement;
      while (el && el.shadowRoot && el.shadowRoot.activeElement) el = el.shadowRoot.activeElement;
      return el && /^(IFRAME|FRAME|EMBED|OBJECT)$/.test(el.tagName) ? el : null;
    }

    function announce(ready, force) {
      if (ready === announced && !force) return;
      announced = ready;
      if (topLevel) send(ready ? "ready" : "viewer");
      else {
        try { window.parent.postMessage({ __exoFrameKeys: ready }, "*"); } catch (e) {}
      }
    }

    function refresh(force) {
      var el = activeViewer();
      if (!force && el === child && announced !== undefined) return;
      child = el;
      announce(keysHere && !el, force);
      // A scripted child answers even across origins. A native viewer
      // cannot reply, so the browser keeps handling its shortcuts directly.
      if (keysHere && el && el.contentWindow) {
        try { el.contentWindow.postMessage({ __exoAskKeys: true }, "*"); } catch (e) {}
      }
    }

    window.addEventListener("message", function (ev) {
      var d = ev.data;
      if (!d || typeof d !== "object") return;
      if (!topLevel && ev.source === window.parent && d.__exoAskKeys === true) {
        refresh(true);
      } else if (typeof d.__exoFrameKeys === "boolean") {
        var el = activeViewer();
        if (keysHere && el && ev.source && ev.source === el.contentWindow) {
          child = el;
          announce(d.__exoFrameKeys, false);
        }
      } else if (d.__exoChildBlur === true && child && ev.source === child.contentWindow) {
        setTimeout(function () { refresh(false); }, 0);
      }
    });

    // Focus crossing a frame boundary blurs its parent window. Chromium
    // may finish setting activeElement just after delivering that event.
    window.addEventListener("blur", function () {
      pending.clear();
      if (!topLevel) {
        // Moving from this editor directly into a sibling PDF does not
        // blur the parent a second time. Ask it to inspect the new focus.
        try { window.parent.postMessage({ __exoChildBlur: true }, "*"); } catch (e) {}
      }
      setTimeout(function () { refresh(false); }, 0);
    });
    window.addEventListener("focus", function () { refresh(false); });
    document.addEventListener("focusin", function () { refresh(false); }, true);
    document.addEventListener("load", function (ev) {
      if (ev.target === child) refresh(true); // same iframe navigated to another document
    }, true);
    window.addEventListener("pageshow", function (ev) {
      if (ev.persisted && (topLevel || document.hasFocus())) refresh(true);
    });
    if (topLevel || document.hasFocus()) refresh(true);
  } catch (e) {
    /* never throw */
  }
})();
