// Exo agent page library. Runs in an isolated world of its own: the page's scripts can't see it,
// and it can't be spoofed by them. Defines globalThis.__exo once per document.
(() => {
  if (globalThis.__exo) return;
  // Ref number -> element, only for elements still kept; numbers are never given again.
  const refs = new Map();
  let nextRef = 0;
  const seen = new WeakMap();
  // This document's refs start here (set by the runner), so an earlier page's refs never match.
  let base = 0;
  const epoch = Math.random().toString(36).slice(2, 8);
  const clean = (s) => (s == null ? '' : String(s)).replace(/\s+/g, ' ').trim();
  // Keep paired UTF-16 surrogates together when a label ends in an emoji.
  // A lone surrogate in a DevTools response is not valid Rust string data.
  function prefix(s, n) {
    return s.slice(0, n > 0 && /[\uD800-\uDBFF]/.test(s.charAt(n - 1)) ? n - 1 : n);
  }
  const cut = (s, n = 80) => (s.length > n ? prefix(s, n - 1) + '\u2026' : s);
  const INPUT = { button: 'button', submit: 'button', reset: 'button', image: 'button', file: 'button', color: 'button',
    checkbox: 'checkbox', radio: 'radio', range: 'slider', search: 'searchbox', number: 'spinbutton' };
  const ACT = new Set(['button', 'link', 'textbox', 'searchbox', 'checkbox', 'radio', 'combobox', 'listbox', 'option',
    'menuitem', 'menuitemcheckbox', 'menuitemradio', 'tab', 'switch', 'slider', 'spinbutton', 'treeitem']);
  const LAND = new Set(['navigation', 'main', 'banner', 'contentinfo', 'complementary', 'form', 'dialog', 'alertdialog', 'search']);
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'META', 'LINK']);

  function role(el, type = tag(el)) {
    const r = attr(el, 'role');
    if (r) return r.trim().split(/\s+/)[0];
    switch (type) {
      case 'A': return hasAttr(el, 'href') ? 'link' : null;
      case 'BUTTON': case 'SUMMARY': return 'button';
      case 'INPUT': return el.type === 'hidden' ? null : (INPUT[el.type] || 'textbox');
      case 'TEXTAREA': return 'textbox';
      case 'SELECT': return el.multiple || el.size > 1 ? 'listbox' : 'combobox';
      case 'H1': case 'H2': case 'H3': case 'H4': case 'H5': case 'H6': return 'heading';
      case 'NAV': return 'navigation';
      case 'MAIN': return 'main';
      case 'ASIDE': return 'complementary';
      case 'DIALOG': return 'dialog';
      case 'FORM': return attr(el, 'aria-label') || attr(el, 'aria-labelledby') ? 'form' : null;
      case 'HEADER': return el.closest('article,section,main,aside,nav') ? null : 'banner';
      case 'FOOTER': return el.closest('article,section,main,aside,nav') ? null : 'contentinfo';
      case 'IFRAME': return 'iframe';
    }
    if (el.isContentEditable && hasAttr(el, 'contenteditable')) return 'textbox';
    return null;
  }
  function labelled(el) {
    const ids = attr(el, 'aria-labelledby');
    if (!ids) return '';
    const root = el.getRootNode();
    return clean(ids.split(/\s+/).map((id) => (root.getElementById ? root.getElementById(id) : document.getElementById(id)))
      .filter(Boolean).map((e) => e.innerText || e.textContent).join(' '));
  }
  function name(el) {
    let n = clean(attr(el, 'aria-label')) || labelled(el);
    if (n) return cut(n);
    const t = tag(el);
    if (t === 'INPUT' || t === 'TEXTAREA' || t === 'SELECT') {
      if (el.labels && el.labels.length) n = clean([...el.labels].map((l) => l.innerText).join(' '));
      if (!n && /^(submit|button|reset)$/.test(el.type)) n = clean(el.value);
      if (!n && el.type === 'image') n = clean(el.alt);
      return cut(n || clean(attr(el, 'placeholder')) || clean(el.title));
    }
    if (t === 'IMG') return cut(clean(el.alt));
    if (t === 'IFRAME') return cut(clean(el.title || el.name));
    n = clean(el.innerText);
    if (!n) {
      const inner = query(el, 'img[alt],[aria-label],[title]');
      if (inner) n = clean(attr(inner, 'alt') || attr(inner, 'aria-label') || attr(inner, 'title'));
    }
    return cut(n || clean(el.title));
  }
  // A form control's name can mask properties on its form, including
  // parentNode and nextElementSibling. Traverse only real DOM edges.
  const getter = (proto, key) => Function.call.bind(Object.getOwnPropertyDescriptor(proto, key).get);
  const sibling = getter(Element.prototype, 'nextElementSibling');
  const firstChild = getter(Element.prototype, 'firstElementChild');
  const parentNode = getter(Node.prototype, 'parentNode');
  const slotOf = getter(Element.prototype, 'assignedSlot');
  const shadowOf = getter(Element.prototype, 'shadowRoot');
  const docActive = getter(Document.prototype, 'activeElement');
  const rootActive = getter(ShadowRoot.prototype, 'activeElement');
  const nodeType = getter(Node.prototype, 'nodeType');
  const call = (proto, key) => Function.call.bind(proto[key]);
  const attr = call(Element.prototype, 'getAttribute');
  const hasAttr = call(Element.prototype, 'hasAttribute');
  const hasAttrs = call(Element.prototype, 'hasAttributes');
  const query = call(Element.prototype, 'querySelector');
  const matches = call(Element.prototype, 'matches');
  const connected = getter(Node.prototype, 'isConnected');
  const visible = Element.prototype.checkVisibility && call(Element.prototype, 'checkVisibility');
  const rect = call(Element.prototype, 'getBoundingClientRect');
  const rectsOf = call(Element.prototype, 'getClientRects');
  // HTML gives us uppercase tagName. XHTML preserves case and can add a
  // namespace prefix, but its inputs need exactly the same safety checks.
  const tagName = getter(Element.prototype, 'tagName');
  const namespace = getter(Element.prototype, 'namespaceURI');
  const localName = getter(Element.prototype, 'localName');
  const html = document.contentType === 'text/html';
  function tag(el) {
    const t = tagName(el);
    if (html && !t.includes(':')) return t;
    return namespace(el) === 'http://www.w3.org/1999/xhtml' ? localName(el).toUpperCase() : t;
  }
  function composedParent(el) {
    const p = slotOf(el) || parentNode(el);
    if (!p) return null;
    const kind = nodeType(p);
    return kind === 1 ? p : kind === 11 ? p.host : null;
  }
  const visibility = { opacityProperty: true, visibilityProperty: true };
  function shown(el, type = tag(el)) {
    if (!connected(el)) return false;
    // Visible boxes don't need a second computed-style lookup. A wrapper
    // with display: contents has no box but may still name a visible group.
    if (visible) {
      if (!visible(el, visibility)) return getComputedStyle(el).display === 'contents';
    } else if (getComputedStyle(el).display === 'contents') return true;
    if (type === 'INPUT') return true;
    const r = rect(el);
    return r.width >= 1 || r.height >= 1;
  }
  // Skip a whole hidden branch once. closest() on every control both
  // repeats the work and misses an inert host across a shadow boundary.
  function excluded(el) {
    return hasAttrs(el) &&
      (hasAttr(el, 'inert') || attr(el, 'aria-hidden')?.toLowerCase() === 'true');
  }
  function excludedAbove(el) {
    for (let p = el; p; p = composedParent(p)) {
      if (excluded(p)) return true;
      // A previous outline may have referred to fallback content that
      // has since been replaced, even by an assigned text node.
      const parent = parentNode(p);
      if (parent && nodeType(parent) === 1 && !slotOf(p) &&
          (shadowOf(parent) || (tag(parent) === 'SLOT' && parent.assignedNodes().length))) return true;
    }
    return false;
  }
  // Refs of nodes gone from the page are let go, so a long-lived page that keeps replacing its
  // controls doesn't keep every old one alive (checked when the kept ones have doubled).
  let pruneAt = 2000;
  function prune() {
    if (refs.size < pruneAt) return;
    for (const [n, el] of refs) if (!connected(el)) refs.delete(n);
    pruneAt = Math.max(2000, refs.size * 2);
  }
  function refOf(el) {
    let n = seen.get(el);
    if (n === undefined || refs.get(n) !== el) { prune(); n = nextRef++; refs.set(n, el); seen.set(el, n); }
    return 'e' + (base + n);
  }
  function attached(ref) {
    const m = /^e(\d+)$/.exec(String(ref || ''));
    const i = m ? +m[1] - base : -1;
    const el = i >= 0 ? refs.get(i) : null;
    return el && connected(el) && !excludedAbove(el) ? el : null;
  }
  function byRef(ref) {
    const el = attached(ref);
    return el && shown(el) ? el : null;
  }
  const isPassword = (el) => !!el && tag(el) === 'INPUT' && el.type === 'password';
  const isFile = (el) => !!el && tag(el) === 'INPUT' && el.type === 'file';
  const opensPicker = (el) => isFile(el) || (el && tag(el) === 'LABEL' && isFile(el.control));
  const fileError = () => ({ error: "file_picker: choosing files is the user's; ask them" });
  // Native controls can inherit contenteditable from a wrapper. Their
  // input type still determines whether they can take replacement text.
  const isEditor = (el) => el.isContentEditable === true && !/^(INPUT|TEXTAREA|BUTTON|SELECT|OPTION)$/.test(tag(el));
  const acceptsText = (el) => el && (tag(el) === 'INPUT' ? /^(text|search|number|email|url|tel)$/.test(el.type) :
    tag(el) === 'TEXTAREA' || isEditor(el));
  const readOnly = (el) => el.disabled || el.readOnly || matches(el, ':disabled');
  // Interactive things inside an element (a heading's link, a list item's button).
  const CONTROLS = 'a[href],button,input:not([type=hidden]),select,textarea,summary,iframe,[contenteditable=""],[contenteditable=true],' +
    ['button', 'link', 'textbox', 'searchbox', 'checkbox', 'radio', 'combobox', 'listbox', 'option', 'menuitem', 'menuitemcheckbox',
      'menuitemradio', 'tab', 'switch', 'slider', 'spinbutton', 'treeitem'].map((r) => '[role=' + r + ']').join(',');
  // Controls inside, open shadow roots included (its own as well).
  function holdsControls(el) {
    if (nodeType(el) === 1 && shadowOf(el) && holdsControls(shadowOf(el))) return true;
    if (!el.childElementCount) return false;
    if (el.querySelector(CONTROLS)) return true;
    for (const host of el.querySelectorAll('*')) if (shadowOf(host) && holdsControls(shadowOf(host))) return true;
    return false;
  }
  // Where a link goes, in few words: the path (and host when it leaves the site). A short query
  // stays (it is often the page itself: ?v=..., ?id=...); a long one is mostly tracking and is
  // only marked, since the ref is what an agent presses.
  function short(href) {
    try {
      const u = new URL(href, location.href);
      const q = u.search.length <= 28 ? u.search : '?\u2026';
      return u.origin === location.origin ? (u.pathname + q) : (u.host + (u.pathname === '/' ? '' : u.pathname) + q);
    } catch (_) { return href; }
  }
  function status(el, r, active) {
    const bits = [];
    if (r === 'textbox' || r === 'searchbox' || r === 'spinbutton' || (r === 'combobox' && tag(el) === 'INPUT')) {
      const v = isFile(el) ? '' : isPassword(el) ? (el.value ? '\u2022\u2022\u2022\u2022' : '') :
        isEditor(el) ? clean(el.innerText) : el.value;
      if (v) bits.push('value=' + JSON.stringify(cut(String(v), 60)));
    }
    if (tag(el) === 'SELECT' && el.selectedOptions[0]) bits.push('value=' + JSON.stringify(cut(clean(el.selectedOptions[0].text), 40)));
    if (el.checked || attr(el, 'aria-checked') === 'true') bits.push('checked');
    if (attr(el, 'aria-expanded') === 'true') bits.push('expanded');
    if (attr(el, 'aria-selected') === 'true' || attr(el, 'aria-current') === 'page') bits.push('selected');
    if (el.disabled || attr(el, 'aria-disabled') === 'true' || matches(el, ':disabled')) bits.push('disabled');
    if (el.readOnly || attr(el, 'aria-readonly') === 'true') bits.push('readonly');
    if (active === el) bits.push('focused');
    return bits.length ? ' ' + bits.join(' ') : '';
  }
  function deepActive() {
    let a = docActive(document);
    while (a) {
      const root = shadowOf(a);
      const inner = root && rootActive(root);
      if (!inner) break;
      a = inner;
    }
    return a;
  }
  // Visit in rendered order. Sibling pointers avoid materialising a live
  // HTMLCollection at every element; only slots need an array.
  function walk(root, visit) {
    if (!root || excludedAbove(root)) return;
    const go = (el) => {
      const type = tag(el);
      if (SKIP.has(type) || excluded(el) || visit(el, type) === false) return;
      if (type === 'SLOT') {
        // Flattening crosses hidden nested slots. Any assigned nodes,
        // even just text, suppress the slot's fallback children.
        const assigned = el.assignedNodes();
        if (assigned.length) { for (const k of assigned) if (nodeType(k) === 1) go(k); return; }
      }
      const shadow = shadowOf(el);
      for (let k = shadow ? shadow.firstElementChild : firstChild(el); k; k = sibling(k)) go(k);
    };
    go(root);
  }
  const TEXT = /^(P|LI|TD|TH|DD|DT|BLOCKQUOTE|PRE|FIGCAPTION|CAPTION|LABEL)$/;

  function snap(o) {
    o = o || {};
    const root = o.in ? byRef(o.in) : document.body || document.documentElement;
    if (!root) return { error: 'stale_ref: ' + o.in + ' is not on the page (refs come from a snapshot of this page); snapshot again' };
    const budget = o.budget || 6000;
    const from = o.more || 0;
    const filter = lc(o.match);
    const lines = [];
    let used = 0, n = 0, left = 0, full = false;
    // Still count lines and assign refs past the end, but skip reading
    // labels, values and URLs for controls that won't be printed. A
    // filter sees only what a regular outline would be allowed to print.
    const skip = () => {
      if (filter) return false;
      if (n < from) { n++; return true; }
      if (full) { n++; left++; return true; }
      return false;
    };
    const push = (line) => {
      if (filter && !lc(line).includes(filter)) return;
      if (++n <= from) return;
      // A single long control must still advance the continuation cursor.
      if (full || (used && used + line.length + 1 > budget)) { full = true; left++; return; }
      lines.push(line);
      used += line.length + 1;
    };
    const active = deepActive();
    walk(root, (el, type) => {
      const r = role(el, type);
      if (r === 'heading') {
        if (!shown(el, type)) return false;
        const t = name(el);
        if (t) push('#'.repeat(Math.max(1, Math.min(+(attr(el, 'aria-level') || type.slice(1)) || 2, 6))) + ' ' + t);
        // Ordinary outlines can visit children directly. Full text only
        // descends for controls, to avoid repeating the heading's words.
        if (o.full && !holdsControls(el)) return false;
        return;
      }
      // A landmark that doesn't show only loses its own line: each control in it is still asked.
      if (r && LAND.has(r)) {
        if (!shown(el, type) || skip()) return;
        const t = clean(attr(el, 'aria-label')) || labelled(el);
        push('[' + r + (t ? ' "' + cut(t, 40) + '"' : '') + ']');
        return;
      }
      if (r && (ACT.has(r) || r === 'iframe')) {
        if (!shown(el, type)) return r === 'option' ? false : undefined;
        const ref = refOf(el);
        if (!skip()) {
          let line = '- ' + r;
          const t = name(el);
          if (t) line += ' "' + t + '"';
          line += ' [' + ref + ']' + status(el, r, active);
          if (r === 'link') {
            const h = attr(el, 'href');
            if (h && !/^(javascript:|#$)/i.test(h)) line += ' -> ' + cut(short(el.href), 60);
          }
          push(line);
        }
        // Editors can contain independent native controls. A link's spans
        // and a button's icon are parts of the same control.
        if (r === 'listbox' || r === 'combobox' && type !== 'SELECT' || r === 'textbox' && isEditor(el)) return;
        return false;
      }
      if (o.full && TEXT.test(type) && shown(el, type)) {
        const t = clean(el.innerText);
        if (t) push('  ' + cut(t, 240));
        return holdsControls(el) ? undefined : false;
      }
    });
    const dialog = !!document.querySelector('dialog[open],[aria-modal="true"]');
    let tail = '';
    if (left) tail = '\n\u2026 ' + left + ' more lines: snap again with more=' + (from + lines.length);
    if (filter && !lines.length) tail = from ? 'No more matches.' : 'No matching lines.';
    return { title: pageTitle(), href: location.href, dialog, text: lines.join('\n') + tail,
      count: lines.length, left, issued: base + nextRef };
  }

  function lc(s) { return clean(s).toLowerCase(); }
  // A control by role and name, or by the text it shows. Visible ones first, exact names first.
  function find(o) {
    if (o.ref) { const el = byRef(o.ref); return el ? { ref: o.ref } : { error: 'stale_ref: ' + o.ref + ' is gone (the page changed); snapshot again' }; }
    const want = o.name != null ? lc(o.name) : o.text != null ? lc(o.text) : null;
    if (want === '') return { error: 'bad_target: give a nonempty name or text' };
    const hits = [];
    const near = [];
    walk(document.body || document.documentElement, (el, type) => {
      const r = role(el, type);
      const roleMiss = !!(o.role && r !== o.role);
      if (roleMiss && !(want != null && near.length < 3 && r && ACT.has(r))) return;
      if (!o.role && !(r && ACT.has(r)) && o.text == null) return;
      if (!shown(el, type)) return;
      // A boxless wrapper (display: contents) is looked through, never picked.
      if (type !== 'INPUT' && !rectsOf(el).length) return;
      // Never match on a password or the local name of a selected file.
      const t = o.role || o.name != null ? lc(name(el)) : lc(el.innerText || (isPassword(el) || isFile(el) ? '' : el.value) || attr(el, 'aria-label'));
      if (want != null && !t.includes(want)) return;
      if (roleMiss) { near.push({ el, r, label: name(el) }); return; }
      const box = o.text != null && !o.role ? rect(el) : null;
      hits.push({ el, exact: want == null || t === want, act: !!(r && ACT.has(r)), size: box ? box.width * box.height : 0 });
    });
    if (!hits.length) {
      let msg = 'not_found: nothing ' + (o.role ? 'with role ' + o.role + ' ' : '') + (want != null ? 'named "' + want + '"' : '') + ' is showing';
      if (near.length) {
        msg += ' (try: ' + near.map((n) => n.r + (n.label ? ' "' + cut(n.label, 40) + '"' : '') + ' [' + refOf(n.el) + ']').join(', ') + ')';
        return { error: msg, issued: base + nextRef };
      }
      return { error: msg };
    }
    // For text: the control holding it, else the smallest element with it.
    hits.sort((a, b) => (b.exact - a.exact) || (b.act - a.act) || (o.text != null && !o.role ? a.size - b.size : 0));
    const nth = +o.nth || 0;
    if (nth < 0 || nth >= hits.length) return { error: 'not_found: only ' + hits.length + ' showing' + (want != null ? ' named "' + want + '"' : '') + ' (nth counts from 0)' };
    const pick = hits[nth];
    const ref = refOf(pick.el);
    return { ref, also: hits.length - 1, issued: base + nextRef };
  }

  function path(hit) {
    const out = [];
    for (let n = hit; n; n = composedParent(n)) out.push(n);
    return out;
  }
  // An icon or text can belong to the requested control. A nested
  // link/button acts independently, even on a label for that control.
  function reaches(ancestors, target) {
    for (const el of ancestors) {
      if (el === target) return true;
      // A role list can have browser-specific fallbacks. Any interactive
      // token makes this an unsafe path to a different control.
      const roles = attr(el, 'role')?.toLowerCase().split(/\s+/);
      if (matches(el, CONTROLS) || ACT.has(role(el)) || roles?.some(r => ACT.has(r)) ||
          hasAttr(el, 'onclick') || hasAttr(el, 'tabindex')) return false;
      if (tag(el) === 'LABEL' && el.control) return el.control === target;
    }
    return false;
  }
  function describe(el) {
    if (!el) return 'nothing';
    const r = role(el);
    return (r || tag(el).toLowerCase()) + (el.id ? '#' + el.id : '') + (name(el) ? ' "' + cut(name(el), 40) + '"' : '');
  }
  // Where to press an element: scrolled into view, its middle, and not under something else.
  function point(ref, navigation, hover) {
    disarm();
    const el = attached(ref);
    if (!el) return { error: 'stale_ref: ' + ref + ' is gone (the page changed); snapshot again' };
    if (opensPicker(el)) return fileError();
    if (!shown(el)) return { error: 'not_visible: ' + ref + ' is hidden' };
    if (!hover) el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    const rects = [...rectsOf(el)].filter((q) => q.width > 0 && q.height > 0);
    if (!rects.length) return { error: 'not_visible: ' + describe(el) + ' has no size on screen' };
    const q = rects[0];
    const cx = Math.min(Math.max(q.left + q.width / 2, 1), innerWidth - 2);
    const cy = Math.min(Math.max(q.top + q.height / 2, 1), innerHeight - 2);
    // The second hit test must check the pixel that will receive the
    // press. A tiny shift can put a neighbour under the original point.
    const moved = () => ({ error: 'moved: ' + ref + ' moved when the pointer reached it; snapshot and try again' });
    if (hover && (Math.abs(cx - hover.x) > 2 || Math.abs(cy - hover.y) > 2)) return moved();
    const x = hover ? hover.x : cx;
    const y = hover ? hover.y : cy;
    let hit = document.elementFromPoint(x, y);
    while (hit && shadowOf(hit)) { const inner = shadowOf(hit).elementFromPoint(x, y); if (!inner || inner === hit) break; hit = inner; }
    const ancestors = path(hit);
    if (ancestors.some(opensPicker)) return fileError();
    const ok = reaches(ancestors, el);
    if (!ok && hover) return moved();
    if (!ok) return { error: 'covered: ' + describe(el) + ' is under ' + describe(hit) + ' (close it, or scroll)' };
    // Bind the document mark to this hit test. Only a navigation wait
    // needs the address, which can be long.
    return { x, y, epoch, href: navigation ? location.href : undefined };
  }
  function focus(ref) {
    let el = byRef(ref);
    if (!el) return { error: 'stale_ref: ' + ref + ' is gone (the page changed); snapshot again' };
    const editable = (e) => e && (tag(e) === 'INPUT' || tag(e) === 'TEXTAREA' || e.isContentEditable);
    if (!editable(el)) {
      el = query(el, 'input:not([type=hidden]),textarea,[contenteditable=""],[contenteditable=true],[contenteditable=plaintext-only]') || el;
      if (excludedAbove(el) || !shown(el)) return { error: 'not_visible: the field is hidden' };
    }
    if (opensPicker(el)) return fileError();
    if (isPassword(el)) return { error: 'password: passwords are the user\'s to type; ask them' };
    if (!acceptsText(el)) return { error: 'not_editable: ' + describe(el) + " can't be typed into" };
    if (readOnly(el)) return { error: 'disabled: ' + describe(el) + ' is read-only' };
    el.scrollIntoView({ block: 'center', behavior: 'instant' });
    el.focus();
    if (isEditor(el)) {
      const range = document.createRange();
      range.selectNodeContents(el);
      const sel = getSelection(); sel.removeAllRanges(); sel.addRange(range);
    } else if (el.select) { try { el.select(); } catch (_) { } }
    // The field itself (not the wrapper asked for): typing checks focus is exactly there.
    return { ok: true, had: isEditor(el) ? clean(el.innerText) !== '' : el.value !== '', field: refOf(el), issued: base + nextRef };
  }
  function choose(ref, value) {
    const el = byRef(ref);
    if (!el) return { error: 'stale_ref: ' + ref + ' is gone (the page changed); snapshot again' };
    if (tag(el) !== 'SELECT') return { error: 'not_a_select: ' + describe(el) + ' is not a list box; click it, then click the option' };
    if (el.disabled || matches(el, ':disabled')) return { error: 'disabled: ' + describe(el) + ' is disabled' };
    const v = lc(value);
    const opt = [...el.options].find((o) => o.value === value) || [...el.options].find((o) => lc(o.text) === v) || [...el.options].find((o) => lc(o.text).includes(v));
    if (!opt) return { error: 'no_option: "' + value + '" is not one of: ' + [...el.options].slice(0, 12).map((o) => clean(o.text)).join(', ') };
    if (opt.disabled || matches(opt, ':disabled')) return { error: 'disabled: "' + clean(opt.text) + '" can\'t be chosen' };
    // By position: two options may share a value.
    el.selectedIndex = opt.index;
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
    if (el.selectedIndex !== opt.index) return { error: 'not_chosen: the page put back another option' };
    return { ok: true, chose: clean(opt.text) };
  }
  // Focus on any element (for a key press aimed at it).
  function focusAny(ref) {
    const el = byRef(ref);
    if (!el) return { error: 'stale_ref: ' + ref + ' is gone (the page changed); snapshot again' };
    if (opensPicker(el)) return fileError();
    el.scrollIntoView({ block: 'center', behavior: 'instant' });
    el.focus();
    const a = deepActive();
    if (a !== el && !(a && el.contains(a))) return { error: 'not_focusable: ' + describe(el) + " can't take keys; click it instead" };
    return { ok: true };
  }
  // The document-start guard calls this in our isolated world, before
  // site listeners. For a rich editor require a real range in that editor:
  // a newly attached closed root retargets its events to the same host.
  const inputGate = Object.getOwnPropertyDescriptor(globalThis, '__exoInput')?.value;
  const contains = call(Node.prototype, 'contains');
  const selection = call(Document.prototype, 'getSelection');
  const blur = call(HTMLElement.prototype, 'blur');
  const removeChild = call(Node.prototype, 'removeChild');
  let pendingEdit = null;
  function inside(el, ranges) {
    return !!ranges?.length && ranges.every(r => contains(el, r.startContainer) && contains(el, r.endContainer));
  }
  function ownsSelection(el) {
    // A selection in a hidden shadow root is re-scoped to OUTSIDE
    // its host. Ask for the range in the editor's own open root.
    const root = el.getRootNode();
    const shadowRoots = root instanceof ShadowRoot ? [root] : [];
    return inside(el, selection(document)?.getComposedRanges?.({ shadowRoots }));
  }
  function ownsRange(el, event) {
    const ranges = event.getTargetRanges();
    // Chromium supplies no target ranges for plaintext-only editors.
    if (!ranges.length && el.contentEditable === 'plaintext-only') return ownsSelection(el);
    return inside(el, ranges);
  }
  const isFrame = el => el && (tag(el) === 'IFRAME' || tag(el) === 'FRAME');
  function checkFocus() {
    const edit = pendingEdit;
    if (!edit) return;
    const active = deepActive();
    const frame = isFrame(active);
    const leaving = edit.kind === 'shortcut' && active !== edit.field.deref() &&
      edit.event?.eventPhase && !edit.event.defaultPrevented;
    if (!leaving && !frame && !isPassword(active) && !opensPicker(active)) return;
    // A site can change focus or the type of a field from a keydown
    // handler. Stop the default action (including shortcuts like Ctrl+A)
    // while the original event is still being dispatched.
    if (edit.kind !== 'navigation' && !edit.changed) {
      edit.blocked = true;
      edit.event?.preventDefault();
    }
    // A synchronous blur here runs before the child finishes receiving
    // focus. Move routing back to the main document at the end of this
    // focus change, before the next native event, even after a rewrite.
    if (!frame || edit.returning) return;
    // Stop blurring after four attempts. A child can refocus itself on
    // every blur, starving the renderer before we can retire the page.
    if (++edit.returns > 4) {
      edit.unsafeRelease = edit.blocked = true;
      if ((edit.down || edit.releasing) && edit.abort) {
        // Let the host retire the controller independently of this
        // renderer. A page that immediately reinserts a disconnected
        // child cannot hold the release open waiting for our receipt.
        const nonce = edit.abort;
        edit.abort = null;
        dispatchEvent(new CustomEvent('exo-abort-key', { detail: nonce }));
      }
      if (!edit.releasing) return;
    }
    edit.returning = true;
    queueMicrotask(() => {
      edit.returning = false;
      if (pendingEdit !== edit) return;
      // Several children can take focus in one dispatch. A rewritten
      // child can have listeners ahead of its guard. If a native keyUp
      // is already in flight on a page due for retirement, disconnect
      // the current recipient. Keep watching for later redirects until
      // the release completes, even if focus temporarily came back.
      const current = deepActive();
      if (!isFrame(current)) return;
      if (!edit.unsafeRelease) return blur(current);
      const parent = parentNode(current);
      if (parent) removeChild(parent, current);
    });
  }
  function checkInput(event) {
    const edit = pendingEdit;
    if (!edit || edit.blocked) return false;
    if (event.type === 'input' && edit.kind !== 'fill' && edit.kind !== 'clear') return true;
    const el = edit.field.deref();
    const same = el && event.composedPath()[0] === el && connected(el) && !isPassword(el) && !opensPicker(el);
    // Tab and Enter may move focus. Don't deliver the release into
    // another field or turn a legitimate focus move into a failed press.
    if (event.type === 'keyup') return !!same && edit.down;
    let ok = same && deepActive() === el;
    if (ok && event.type !== 'input') edit.event = event;
    if (ok && (event.type === 'keydown' || event.type === 'keypress') && edit.editor && edit.kind !== 'navigation') {
      ok = isEditor(el) && ownsSelection(el);
    }
    if (ok) {
      switch (event.type) {
        case 'keydown':
          ok = !edit.down && edit.kind !== 'fill';
          edit.down = true;
          break;
        case 'keypress':
          ok = edit.down;
          break;
        case 'beforeinput':
          ok = (edit.down || edit.kind === 'fill') && acceptsText(el) && !readOnly(el) &&
            (!isEditor(el) || ownsRange(el, event));
          edit.before = ok;
          break;
        case 'input':
          // An input event cannot be canceled. Only accept it as proof of
          // a fill when the corresponding beforeinput passed our checks.
          if (edit.before) edit.changed = true;
          return true;
        default: ok = false;
      }
    }
    if (!ok) edit.blocked = true;
    return !!ok;
  }
  function forgetEdit(cancel) {
    if (cancel) pendingEdit?.event?.preventDefault();
    pendingEdit?.observer?.disconnect();
    pendingEdit = null;
  }
  function disarm() { inputGate?.reset(); }
  function canRelease() {
    if (!pendingEdit || pendingEdit.releasing || pendingEdit.unsafeRelease ||
        isFrame(deepActive()) || !inputGate.beginRelease()) return false;
    pendingEdit.releasing = true;
    return true;
  }
  function finishInput() {
    const edit = pendingEdit;
    disarm();
    if (edit?.blocked) return { error: 'not_focused: the input destination changed; check the field again', retire: !!edit.unsafeRelease };
    const replacement = edit?.kind === 'fill' || edit?.kind === 'clear';
    if (!(replacement ? edit.changed : edit?.down)) {
      return { error: 'not_delivered: the page did not confirm the input; check the field before trying again', retire: !edit };
    }
    return { ok: true };
  }

  // Right before a key: never into a password field, never into a frame whose inside can't be
  // seen, and (given a target) only when focus really is there: on it exactly (exact), or in it.
  // When the focused element can hide a closed shadow root, DevTools
  // inspects that exact element. Check focus and field policies once more
  // after the inspection, even for editing keys that insert no text.
  let inspecting = null;
  function inspected() { return inspecting?.deref() || null; }
  function guard(ref, exact, navigation, recheck, kind = 'navigation', abort = null) {
    disarm();
    const previous = inspected();
    inspecting = null;
    const a = deepActive();
    if (isPassword(a)) return { error: 'password: passwords are the user\'s to type; ask them' };
    if (opensPicker(a)) return fileError();
    if (isFrame(a)) return { error: "frame: focus is inside a frame, which agents can't type into yet" };
    if (!a || (recheck && previous !== a)) return { error: 'not_focused: page focus changed; check the field again' };
    if (ref != null) {
      const el = byRef(ref);
      if (!el) return { error: 'stale_ref: ' + ref + ' is gone (the page changed); snapshot again' };
      const there = a === el || (!exact && !!a && (el.contains(a) || shadowOf(el)?.contains(a)));
      if (exact && there && !acceptsText(el)) return { error: 'not_editable: the field changed before typing' };
      if (exact && there && readOnly(el)) return { error: 'disabled: the field became read-only' };
      if (!there) return { error: 'not_focused: ' + describe(el) + ' would not take focus (' + describe(a) + ' has it)' };
    }
    // Text insertion is independent of the first frame. Clear uses a
    // real Backspace. Recheck all policy and identity after any wait.
    const wait = !recheck && kind !== 'fill' && inputGate?.beforeKey();
    if (wait) return wait.then(ready => {
      if (!ready) return { error: 'not_ready: the page did not become ready for keys' };
      if (deepActive() !== a) return { error: 'not_focused: page focus changed; check the field again' };
      return guard(ref, exact, navigation, false, kind, abort);
    });
    // An open root cannot be replaced with a closed one. A bare host
    // can still acquire a hidden field after inspection. Shortcuts and
    // activation may act without a cancellable beforeinput on that field.
    const native = /^(BUTTON|INPUT|TEXTAREA|A|SELECT|OPTION|SUMMARY|LABEL)$/.test(tag(a));
    const host = !native && !shadowOf(a);
    if (host && kind !== 'navigation' && (!isEditor(a) || kind === 'shortcut')) {
      return { error: 'closed: this control could hide a password field; click it or focus a visible text field' };
    }
    const opaque = !recheck && host;
    // After a clear Chromium can leave a single placeholder line break.
    const editor = isEditor(a);
    const empty = kind === 'clear' && !opaque && (editor ? a.innerText === '' || a.innerHTML === '<br>' : a.value === '');
    if (opaque) inspecting = new WeakRef(a);
    else if (!empty) {
      if (!inputGate?.arm(checkInput, checkFocus, forgetEdit)) return { error: 'not_ready: input protection is unavailable; reload the page' };
      pendingEdit = { field: new WeakRef(a), kind, editor, abort, returns: 0, down: false, before: false, changed: false, blocked: false };
      if (tag(a) === 'INPUT') {
        const observer = new MutationObserver(checkFocus);
        observer.observe(a, { attributeFilter: ['type'] });
        pendingEdit.observer = observer;
      }
    }
    return { ok: true, opaque, empty, epoch, href: navigation ? location.href : undefined };
  }
  function text(ref, max) {
    const el = ref ? byRef(ref) : document.body;
    if (!el) return { error: 'stale_ref: ' + ref + ' is gone (the page changed); snapshot again' };
    const t = (el.innerText || '').replace(/[ \t]+/g, ' ').replace(/\n{3,}/g, '\n\n').trim();
    const m = max || 4000;
    if (t.length <= m) return { text: t };
    const start = prefix(t, m);
    return { text: start + '\n\u2026 ' + (t.length - start.length) + ' more characters (text with a larger max)' };
  }
  function check(o) {
    const body = lc(document.body ? document.body.innerText : '');
    let met = true;
    if (o.text != null) met = met && body.includes(lc(o.text));
    if (o.gone != null) met = met && !body.includes(lc(o.gone));
    return { met, ready: document.readyState, href: location.href };
  }
  function scroll(o) {
    if (o.to === 'top') scrollTo({ top: 0, behavior: 'instant' });
    else if (o.to === 'bottom') scrollTo({ top: document.documentElement.scrollHeight, behavior: 'instant' });
    else scrollBy({ top: +o.by || 0, behavior: 'instant' });
    return { y: Math.round(scrollY), of: Math.max(0, document.documentElement.scrollHeight - innerHeight) };
  }
  function pageTitle() {
    const t = clean(document.title);
    // Don't ship a huge title over DevTools or cut an embedded login in half.
    return t.length > 8192 && t.includes('@') ? '' : cut(t, 8192);
  }
  function info() {
    return { href: location.href, title: pageTitle(), ready: document.readyState, visible: document.visibilityState, epoch };
  }
  // Back/forward navigation may restore this entire isolated world. By
  // then other documents can have issued refs past our old counter. The
  // host's new base is above every ref it has returned for this tab.
  function setBase(n) {
    disarm();
    inspecting = null;
    if (n > base) {
      base = n;
      if (nextRef) {
        refs.clear();
        // refOf rechecks every WeakMap hit against refs before reuse.
        nextRef = 0;
        pruneAt = 2000;
      }
    }
    return { ok: true };
  }
  Object.defineProperty(globalThis, '__exo', { value: { snap, find, point, focus, focusAny, guard, inspected, canRelease, finishInput, choose, text, check, scroll, info, epoch, setBase } });
})();