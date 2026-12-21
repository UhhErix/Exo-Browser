const { test } = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const source = require("node:fs").readFileSync(require.resolve("../src/agent/page.js"), "utf8");

const early = require("node:fs").readFileSync(require.resolve("../../exo-webview/src/agent-input.js"), "utf8");
const quiet = require("node:fs").readFileSync(require.resolve("../../exo-webview/src/unattended.js"), "utf8");

function inputContext(frame = false) {
  const listeners = new Map();
  let timer, painted = false;
  const observers = new Map(), callbacks = [], pendingPaint = new Set();
  const context = {
    Event: class {
      constructor(type) { this.type = type; }
      preventDefault() { this.cancelled = true; }
      stopImmediatePropagation() { this.stopped = true; }
    },
    HTMLElement: class { blur() { this.blurred = true; } },
    MutationObserver: class {
      constructor(callback) { this.changed = callback; }
      observe(node) { observers.set(this, node); }
      disconnect() { observers.delete(this); }
    },
    document: {},
    queueMicrotask: fn => callbacks.push(fn),
    performance: { getEntriesByType: type => type === "paint" && painted ? [{ name: "first-paint" }] : [] },
    PerformanceObserver: class {
      constructor(callback) { this.callback = callback; }
      observe(options) {
        assert.equal(options.type, "paint");
        assert.ok(options.buffered);
        pendingPaint.add(this);
      }
      disconnect() { pendingPaint.delete(this); }
    },
    addEventListener: (type, listener) => listeners.set(type, listener),
    dispatchEvent: event => listeners.get(event.type)?.(event),
    setTimeout: callback => { timer = callback; return 1; },
    clearTimeout: () => { timer = null; },
  };
  context.CustomEvent = class extends context.Event {
    constructor(type, { detail }) { super(type); this.data = detail; }
    get detail() { return this.data; }
  };
  context.window = context.self = context;
  context.top = frame ? {} : context;
  const mutate = (node = context.document) => {
    for (const [observer, target] of observers) if (target === node) observer.changed([{ removedNodes: [{}] }]);
  };
  return { listeners, context, expire: () => timer?.(), mutate,
    pendingPaint, render: () => { painted = true; for (const o of pendingPaint) o.callback(); },
    flush: () => callbacks.splice(0).forEach(fn => fn()) };
}

function dispatch(listeners, type, target, ranges = [], trusted = true) {
  let stopped = false, cancelled = false;
  const e = { type, isTrusted: trusted, composedPath: () => [target],
    getTargetRanges: () => ranges, preventDefault: () => { cancelled = true; },
    stopImmediatePropagation: () => { stopped = true; } };
  listeners.get(type)(e);
  assert.equal(stopped, cancelled);
  return stopped;
}

// Exercise the actual isolated-world library. Layout and user input are
// covered separately in the live WebView2 browser.
function outline(styleRead = () => {}, contentType = "text/html", rendered = true) {
  class Node {
    get parentNode() { return this.parent; }
    removeChild(child) { assert.equal(child.parent, this); child.removed = true; child.parent = null; }
    get nodeType() { return this.kind; }
    get isConnected() { return this.isConnected; }
    contains(node) { for (let n = node; n; n = n.parent) if (n === this) return true; return false; }
  }
  class Element extends Node {
    get firstElementChild() { return this.children[0]; }
    get nextElementSibling() { return this.next; }
    get assignedSlot() { return this.slot; }
    get shadowRoot() { return this.shadow; }
    get tagName() { return this.tagName; }
    get localName() { return this.tagName.split(":").at(-1).toLowerCase(); }
    get namespaceURI() { return "http://www.w3.org/1999/xhtml"; }
    querySelector(selector) { return this.querySelector(selector); }
    matches(selector) { return this.matches(selector); }
    checkVisibility(options) { return this.checkVisibility(options); }
    getClientRects() { return this.getClientRects(); }
    getBoundingClientRect() { return this.getBoundingClientRect(); }
    hasAttributes() { return Object.keys(this.attrs).length > 0; }
    hasAttribute(key) { return key in this.attrs; }
    getAttribute(key) { return this.attrs[key] ?? null; }
  }
  const element = (tagName, value) => ({
    tagName, kind: 1, attrs: {}, isConnected: true, children: [], innerText: value, getRootNode: () => null,
    checkVisibility: () => true, getClientRects: () => [{}],
    getBoundingClientRect: () => ({ width: 100, height: 30 }),
    closest: () => null, querySelector: () => null, matches: () => false,
  });
  const body = element("BODY", "A🌙B");
  const children = body.children;
  for (let i = 0; i < 36; i++) {
    if (i % 6 === 0) children.push(element("H2", "Group " + i));
    children.push(element("BUTTON", `${i % 3 ? "Visit" : "Open"} article ${i}`));
  }
  children.push(element("BUTTON", "x".repeat(78) + "🌙 and more"));
  children.push({ ...element("INPUT", ""), type: "password", value: "example-private-text", title: "Login" });
  const linkChildren = parent => {
    parent.firstElementChild = parent.children[0];
    parent.children.forEach((e, i) => { e.parent = parent; e.next = parent.children[i + 1]; });
  };
  linkChildren(body);
  const { listeners, context, expire, mutate, flush, render, pendingPaint } = inputContext();
  Object.assign(context, {
    Element, Node,
    Document: class { get activeElement() { return this.activeElement; } getSelection() { return this.getSelection(); } },
    ShadowRoot: class { get activeElement() { return this.activeElement; } },
    innerWidth: 1280, innerHeight: 900,
    document: { contentType, body, title: "Library", querySelector: () => null },
    getComputedStyle: el => { styleRead(); return { display: el.display || "block" }; }, location: { href: "https://example.org/" }
  });
  vm.runInNewContext(early, context);
  if (rendered) render();
  vm.runInNewContext(source, context);
  return { page: context.__exo, context, children, document: context.document, location: context.location, element, linkChildren, listeners, expire, mutate, flush, render, pendingPaint };
}

test("paginates matching lines without changing refs or skipping an oversized first control", () => {
  const { page } = outline();
  const all = page.snap({ budget: 40000 });
  const lines = all.text.split("\n");
  assert.equal(all.left, 0);
  assert.equal(all.count, 44);
  for (const match of ["", "OPeN", "article"]) {
    const expected = lines.filter(l => l.toLowerCase().includes(match.toLowerCase()));
    const got = [];
    while (got.length < expected.length) {
      const part = page.snap({ budget: 20, more: got.length, match });
      assert.ok(part.count > 0);
      assert.equal(part.issued, all.issued);
      got.push(...part.text.split("\n").slice(0, part.count));
      assert.equal(part.left, expected.length - got.length);
      if (part.left) assert.ok(part.text.endsWith("more=" + got.length));
    }
    assert.deepEqual(got, expected);
  }
  assert.equal(page.snap({ match: "example-private-text" }).text, "No matching lines.");
  assert.match(page.snap({ match: "login" }).text, /value="••••"/);
  assert.ok(all.text.isWellFormed());
  assert.ok(page.text(null, 2).text.isWellFormed());
});

test("a restored document cannot reuse refs from a page visited while it was cached", () => {
  const a = outline();
  const first = a.page.snap({});
  assert.match(first.text, /\[e0\]/);
  assert.ok(first.issued < 1000);

  const b = outline();
  b.page.setBase(1000);
  const middle = b.page.snap({});
  assert.match(middle.text, /\[e1000\]/);
  assert.ok(middle.issued < 2000);

  // Back can reinstate the original isolated world, including its existing
  // maps. After more controls arrive, its old counter would run into B's.
  a.page.setBase(2000);
  const body = a.document.body;
  for (let i = 0; i < 1100; i++) body.children.push(a.element("BUTTON", `Later ${i}`));
  a.linkChildren(body);
  const restored = a.page.snap({ budget: 256 });
  assert.match(a.page.find({ ref: "e1000" }).error || "", /^stale_ref:/);
  assert.match(a.page.find({ ref: "e0" }).error || "", /^stale_ref:/);
  assert.match(restored.text, /\[e2000\]/);
  assert.equal(restored.issued, 2000 + first.issued + 1100);
  assert.equal(a.page.find({ ref: "e2000" }).ref, "e2000");
  assert.equal(a.page.snap({ budget: 256 }).text, restored.text);
});

test("a locator cannot turn into an empty substring after page normalization", () => {
  const { page } = outline();
  for (const value of ["", "\uFEFF", " \uFEFF\t", "\u2002"]) {
    assert.match(page.find({ name: value }).error, /^bad_target:/);
    assert.match(page.find({ role: "button", text: value }).error, /^bad_target:/);
  }
  assert.equal(page.find({ name: "Open article 0" }).ref, "e0");
});

test("counts skipped controls without reading their labels and keeps live refs stable", () => {
  const { page, children } = outline();
  let reads = 0;
  const last = children.at(-3);
  Object.defineProperty(last, "innerText", { get() { reads++; return "Final control"; } });
  assert.ok(page.snap({ budget: 256 }).left > 0);
  assert.equal(reads, 0);
  const target = page.snap({ match: "Final control" });
  assert.equal(reads, 1);
  assert.match(target.text, /\[e35\]/);
  assert.equal(page.snap({ in: "e35" }).text, target.text);
  last.isConnected = false;
  assert.match(page.snap({ in: "e35" }).error, /stale_ref/);
});

test("file pickers refuse activation and only editable fields take fill text", () => {
  const { page, children, document } = outline();
  const field = children.at(-1);
  const ref = page.snap({ match: "Login" }).text.match(/\[(e\d+)\]/)[1];
  document.activeElement = field;
  assert.match(page.focus(ref).error, /^password:/);
  field.type = "file";
  for (const call of [() => page.focus(ref), () => page.focusAny(ref),
    () => page.point(ref), () => page.guard(ref, true, true), () => page.guard(null, false, false)]) {
    assert.match(call().error, /^file_picker:/);
  }
  field.isContentEditable = true; // inherited from an editor
  for (const type of ["button", "checkbox", "radio", "hidden", "range", "date"]) {
    field.type = type;
    assert.match(page.focus(ref).error, /^not_editable:/);
    assert.match(page.guard(ref, true, true).error, /^not_editable:/);
  }
  field.isContentEditable = false;
  field.type = "text";
  field.readOnly = true;
  assert.match(page.focus(ref).error, /^disabled:/);
  assert.match(page.guard(ref, true, true).error, /^disabled:/);
  field.readOnly = false;
  assert.equal(page.guard(ref, true, true).ok, true);
  field.matches = selector => selector === ":disabled"; // disabled fieldset
  assert.match(page.focus(ref).error, /^disabled:/);
  assert.match(page.guard(ref, true, true).error, /^disabled:/);
  field.tagName = "LABEL";
  field.control = { tagName: "INPUT", type: "file" };
  assert.match(page.point(ref).error, /^file_picker:/);
  assert.match(page.focusAny(ref).error, /^file_picker:/);
});

test("visible controls skip computed style and a hidden shadow host invalidates old refs", () => {
  let styles = 0;
  const { page, children, element, linkChildren } = outline(() => { styles++; });
  const host = element("DIV", "");
  const inside = element("BUTTON", "Inside shadow");
  const assigned = element("BUTTON", "Through slot");
  const slot = element("SLOT", "");
  slot.assignedNodes = () => [assigned];
  assigned.slot = slot;
  host.shadow = { host, kind: 11, children: [inside, slot] };
  linkChildren(host.shadow);
  children.at(-1).next = host;
  const first = page.snap({ budget: 6000 });
  assert.equal(styles, 0);
  assert.match(first.text, /Inside shadow.*\n.*Through slot/);
  const ref = first.text.match(/Through slot" \[(e\d+)\]/)[1];
  assert.equal(page.find({ ref }).ref, ref);
  assert.equal(page.find({ name: "Through slot" }).ref, ref);
  slot.attrs.inert = "";
  assert.match(page.find({ ref }).error, /^stale_ref:/);
  assert.match(page.find({ name: "Through slot" }).error, /^not_found:/);
  delete slot.attrs.inert;
  host.attrs["aria-hidden"] = "TRUE";
  assert.equal(page.snap({ match: "shadow" }).text, "No matching lines.");
  assert.match(page.snap({ in: ref }).error, /^stale_ref:/);
  delete host.attrs["aria-hidden"];
  assert.equal(page.find({ ref }).ref, ref);
  inside.checkVisibility = () => false;
  assert.equal(page.snap({ match: "Inside shadow" }).text, "No matching lines.");
  assert.equal(styles, 1);
  inside.display = "contents";
  assert.match(page.snap({ match: "Inside shadow" }).text, /Inside shadow/);
});

test("form controls named after DOM properties cannot redirect the outline or a ref", () => {
  const { page, children, element, linkChildren } = outline();
  const form = element("FORM", "");
  const input = element("BUTTON", "Child");
  form.children.push(input);
  linkChildren(form);
  form.parentNode = input;
  form.nodeType = input;
  form.hasAttributes = form.hasAttribute = form.getAttribute = input;
  form.nextElementSibling = form;
  form.firstElementChild = null;
  const after = element("BUTTON", "After form");
  children.at(-1).next = form;
  form.next = after;
  const snap = page.snap({ match: "Child" }).text;
  const ref = snap.match(/Child" \[(e\d+)\]/)[1];
  assert.equal(page.find({ ref }).ref, ref);
  form.attrs["aria-hidden"] = "true";
  assert.match(page.find({ ref }).error, /^stale_ref:/);
  assert.match(page.snap({ match: "After form" }).text, /After form/);
});

test("nested slots respect hidden and text-only assignments and invalidate old fallback refs", () => {
  const { page, children, element, linkChildren } = outline();
  const outer = element("SLOT", "");
  const inner = element("SLOT", "");
  const input = { ...element("INPUT", ""), type: "text", title: "Fallback", value: "private-value" };
  inner.children.push(input);
  outer.children.push(inner);
  linkChildren(outer);
  linkChildren(inner);
  children.at(-1).next = outer;
  inner.assignedNodes = outer.assignedNodes = () => [];
  const match = { match: "private-value" };
  const ref = page.snap(match).text.match(/\[(e\d+)\]/)[1];
  inner.attrs["aria-hidden"] = "true";
  assert.equal(page.snap(match).text, "No matching lines.");
  assert.match(page.find({ ref }).error, /^stale_ref:/);
  delete inner.attrs["aria-hidden"];
  outer.assignedNodes = () => [{ kind: 3 }];
  assert.equal(page.snap(match).text, "No matching lines.");
  assert.match(page.find({ ref }).error, /^stale_ref:/);
  outer.assignedNodes = () => [];
  assert.equal(page.find({ ref }).ref, ref);
});

test("recheck CSS visibility on every use of a ref, including text and select", () => {
  const { page, children, element } = outline();
  const list = { ...element("SELECT", "Choices"), title: "Choices", selectedOptions: [] };
  children.at(-1).next = list;
  const ref = page.snap({ match: "Choices" }).text.match(/\[(e\d+)\]/)[1];
  list.checkVisibility = () => false;
  for (const call of [() => page.find({ ref }), () => page.choose(ref, "hidden"),
    () => page.text(ref), () => page.focusAny(ref), () => page.snap({ in: ref })]) {
    assert.match(call().error, /^stale_ref:/);
  }
  list.checkVisibility = () => true;
  assert.equal(page.find({ ref }).ref, ref);
});

test("native inputs inside an editor keep their own values, guards and selection", () => {
  const { page, children, document, element, linkChildren } = outline();
  const edit = { ...element("DIV", "Write here"), isContentEditable: true, attrs: { contenteditable: "" } };
  const input = { ...element("INPUT", ""), type: "text", title: "Topic", value: "Draft", isContentEditable: true };
  const file = { ...element("INPUT", ""), type: "file", title: "Attachment", value: "local-file.txt", isContentEditable: true };
  const secret = { ...element("INPUT", ""), type: "password", title: "Passphrase", value: "not-for-output", isContentEditable: true };
  const box = { ...element("INPUT", ""), type: "checkbox", title: "Flag", isContentEditable: true };
  edit.children.push(input, file, secret, box);
  linkChildren(edit);
  children.at(-1).next = edit;
  const full = page.snap({}).text;
  const ref = title => full.match(new RegExp(`"${title}" \\[(e\\d+)\\]`))[1];
  assert.match(full, /"Topic" \[e\d+\] value="Draft"/);
  assert.match(full, /"Passphrase" \[e\d+\] value="••••"/);
  assert.match(page.focus(ref("Attachment")).error, /^file_picker:/);
  assert.match(page.focus(ref("Flag")).error, /^not_editable:/);
  assert.match(page.focus(ref("Passphrase")).error, /^password:/);
  file.attrs.role = "textbox";
  assert.doesNotMatch(page.snap({}).text, /local-file|not-for-output/);
  assert.match(page.find({ text: "local-file.txt" }).error, /^not_found:/);
  let selected = 0;
  input.focus = () => { document.activeElement = input; };
  input.scrollIntoView = () => {};
  input.select = () => { selected++; };
  assert.equal(page.focus(ref("Topic")).field, ref("Topic"));
  assert.equal(selected, 1);
});

test("a hidden descendant cannot be focused through its visible wrapper", () => {
  const { page, children, element } = outline();
  const hidden = { ...element("INPUT", ""), type: "text", attrs: { "aria-hidden": "true" } };
  const wrapper = element("BUTTON", "Type here");
  wrapper.querySelector = () => hidden;
  children.at(-1).next = wrapper;
  const ref = page.snap({ match: "Type here" }).text.match(/\[(e\d+)\]/)[1];
  assert.match(page.focus(ref).error, /^not_visible:/);
});

for (const contentType of ["application/xhtml+xml", "text/html"]) {
  test(`prefixed controls use native password and file policies (${contentType})`, () => {
    const { page, children, document } = outline(undefined, contentType);
    const field = children.at(-1);
    field.tagName = "x:input";
    field.attrs.role = "textbox";
    const snap = page.snap({ match: "Login" }).text;
    assert.doesNotMatch(snap, /example-private-text/);
    assert.match(snap, /value="••••"/);
    const ref = snap.match(/\[(e\d+)\]/)[1];
    document.activeElement = field;
    assert.match(page.focus(ref).error, /^password:/);
    assert.match(page.guard(null, false, true).error, /^password:/);
    assert.match(page.find({ text: "example-private-text" }).error, /^not_found:/);
    field.tagName = contentType === "text/html" ? "X:INPUT" : "input";
    field.type = "file";
    assert.match(page.point(ref).error, /^file_picker:/);
    assert.match(page.focus(ref).error, /^file_picker:/);
    assert.match(page.guard(null, false, true).error, /^file_picker:/);
    assert.doesNotMatch(page.snap({}).text, /example-private-text/);
  });
}

test("hit testing and key guards mark the checked document and address for navigation", () => {
  const { page, children, document, location } = outline();
  const button = children[1];
  const ref = page.snap({ match: "Open article 0" }).text.match(/\[(e\d+)\]/)[1];
  button.scrollIntoView = () => {};
  button.getClientRects = () => [{ width: 24, height: 28, left: 10, top: 30 }];
  document.elementFromPoint = () => button;
  document.activeElement = button;
  const first = page.point(ref, true);
  assert.ok(first.epoch);
  assert.equal(first.epoch, page.epoch);
  assert.equal(first.href, location.href);
  location.href += "#part";
  const next = page.guard(ref, false, true);
  assert.equal(next.epoch, first.epoch);
  assert.equal(next.href, location.href);
  assert.notEqual(first.href, next.href);
  assert.equal(page.point(ref).href, undefined);
  assert.equal(page.guard(ref, false).href, undefined);
  assert.equal(page.guard(ref, false, true).opaque, false); // native button, cannot host an author shadow root
  const custom = { ...button, tagName: "MY-WIDGET" };
  document.activeElement = custom;
  assert.equal(page.guard(null, false, true).opaque, true);
  custom.tagName = "DIV";
  assert.equal(page.guard(null, false, true).opaque, true);
  assert.equal(page.guard(null, false, false).opaque, true);
  custom.tagName = "INPUT";
  custom.type = "password";
  assert.match(page.guard(null, false, true).error, /^password:/);
});

test("closed-root inspection stays on its original element and rejects changed focus", () => {
  const { page, document, element, location } = outline();
  const first = element("DIV", "Editor");
  const next = element("MY-EDITOR", "Another editor");
  document.activeElement = first;
  const probe = page.guard(null, false, true);
  assert.equal(probe.opaque, true);
  assert.equal(page.inspected(), first);
  document.activeElement = next;
  assert.equal(page.inspected(), first);
  assert.match(page.guard(null, false, true, true).error, /^not_focused:/);
  assert.equal(page.inspected(), null);
  document.activeElement = first;
  assert.match(page.guard(null, false, true, true).error, /^not_focused:/);

  // Switched to a sensitive input while DevTools was responding.
  assert.equal(page.guard(null, false).opaque, true);
  document.activeElement = { ...element("INPUT", ""), type: "password" };
  assert.match(page.guard(null, false, false, true).error, /^password:/);
  assert.equal(page.inspected(), null);
  document.activeElement = first;
  assert.equal(page.guard(null, false).opaque, true);
  location.href += "#moved";
  const same = page.guard(null, false, true, true);
  assert.equal(same.ok, true);
  assert.equal(same.opaque, false);
  assert.equal(same.href, location.href);
  assert.equal(page.inspected(), null);

  assert.equal(page.guard(null, false).opaque, true);
  page.setBase(0);
  assert.match(page.guard(null, false, false, true).error, /^not_focused:/);
  document.activeElement = null;
  assert.match(page.guard(null, false).error, /^not_focused:/);
});

test("hover rechecks the dispatch point and takes the navigation baseline after hover", () => {
  const { page, children, document, location } = outline();
  const button = children[1];
  const neighbour = children[2];
  const ref = page.snap({ match: "Open article 0" }).text.match(/\[(e\d+)\]/)[1];
  let left = 10;
  let scrolls = 0;
  button.scrollIntoView = () => { scrolls++; };
  button.getClientRects = () => [{ width: 2, height: 20, left, top: 20 }];
  document.elementFromPoint = x => x >= left && x < left + 2 ? button : neighbour;
  const hover = page.point(ref);
  assert.equal(hover.x, 11);
  location.href += "#tooltip";
  const ready = page.point(ref, true, hover);
  assert.equal(ready.href, location.href);
  assert.equal(ready.x, hover.x);
  assert.equal(ready.y, hover.y);
  left += 2;
  assert.match(page.point(ref, true, hover).error, /^moved:/);
  left += 36;
  assert.match(page.point(ref, false, hover).error, /^moved:/);
  assert.equal(scrolls, 1);
});

test("the hit path stops at a nested control, including inside an associated label", () => {
  const { page, children, document, element } = outline();
  const target = children[1];
  const ref = page.snap({ match: "Open article 0" }).text.match(/\[(e\d+)\]/)[1];
  target.scrollIntoView = () => {};
  target.getClientRects = () => [{ width: 72, height: 26, left: 10, top: 30 }];
  const icon = element("SPAN", "Icon");
  document.elementFromPoint = () => icon;
  icon.parent = target;
  const first = page.point(ref);
  assert.equal(first.x, 46);
  const inner = element("A", "A different destination");
  inner.attrs.href = "/other";
  inner.parent = target;
  icon.parent = inner;
  assert.match(page.point(ref).error, /^covered:/);
  assert.match(page.point(ref, false, first).error, /^moved:/);

  target.tagName = "INPUT";
  target.type = "checkbox";
  const label = element("LABEL", "Allow");
  label.control = target;
  target.labels = [label];
  icon.parent = label;
  assert.equal(page.point(ref, false, first).x, 46);
  inner.parent = label;
  icon.parent = inner;
  assert.match(page.point(ref, false, first).error, /^moved:/);
  inner.tagName = "SPAN";
  inner.attrs = { role: "button" };
  assert.match(page.point(ref, false, first).error, /^moved:/);
  inner.attrs = {};
  assert.equal(page.point(ref, false, first).x, 46);
  inner.attrs.onclick = "void 0";
  assert.match(page.point(ref, false, first).error, /^moved:/);
  inner.attrs = {};
  for (const attrs of [{ onclick: "void 0" }, { role: "link" }, { tabindex: "0" }, { role: "vendor LiNk" }, { role: "button\tlink" }]) {
    label.attrs = attrs;
    assert.match(page.point(ref, false, first).error, /^moved:/);
  }
  label.attrs = {};
  label.control = element("INPUT", "Some other field");
  assert.match(page.point(ref, false, first).error, /^moved:/);
});

test("the first key waits for a rendering frame and checks its original destination again", async () => {
  const { page, listeners, document, element, render } = outline(undefined, undefined, false);
  const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
  const pending = page.guard(null, false, false, false, "text");
  assert.equal(typeof pending.then, "function");
  assert.equal(dispatch(listeners, "keydown", field), true);
  document.activeElement = { ...element("INPUT", ""), type: "text" };
  render();
  assert.match((await pending).error, /^not_focused:/);
  assert.equal(dispatch(listeners, "keydown", field), true);
  assert.equal(page.guard(null, false, false, false, "text").ok, true);
  assert.equal(dispatch(listeners, "keydown", document.activeElement), false);
  assert.equal(page.finishInput().ok, true);
});

test("an expired or stopped first key cannot arm itself on a later frame", async () => {
  for (const mode of ["expire", "stop", "leave"]) {
    const { page, listeners, document, element, render, expire } = outline(undefined, undefined, false);
    const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
    const pending = page.guard(null, false, false, false, "text");
    if (mode === "expire") expire();
    if (mode === "stop") page.finishInput();
    if (mode === "leave") listeners.get("pagehide")({ isTrusted: true });
    render();
    assert.match((await pending).error, /^not_ready:/);
    assert.equal(dispatch(listeners, "keydown", field), true);
  }
});

test("retrying after the paint deadline ignores callbacks from the expired attempt", async () => {
  const { page, listeners, document, element, render, expire, pendingPaint } = outline(undefined, undefined, false);
  const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
  const first = page.guard(null, false, false, false, "text");
  const [old] = pendingPaint;
  assert.ok(old);
  expire();
  assert.equal(pendingPaint.size, 0);
  assert.match((await first).error, /^not_ready:/);
  const next = page.guard(null, false, false, false, "text");
  old.callback();
  assert.equal(pendingPaint.size, 1);
  assert.equal(dispatch(listeners, "keydown", field), true);
  render();
  assert.equal((await next).ok, true);
  assert.equal(pendingPaint.size, 0);
  assert.equal(dispatch(listeners, "keydown", field), false);
  assert.equal(page.finishInput().ok, true);
});

test("immediate text insertion needs no rendering frame, clearing with Backspace does", async () => {
  const { page, listeners, document, element, render } = outline(undefined, undefined, false);
  const field = document.activeElement = { ...element("INPUT", ""), type: "text", value: "Edited" };
  assert.equal(page.guard(null, false, false, false, "fill").ok, true);
  assert.equal(dispatch(listeners, "beforeinput", field), false);
  assert.equal(dispatch(listeners, "input", field), false);
  assert.equal(page.finishInput().ok, true);
  const pending = page.guard(null, false, false, false, "clear");
  assert.equal(typeof pending.then, "function");
  render();
  assert.equal((await pending).ok, true);
  assert.equal(dispatch(listeners, "keydown", field), false);
  assert.equal(dispatch(listeners, "beforeinput", field), false);
  assert.equal(dispatch(listeners, "input", field), false);
  assert.equal(page.finishInput().ok, true);
});

test("removing a doctype leaves an intact document's shortcut armed", () => {
  const { page, listeners, element, document, mutate } = outline();
  const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
  assert.equal(page.guard(null, false, false, false, "shortcut").ok, true);
  assert.equal(dispatch(listeners, "keydown", field), false);
  mutate();
  assert.equal(dispatch(listeners, "keyup", field), false);
  assert.equal(page.finishInput().ok, true);
});

test("a child that repeatedly refocuses cannot spin the guard or claim the release", () => {
  const { page, listeners, document, element, flush } = outline();
  const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
  assert.equal(page.guard(null, false, false, false, "text").ok, true);
  assert.equal(dispatch(listeners, "keydown", field), false);
  assert.equal(page.canRelease(), true);
  let blurred = 0;
  for (let i = 0; i < 16; ++i) {
    const frame = document.activeElement = element("IFRAME", "");
    listeners.get("blur")({ isTrusted: true });
    assert.equal(page.canRelease(), false);
    flush();
    if (frame.blurred) blurred++;
  }
  assert.ok(blurred >= 2 && blurred < 16);
  document.activeElement = field;
  assert.equal(page.canRelease(), false);
  assert.match(page.finishInput().error, /^not_focused:/);
  assert.equal(page.canRelease(), false);
});

test("the guard asks the host to retire a refocusing page once per dispatched key", () => {
  const { page, listeners, document, element, flush, context } = outline();
  const sent = [];
  context.chrome = { webview: { postMessage: key => sent.push(key) } };
  vm.runInNewContext(quiet, context);
  context.chrome.webview.postMessage = () => assert.fail("the page replaced the port");
  Object.defineProperty(context.CustomEvent.prototype, "detail", { get: () => null });
  const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
  const nonce = "a".repeat(64);
  assert.equal(page.guard(null, false, false, false, "text", nonce).ok, true);
  assert.equal(dispatch(listeners, "keydown", field), false);
  assert.equal(page.canRelease(), true);
  for (let i = 0; i < 10; i++) {
    const frame = document.activeElement = { ...element("IFRAME", ""), parent: document.body };
    listeners.get("blur")({ isTrusted: true });
    flush();
    if (i < 4) assert.ok(frame.blurred && !sent.length);
    else {
      assert.ok(frame.removed);
      assert.deepEqual(sent, ["exo-abort-key:" + nonce]);
    }
  }
  assert.ok(page.finishInput().retire);
  document.activeElement = field;
  assert.equal(page.guard(null, false, false, false, "text", "b".repeat(64)).ok, true);
  for (let i = 0; i < 6; i++) {
    document.activeElement = element("IFRAME", "");
    listeners.get("blur")({ isTrusted: true });
    flush();
  }
  assert.deepEqual(sent, ["exo-abort-key:" + nonce]);
  assert.equal(page.canRelease(), false);
  // A native keyDown can be acknowledged without a JS keydown. If a
  // release is already in flight, this is still an unsafe destination.
  document.activeElement = field;
  assert.equal(page.guard(null, false, false, false, "text", "c".repeat(64)).ok, true);
  assert.equal(page.canRelease(), true);
  for (let i = 0; i < 5; i++) {
    document.activeElement = element("IFRAME", "");
    listeners.get("blur")({ isTrusted: true });
    flush();
  }
  assert.deepEqual(sent, ["exo-abort-key:" + nonce, "exo-abort-key:" + "c".repeat(64)]);
});

test("a release keeps its focus watcher until the receipt or a document change", () => {
  const { page, listeners, document, element, expire, flush } = outline();
  const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
  assert.equal(page.guard(null, false, false, false, "text").ok, true);
  assert.equal(dispatch(listeners, "keydown", field), false);
  assert.equal(page.canRelease(), true);
  assert.equal(page.canRelease(), false);
  expire();
  const child = document.activeElement = element("IFRAME", "");
  listeners.get("blur")({ isTrusted: true });
  flush();
  assert.equal(child.blurred, true);
  assert.equal(page.finishInput().retire, false);
  document.activeElement = field;
  assert.equal(page.guard(null, false, false, false, "text").ok, true);
  assert.equal(dispatch(listeners, "keydown", field), false);
  assert.equal(page.canRelease(), true);
  listeners.get("pagehide")({ isTrusted: true });
  assert.equal(page.finishInput().retire, true);
});

test("a redirect after the release check cannot keep a rewritten child as the key recipient", () => {
  const { page, listeners, document, element, flush } = outline();
  const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
  assert.equal(page.guard(null, false, false, false, "text").ok, true);
  assert.equal(dispatch(listeners, "keydown", field), false);
  const focus = () => {
    document.activeElement = frame;
    listeners.get("blur")({ isTrusted: true });
    flush();
    document.activeElement = document.body;
  };
  const frame = { ...element("IFRAME", ""), parent: document.body };
  for (let i = 0; i < 4; i++) focus();
  assert.ok(!frame.removed);
  assert.equal(page.canRelease(), true);
  // Focus can return to the parent before the queued work runs. That
  // must not exhaust isolation for a later redirect during the release.
  document.activeElement = frame;
  listeners.get("blur")({ isTrusted: true });
  document.activeElement = field;
  flush();
  assert.ok(!frame.removed);
  focus();
  assert.equal(frame.removed, true);
  const other = { ...element("IFRAME", ""), parent: document.body };
  document.activeElement = other;
  listeners.get("blur")({ isTrusted: true });
  flush();
  assert.equal(other.removed, true);
  document.activeElement = document.body;
  assert.equal(dispatch(listeners, "keyup", document.body), true);
  const receipt = page.finishInput();
  assert.equal(receipt.retire, true);
  assert.match(receipt.error, /^not_focused:/);
});

test("routing returns from the last focused frame even after multiple redirects", () => {
  const { page, listeners, element, document, flush } = outline();
  const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
  assert.equal(page.guard(null, false, false, false, "text").ok, true);
  assert.equal(dispatch(listeners, "keydown", field), false);
  const focusFrame = () => {
    const frame = document.activeElement = element("IFRAME", "");
    listeners.get("blur")({ isTrusted: true });
    return frame;
  };
  const first = focusFrame(), second = focusFrame();
  flush();
  assert.ok(!first.blurred);
  assert.ok(second.blurred);
  const third = focusFrame();
  flush();
  assert.ok(third.blurred);
  assert.match(page.finishInput().error, /^not_focused:/);
});

test("only a trusted lifecycle change can disarm a pending shortcut", () => {
  const { page, listeners, document, element, mutate } = outline();
  const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
  let cancelled;
  const arm = () => {
    cancelled = false;
    assert.equal(page.guard(null, false, false, false, "shortcut").ok, true);
    listeners.get("keydown")({ type: "keydown", isTrusted: true, eventPhase: 2,
      composedPath: () => [field], preventDefault: () => { cancelled = true; } });
  };
  arm();
  listeners.get("pagehide")({ isTrusted: false });
  assert.equal(cancelled, false);
  field.type = "password";
  mutate(field);
  assert.ok(cancelled);
  assert.match(page.finishInput().error, /^not_focused:/);
  field.type = "text";
  arm();
  listeners.get("pagehide")({ isTrusted: true });
  assert.ok(cancelled);
  assert.match(page.finishInput().error, /^not_delivered:/);
  arm();
  listeners.clear();
  mutate();
  assert.ok(cancelled);
  assert.equal(dispatch(listeners, "keyup", field), true);
  assert.match(page.finishInput().error, /^not_delivered:/);
  assert.match(page.guard(null, false, false, false, "shortcut").error, /^not_ready:/);
});

test("shortcuts cannot follow focus to a different field or a closed component", () => {
  for (const target of ["INPUT", "DIV", "IFRAME"]) {
    const { page, listeners, document, element, flush } = outline();
    const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
    assert.equal(page.guard(null, false, false, false, "shortcut").ok, true);
    let cancelled = false;
    listeners.get("keydown")({ type: "keydown", isTrusted: true, eventPhase: 2,
      composedPath: () => [field], preventDefault: () => { cancelled = true; } });
    const other = document.activeElement = { ...element(target, ""), type: "text" };
    listeners.get("focus")({ isTrusted: true });
    assert.ok(cancelled);
    if (target === "IFRAME") {
      assert.ok(!other.blurred);
      flush();
      assert.ok(other.blurred);
    }
    assert.match(page.finishInput().error, /^not_focused:/);
  }
});

test("radio navigation can change focus; a shortcut cannot follow a protected field", () => {
  const { page, listeners, document, element, mutate } = outline();
  const a = document.activeElement = { ...element("INPUT", ""), type: "radio" };
  assert.equal(page.guard(null, false, false, false, "navigation").ok, true);
  assert.equal(dispatch(listeners, "keydown", a), false);
  const b = document.activeElement = { ...element("INPUT", ""), type: "radio" };
  assert.equal(dispatch(listeners, "input", b), false);
  assert.equal(page.finishInput().ok, true);
  b.type = "text";
  assert.equal(page.guard(null, false, false, false, "shortcut").ok, true);
  let cancelled = false;
  listeners.get("keydown")({ isTrusted: true, type: "keydown", composedPath: () => [b],
    preventDefault: () => { cancelled = true; } });
  b.type = "password";
  mutate(b);
  assert.ok(cancelled);
  assert.match(page.finishInput().error, /^not_focused:/);
});

test("a late closed root cannot receive a printable key through the editor host", () => {
  const { page, listeners, element, document } = outline();
  const host = document.activeElement = { ...element("DIV", "Text"), isContentEditable: true };
  document.getSelection = () => ({ getComposedRanges: () => [{ startContainer: document.body, endContainer: document.body }] });
  assert.equal(page.guard(null, false, false, false, "text").opaque, true);
  assert.equal(page.guard(null, false, false, true, "text").ok, true);
  assert.equal(dispatch(listeners, "keydown", host), true);
  assert.match(page.finishInput().error, /^not_focused:/);
});

test("unattended frames refuse trusted keys and edits without changing regular pages", () => {
  for (const frame of [false, true]) {
    const { listeners, context, mutate } = inputContext(frame);
    vm.runInNewContext(quiet, context);
    if (frame) {
      context.Event.prototype.preventDefault = context.Event.prototype.stopImmediatePropagation = () => {};
      listeners.clear();
      mutate(); // new root after document.open
    }
    for (const type of ["keydown", "keypress", "beforeinput", "keyup"]) {
      assert.equal(listeners.has(type), frame);
      if (frame) {
        assert.equal(dispatch(listeners, type, {}, [], false), false);
        const e = Object.assign(new context.Event(type), { isTrusted: true });
        listeners.get(type)(e);
        assert.equal(e.stopped, true);
        assert.equal(e.cancelled, true);
      }
    }
  }
});

test("a removed guard, a missing event or a page-canceled replacement never acknowledges a fill", () => {
  const { page, listeners, element, document, expire } = outline();
  const field = document.activeElement = { ...element("INPUT", ""), type: "text" };
  const check = () => page.guard(null, false, false, false, "fill");
  assert.equal(check().ok, true);
  assert.match(page.finishInput().error, /^not_delivered:/);
  assert.equal(check().ok, true);
  assert.equal(dispatch(listeners, "beforeinput", field), false);
  assert.match(page.finishInput().error, /^not_delivered:/);
  assert.equal(check().ok, true);
  assert.equal(dispatch(listeners, "beforeinput", field), false);
  assert.equal(dispatch(listeners, "input", field, [], false), false);
  assert.match(page.finishInput().error, /^not_delivered:/);
  assert.equal(check().ok, true);
  assert.equal(dispatch(listeners, "beforeinput", field), false);
  assert.equal(dispatch(listeners, "input", field), false);
  assert.equal(page.finishInput().ok, true);
  assert.match(page.finishInput().error, /^not_delivered:/);
  assert.equal(check().ok, true);
  expire();
  assert.equal(dispatch(listeners, "beforeinput", field), true);
  assert.match(page.finishInput().error, /^not_delivered:/);
  listeners.clear(); // document.open()
  assert.match(check().error, /^not_ready:/);
});

test("a button press needs its own keydown; same-document navigation is no substitute", () => {
  const { page, listeners, element, document } = outline();
  const button = document.activeElement = element("BUTTON", "Save");
  assert.equal(page.guard(null, false, true, false, "shortcut").ok, true);
  const password = document.activeElement = { ...element("INPUT", ""), type: "password" };
  assert.equal(dispatch(listeners, "keydown", password), true);
  assert.match(page.finishInput().error, /^not_focused:/);
  document.activeElement = button;
  assert.equal(page.guard(null, false, true, false, "shortcut").ok, true);
  assert.equal(dispatch(listeners, "keydown", button), false);
  assert.equal(dispatch(listeners, "keyup", button), false);
  assert.equal(page.finishInput().ok, true);
});

test("plaintext edits require the browser's composed selection inside the exact visible editor", () => {
  const { page, listeners, element, document } = outline();
  const plain = document.activeElement = { ...element("DIV", ""), contentEditable: "plaintext-only", isContentEditable: true };
  const node = { parent: plain };
  const selection = { getComposedRanges: () => [{ startContainer: node, endContainer: node }] };
  document.getSelection = () => selection;
  const arm = () => {
    assert.equal(page.guard(null, false, false, false, "fill").opaque, true);
    assert.equal(page.guard(null, false, false, true, "fill").ok, true);
  };
  assert.match(page.guard(null, false, false, false, "shortcut").error, /^closed:/);
  arm();
  assert.equal(dispatch(listeners, "beforeinput", plain), false);
  assert.equal(dispatch(listeners, "input", plain), false);
  assert.equal(page.finishInput().ok, true);
  arm();
  selection.getComposedRanges = () => [{ startContainer: document.body, endContainer: document.body }];
  assert.equal(dispatch(listeners, "beforeinput", plain), true);
  assert.match(page.finishInput().error, /^not_focused:/);
  arm();
  selection.getComposedRanges = undefined;
  assert.equal(dispatch(listeners, "beforeinput", plain), true);
});

test("edits need a visible destination and a rich editor's own trusted text range", () => {
  const { page, document, element, listeners } = outline();
  const host = element("MY-EDITOR", "");
  document.activeElement = host;
  assert.match(page.guard(null, false, false, false, "fill").error, /^closed:/);
  // Plain navigation still checks beneath the host with DevTools.
  assert.equal(page.guard(null, false, false, false, "navigation").opaque, true);
  assert.equal(page.guard(null, false, false, true, "navigation").opaque, false);

  const rich = element("DIV", "");
  rich.isContentEditable = true;
  document.activeElement = rich;
  const arm = () => {
    assert.equal(page.guard(null, false, false, false, "fill").opaque, true);
    const checked = page.guard(null, false, false, true, "fill");
    assert.equal(checked.ok, true);
    assert.equal(checked.empty, false);
  };
  const event = (...args) => dispatch(listeners, ...args);
  const text = { parent: rich };
  const inside = [{ startContainer: text, endContainer: text }];
  arm();
  assert.equal(event("beforeinput", rich, [], false), false);
  assert.equal(event("beforeinput", rich, inside), false);
  assert.equal(event("input", rich, inside), false);
  assert.equal(page.finishInput().ok, true);

  // A closed root attached after inspection retargets its password input's
  // event to the same host. It cannot produce an editing range in that host.
  arm();
  assert.equal(event("beforeinput", rich, []), true);
  assert.match(page.finishInput().error, /^not_focused:/);
  arm();
  assert.equal(event("beforeinput", rich, [{ startContainer: text, endContainer: host }]), true);
  assert.match(page.finishInput().error, /^not_focused:/);
  arm();
  const field = { ...element("INPUT", ""), type: "password" };
  document.activeElement = field;
  assert.equal(event("keydown", field, []), true);
  assert.match(page.finishInput().error, /^not_focused:/);
  field.type = "text";
  assert.equal(page.guard(null, false, false, false, "fill").opaque, false);
  field.type = "password";
  assert.equal(event("beforeinput", field, []), true);
  assert.match(page.finishInput().error, /^not_focused:/);
});

test("a target hidden during a transition can retry the click with the same ref", () => {
  const { page, children, document } = outline();
  const button = children[1];
  const ref = page.snap({ match: "Open article 0" }).text.match(/\[(e\d+)\]/)[1];
  button.checkVisibility = () => false;
  assert.match(page.point(ref).error, /^not_visible:/);
  button.checkVisibility = () => true;
  button.scrollIntoView = () => {};
  button.getClientRects = () => [{ width: 24, height: 28, left: 10, top: 30 }];
  document.elementFromPoint = () => button;
  assert.equal(page.point(ref).x, 22);
  button.attrs.inert = "";
  assert.match(page.point(ref).error, /^stale_ref:/);
  delete button.attrs.inert;
  button.isConnected = false;
  assert.match(page.point(ref).error, /^stale_ref:/);
});

test("find suggests matching interactive elements under another role when role mismatches", () => {
  const { page, children, element, linkChildren } = outline();
  const search = { ...element("INPUT", ""), type: "search", attrs: { placeholder: "Search docs" } };
  children.push(search);
  linkChildren(children[0].parent);
  const res = page.find({ role: "textbox", name: "Search docs" });
  assert.match(res.error, /^not_found:.*searchbox "Search docs" \[e\d+\]/);
  const suggested = res.error.match(/\[(e\d+)\]/)[1];
  assert.equal(page.find({ ref: suggested }).ref, suggested);
});
