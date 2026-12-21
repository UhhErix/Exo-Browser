// Run the shipped start script with just the DOM events used by the key
// handshake. The real WebView2 also exercises this with PDF and split panes.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const source = require("node:fs").readFileSync(require.resolve("../src/js/keys.js"), "utf8");

function documentKeys({ pdf = false, parent = null } = {}) {
  const messages = [], tasks = [];
  const events = () => {
    const listeners = new Map();
    return {
      addEventListener(name, fn) { listeners.set(name, fn); },
      fire(name, data = {}) { listeners.get(name)?.(data); },
    };
  };
  const window = events();
  let focused = !parent;
  const focus = value => { focused = value; };
  const document = { ...events(), contentType: pdf ? "application/pdf" : "text/html", hasFocus: () => focused };
  window.top = parent || window;
  window.parent = parent || window;
  const wire = [];
  const bridge = { ...events(), postMessage(msg) {
    wire.push(msg);
    const prefix = "exo-key:726188:";
    if (!msg.startsWith(prefix)) return;
    const body = msg.slice(prefix.length);
    messages.push(body === "ready" || body === "viewer" ? { type: "exo-keys-" + body } : "exo-key:" + body);
  } };
  window.chrome = { webview: bridge };
  const ack = (down, ticket = "42") => {
    const id = down.split(":").at(-1);
    bridge.fire("message", { data: "exo-key:ack:" + id + ":" + ticket });
  };
  vm.runInNewContext(source.replaceAll("__EXO_KEY_NONCE__", "726188"), { window, document, setTimeout: fn => tasks.push(fn) });
  const flush = () => { while (tasks.length) tasks.shift()(); };
  const choose = el => {
    window.fire("blur");
    document.activeElement = el;
    flush();
  };
  return { window, document, messages, wire, choose, flush, ack, focus };
}

test("native viewers keep browser shortcuts until the focused frame acknowledges them", () => {
  const { window, document, messages, choose } = documentKeys();
  const states = () => messages.map(m => m.type);
  assert.deepEqual(states(), ["exo-keys-ready"]);
  const queries = [];
  const child = { postMessage: o => queries.push(o.__exoAskKeys) };
  const frame = { tagName: "IFRAME", contentWindow: child };
  choose(frame);
  assert.deepEqual(queries, [true]);
  assert.equal(states().at(-1), "exo-keys-viewer");
  const reply = source => window.fire("message", { source, data: { __exoFrameKeys: true } });
  reply({}); // a background sibling
  assert.equal(states().at(-1), "exo-keys-viewer");
  reply(child);
  assert.equal(states().at(-1), "exo-keys-ready");
  document.fire("load", { target: frame }); // same element, now an embedded PDF
  assert.equal(states().at(-1), "exo-keys-viewer");
  assert.deepEqual(queries, [true, true]);
  choose({ tagName: "EMBED" });
  reply(child); // the previous editor's late reply
  assert.equal(states().at(-1), "exo-keys-viewer");
  choose({ tagName: "INPUT" });
  assert.equal(states().at(-1), "exo-keys-ready");
  assert.equal(documentKeys({ pdf: true }).messages[0].type, "exo-keys-viewer");
});

test("a nested editor reports its own focused viewer only to its parent", () => {
  const answers = [];
  const parent = { postMessage: o => { if ("__exoFrameKeys" in o) answers.push(o.__exoFrameKeys); } };
  const { window, choose } = documentKeys({ parent });
  const ask = source => window.fire("message", { source, data: { __exoAskKeys: true } });
  ask({});
  assert.deepEqual(answers, []);
  ask(parent);
  choose({ tagName: "OBJECT" });
  choose({ tagName: "DIV", shadowRoot: { activeElement: { tagName: "EMBED" } } });
  choose({ tagName: "TEXTAREA" });
  assert.deepEqual(answers, [true, false, true]);
});

test("untrusted, AltGr and editor-consumed keys are never returned", () => {
  const { window, messages, flush, ack } = documentKeys();
  const key = { isTrusted: true, keyCode: 69, ctrlKey: true };
  for (const event of [{ ...key, isTrusted: false }, { ...key, altKey: true }, key]) {
    window.fire("keydown", event);
  }
  ack(messages[1]);
  key.defaultPrevented = true;
  flush();
  assert.equal(messages.length, 2);
  assert.match(messages[1], /^exo-key:down:69:0:\d+$/);
  window.fire("keydown", { ...key, defaultPrevented: false, shiftKey: true });
  flush();
  assert.match(messages[2], /^exo-key:down:69:1:\d+$/);
  assert.equal(messages.length, 3);
  ack(messages[2]);
  assert.equal(messages[3], messages[2].replace(":down:", ":return:") + ":42");
});

test("switching between sibling frames without another parent blur releases the editor", () => {
  const { window, document, messages, choose, flush } = documentKeys();
  const editor = { postMessage() {} };
  choose({ tagName: "IFRAME", contentWindow: editor });
  window.fire("message", { source: editor, data: { __exoFrameKeys: true } });
  assert.equal(messages.at(-1).type, "exo-keys-ready");
  const parent = { postMessage: data => window.fire("message", { source: editor, data }) };
  documentKeys({ parent }).window.fire("blur");
  document.activeElement = { tagName: "IFRAME", contentWindow: { postMessage() {} } };
  flush();
  assert.equal(messages.at(-1).type, "exo-keys-viewer");
});

test("an old press and a repeated chord cannot exchange their responses", () => {
  const { window, messages, flush } = documentKeys();
  const key = { isTrusted: true, keyCode: 66, ctrlKey: true };
  window.fire("keydown", key);
  window.fire("blur");
  window.fire("focus");
  window.fire("keydown", { ...key, defaultPrevented: true });
  flush();
  assert.equal(messages.length, 3);
  assert.match(messages[1], /^exo-key:down:66:0:\d+$/);
  assert.match(messages[2], /^exo-key:down:66:0:\d+$/);
  assert.notEqual(messages[1], messages[2]);
});

test("a frame sends no key data to its parent and accepts only a current host ticket", () => {
  const parentMessages = [];
  const parent = { postMessage: data => parentMessages.push(data) };
  const { window, messages, flush, ack, focus } = documentKeys({ parent });
  focus(true);
  const key = { isTrusted: true, keyCode: 76, ctrlKey: true };
  window.fire("keydown", key);
  flush();
  const old = messages[0];
  assert.match(old, /^exo-key:down:76:0:\d+$/);
  window.fire("blur");
  window.fire("focus");
  window.fire("keydown", { ...key, defaultPrevented: true });
  flush();
  ack(old, "201");
  ack(messages[1], "202");
  assert.equal(messages.length, 2);
  window.fire("keydown", key);
  const fresh = messages[2];
  ack(fresh, "203");
  flush();
  ack(fresh, "203");
  assert.deepEqual(messages.slice(3), [fresh.replace(":down:", ":return:") + ":203"]);
  assert.equal(JSON.stringify(parentMessages).includes("exo-key:"), false);
  assert.equal(parentMessages.some(m => Object.hasOwn(m, "__exoKey")), false);
});

test("a capture before navigation and a forged top-level relay both expire", () => {
  const { window, messages, flush, ack } = documentKeys();
  window.fire("message", { source: {}, data: { __exoKey: "exo-key:down:76:0:123" } });
  window.fire("keydown", { isTrusted: true, keyCode: 76, ctrlKey: true });
  flush();
  window.fire("pagehide");
  ack(messages[1]);
  assert.equal(messages.length, 2);
});

test("an unfocused document never offers a chord or exposes the native sender to page code", () => {
  const { window, messages, wire, choose, flush, ack, focus } = documentKeys();
  const key = { isTrusted: true, keyCode: 76, ctrlKey: true };
  const intercepted = [];
  window.chrome.webview.postMessage = m => intercepted.push(m);
  focus(false);
  window.fire("keydown", key);
  focus(true);
  choose({ tagName: "IFRAME", contentWindow: { postMessage() {} } });
  window.fire("keydown", key);
  flush();
  assert.equal(messages.some(m => typeof m === "string"), false);
  choose({ tagName: "TEXTAREA" });
  window.fire("keydown", key);
  ack(messages.at(-1));
  flush();
  assert.deepEqual(intercepted, []);
  assert.match(wire.at(-1), /^exo-key:726188:return:76:0:\d+:42$/);
  assert.equal(wire.every(msg => msg.startsWith("exo-key:726188:")), true);
});

test("trusted middle-click and Ctrl+click only hint at keeping the matching web link in the background", () => {
  const href = "https://example.test/words?term=a&fmt=%C3%A9#links";
  const anchor = { localName: "a", href, protocol: "https:", username: "", password: "" };
  const nested = { localName: "strong" };
  const event = { isTrusted: true, button: 0, ctrlKey: true, composedPath: () => [nested, anchor] };
  const { window, wire } = documentKeys();
  wire.length = 0;
  for (const change of [{ isTrusted: false }, { button: 2 }, { shiftKey: true }, { metaKey: true },
    { altKey: true }, { ctrlKey: false }, { composedPath: () => [nested] }, { defaultPrevented: true }]) {
    window.fire("click", { ...event, ...change });
  }
  for (const change of [{ protocol: "javascript:" }, { password: "secret" }, { username: "name" }, { localName: "button" }]) {
    window.fire("click", { ...event, composedPath: () => [{ ...anchor, ...change }] });
  }
  assert.deepEqual(wire, []);
  const prefix = "exo-key:726188:background:";
  window.fire("click", event);
  assert.deepEqual(wire, [prefix + href]);
  window.fire("click", { ...event, shiftKey: true }); // an earlier click may have been canceled
  assert.deepEqual(wire, [prefix + href, prefix]);
  window.fire("auxclick", { ...event, ctrlKey: false, button: 1, composedPath: () => [{ ...anchor, localName: "area" }] });
  assert.deepEqual(wire, [prefix + href, prefix, prefix + href]);
  assert.equal(event.defaultPrevented, undefined);
  const frame = documentKeys({ parent: { postMessage() {} } });
  frame.window.fire("auxclick", { ...event, ctrlKey: false, button: 1 });
  assert.deepEqual(frame.wire, [prefix + href]);
});

test("a page canceling a captured middle-click withdraws its hint before the next popup", () => {
  const { window, wire, flush } = documentKeys();
  const event = href => ({ isTrusted: true, button: 1, composedPath: () => [{ localName: "a", protocol: "https:", href }] });
  let first = event("https://example.test/first");
  window.fire("auxclick", first);
  first.defaultPrevented = true;
  flush();
  const prefix = "exo-key:726188:background:";
  assert.equal(wire.at(-1), prefix);
  first = event("https://example.test/first");
  window.fire("auxclick", first);
  first.defaultPrevented = true;
  window.fire("auxclick", event("https://example.test/second"));
  flush();
  assert.equal(wire.at(-1), prefix + "https://example.test/second");
});
