/*
 * Exo Browser reader-mode runner.
 * Loaded after Readability.js; expects the global `Readability` constructor.
 * Running this script again while reader mode is active restores the original page.
 */
(function () {
  var STATE_KEY = Symbol.for("exo.reader.state");
  var STYLE_ID = "__exo-reader-style__";

  function post(message) {
    try {
      var chrome = window.chrome;
      if (chrome && chrome.webview && typeof chrome.webview.postMessage === "function") {
        chrome.webview.postMessage(JSON.stringify(message));
      }
    } catch (e) {
      /* never throw */
    }
  }

  function readerCss() {
    return [
      ":root {",
      "  color-scheme: dark;",
      "  --exo-bg: #000000;",
      "  --exo-text: #f2f2f4;",
      "  --exo-muted: #9898a0;",
      "  --exo-link: #ffffff;",
      "  --exo-link-line: rgba(255, 255, 255, 0.36);",
      "  --exo-border: rgba(255, 255, 255, 0.12);",
      "  --exo-code-bg: #0c0c0e;",
      "}",
      "@media (prefers-color-scheme: light) {",
      "  :root {",
      "    color-scheme: light;",
      "    --exo-bg: #fbfbf9;",
      "    --exo-text: #1c1c1e;",
      "    --exo-muted: #5c5c63;",
      "    --exo-link: #111114;",
      "    --exo-link-line: rgba(17, 17, 20, 0.36);",
      "    --exo-border: rgba(17, 17, 20, 0.12);",
      "    --exo-code-bg: #f0f0ee;",
      "  }",
      "}",
      "html, body { margin: 0; padding: 0; background: var(--exo-bg); color: var(--exo-text); }",
      "body {",
      "  font-family: system-ui, -apple-system, \"Segoe UI\", Roboto, \"Helvetica Neue\", Arial, sans-serif;",
      "  font-size: 19px;",
      "  line-height: 1.6;",
      "  -webkit-font-smoothing: antialiased;",
      "  -webkit-text-size-adjust: 100%;",
      "}",
      ".exo-reader { max-width: 68ch; margin: 0 auto; padding: 56px 24px 96px; }",
      ".exo-reader header { margin: 0 0 36px; padding-bottom: 20px; border-bottom: 1px solid var(--exo-border); }",
      ".exo-reader h1 { margin: 0 0 12px; font-size: 2em; line-height: 1.2; letter-spacing: -0.02em; font-weight: 600; }",
      ".exo-reader-meta { margin: 0; color: var(--exo-muted); font-size: 0.82em; }",
      ".exo-reader-content { overflow-wrap: break-word; }",
      ".exo-reader-content p { margin: 0 0 1.1em; }",
      ".exo-reader-content a { color: var(--exo-link); text-decoration: underline; text-decoration-color: var(--exo-link-line); text-underline-offset: 0.18em; transition: text-decoration-color 120ms ease; }",
      ".exo-reader-content a:hover { text-decoration-color: var(--exo-link); }",
      ".exo-reader-content img, .exo-reader-content video, .exo-reader-content picture { display: block; max-width: 100%; height: auto; margin: 1.25em auto; border-radius: 8px; }",
      ".exo-reader-content figure { margin: 1.5em 0; }",
      ".exo-reader-content figcaption { margin-top: 0.5em; color: var(--exo-muted); font-size: 0.82em; text-align: center; }",
      ".exo-reader-content h2, .exo-reader-content h3, .exo-reader-content h4 { margin: 1.8em 0 0.6em; line-height: 1.25; letter-spacing: -0.015em; }",
      ".exo-reader-content blockquote { margin: 1.25em 0; padding-left: 1em; border-left: 2px solid var(--exo-border); color: var(--exo-muted); }",
      ".exo-reader-content pre { margin: 1.25em 0; padding: 14px 16px; overflow-x: auto; background: var(--exo-code-bg); border: 1px solid var(--exo-border); border-radius: 8px; font-size: 0.82em; line-height: 1.5; }",
      ".exo-reader-content code { font-family: ui-monospace, SFMono-Regular, \"Cascadia Mono\", Consolas, \"Liberation Mono\", monospace; font-size: 0.88em; }",
      ".exo-reader-content pre code { padding: 0; background: transparent; font-size: inherit; }",
      ".exo-reader-content :not(pre) > code { padding: 0.12em 0.35em; background: var(--exo-code-bg); border: 1px solid var(--exo-border); border-radius: 4px; }",
      ".exo-reader-content table { display: block; max-width: 100%; overflow-x: auto; border-collapse: collapse; margin: 1.25em 0; font-size: 0.9em; }",
      ".exo-reader-content th, .exo-reader-content td { padding: 6px 12px 6px 0; vertical-align: top; text-align: left; border-bottom: 1px solid var(--exo-border); }",
      ".exo-reader-content caption { padding-bottom: 6px; font-weight: 600; text-align: left; }",
      ".exo-reader-content hr { margin: 2em 0; border: 0; border-top: 1px solid var(--exo-border); }"
    ].join("\n");
  }

  function sanitize(root) {
    try {
      var bad = root.querySelectorAll("script, style, link, meta, base, object, embed, form, input, button, textarea, select");
      for (var i = 0; i < bad.length; i++) {
        if (bad[i].parentNode) bad[i].parentNode.removeChild(bad[i]);
      }
      var all = root.querySelectorAll("*");
      for (var j = 0; j < all.length; j++) {
        var el = all[j];
        var attrs = Array.prototype.slice.call(el.attributes || []);
        for (var k = 0; k < attrs.length; k++) {
          var name = String(attrs[k].name || "").toLowerCase();
          var value = String(attrs[k].value || "").trim().toLowerCase();
          if (name.indexOf("on") === 0) {
            el.removeAttribute(attrs[k].name);
          } else if ((name === "href" || name === "src" || name === "xlink:href") && value.indexOf("javascript:") === 0) {
            el.removeAttribute(attrs[k].name);
          }
        }
      }
    } catch (e) {
      /* never throw */
    }
  }

  function restore(state) {
    try {
      var current = document.documentElement;
      if (current !== state.originalRoot && state.originalRoot) {
        if (current && current.parentNode === document) {
          document.replaceChild(state.originalRoot, current);
        } else {
          while (document.firstChild) document.removeChild(document.firstChild);
          document.appendChild(state.originalRoot);
        }
      }
      if (state.originalTitle) document.title = state.originalTitle;
    } catch (e) {
      /* never throw */
    }
    state.active = false;
  }

  try {
    var state = window[STATE_KEY];

    if (state && state.active && state.originalRoot) {
      restore(state);
      post({ type: "exo-reader", ok: true, title: state.originalTitle || "", active: false });
      return;
    }

    var clone = document.cloneNode(true);
    var article = new Readability(clone).parse();
    if (!article || !article.content) {
      post({ type: "exo-reader", ok: false, reason: "no-article" });
      return;
    }

    var title = String(article.title || document.title || "Untitled").trim() || "Untitled";
    var text = article.textContent || "";
    if (!text) {
      try {
        var tmp = document.createElement("div");
        tmp.innerHTML = article.content;
        text = tmp.textContent || "";
      } catch (e) {}
    }
    var words = text.trim() ? text.trim().split(/\s+/).length : 0;
    var minutes = Math.max(1, Math.round(words / 200));

    var metaParts = [];
    if (article.byline) metaParts.push(String(article.byline).trim());
    if (article.siteName) metaParts.push(String(article.siteName).trim());
    metaParts.push(minutes + " min read");

    var originalRoot = document.documentElement;
    var originalTitle = document.title;

    var root = document.createElement("html");
    var lang = article.lang || (originalRoot && originalRoot.getAttribute("lang")) || "";
    if (lang) root.setAttribute("lang", lang);

    var head = document.createElement("head");
    var charset = document.createElement("meta");
    charset.setAttribute("charset", "utf-8");
    var viewport = document.createElement("meta");
    viewport.setAttribute("name", "viewport");
    viewport.setAttribute("content", "width=device-width, initial-scale=1");
    var titleEl = document.createElement("title");
    titleEl.textContent = title;
    var styleEl = document.createElement("style");
    styleEl.id = STYLE_ID;
    styleEl.textContent = readerCss();
    head.appendChild(charset);
    head.appendChild(viewport);
    head.appendChild(titleEl);
    head.appendChild(styleEl);

    var body = document.createElement("body");
    var main = document.createElement("main");
    main.className = "exo-reader";
    var header = document.createElement("header");
    var h1 = document.createElement("h1");
    h1.textContent = title;
    header.appendChild(h1);
    var meta = document.createElement("p");
    meta.className = "exo-reader-meta";
    meta.textContent = metaParts.filter(Boolean).join(" \u00b7 ");
    header.appendChild(meta);
    var content = document.createElement("div");
    content.className = "exo-reader-content";
    content.innerHTML = article.content;
    sanitize(content);
    main.appendChild(header);
    main.appendChild(content);
    body.appendChild(main);
    root.appendChild(head);
    root.appendChild(body);

    var nextState = state && state.originalRoot ? state : {};
    nextState.originalRoot = originalRoot;
    nextState.originalTitle = originalTitle;
    nextState.active = false;
    try {
      document.replaceChild(root, originalRoot);
    } catch (e) {
      document.removeChild(originalRoot);
      document.appendChild(root);
    }
    nextState.active = true;
    window[STATE_KEY] = nextState;
    try {
      document.title = title;
    } catch (e) {}

    post({ type: "exo-reader", ok: true, title: title, active: true });
  } catch (e) {
    try {
      var failedState = window[STATE_KEY];
      if (failedState && failedState.originalRoot && document.documentElement === failedState.originalRoot) {
        failedState.active = false;
      }
    } catch (e2) {}
    post({ type: "exo-reader", ok: false, reason: "error" });
  }
})();