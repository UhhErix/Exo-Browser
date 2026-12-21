// Run against an already maximized development build with a paired scratch
// profile. It uses only the matching CLI, an existing token and a loopback site.
const assert = require("node:assert/strict");
const { execFile } = require("node:child_process");
const { createHash } = require("node:crypto");
const { once } = require("node:events");
const fs = require("node:fs");
const http = require("node:http");
const os = require("node:os");
const path = require("node:path");
const exec = require("node:util").promisify(execFile);

const name = "Coding agent";
const build = path.resolve(__dirname, "..", ".cargo-target");
const exe = path.resolve(process.argv[2] || path.join(build, "release", "exo-agent.exe"));

function inside(root, file) {
  // Windows can put an 8.3 alias in TEMP and a long name in the profile.
  const rel = path.relative(fs.realpathSync.native(root), fs.realpathSync.native(file));
  return rel && rel !== ".." && !rel.startsWith(".." + path.sep) && !path.isAbsolute(rel);
}

function preflight() {
  const profile = process.env.EXO_BROWSER_DATA;
  assert.ok(process.platform === "win32", "This live check requires WebView2 on Windows");
  assert.ok(profile && path.isAbsolute(profile) && inside(os.tmpdir(), profile),
    "Set EXO_BROWSER_DATA to an absolute scratch profile below the Windows temporary directory");
  // Exo uses TEMP\\ExoBrowser when LOCALAPPDATA isn't available. Reserve
  // the default folder name even under TEMP, including its short alias.
  for (const folder of [profile, fs.realpathSync.native(profile)]) {
    assert.notEqual(path.basename(folder).toLowerCase(), "exobrowser", "Use a dedicated scratch folder. ExoBrowser is reserved.");
  }
  const browser = path.join(path.dirname(exe), "exo-browser.exe");
  assert.ok(path.basename(exe) === "exo-agent.exe" && inside(build, exe) && inside(build, browser),
    "Use a paired development build");
  const key = createHash("sha256").update(name).digest("hex").slice(0, 32);
  const token = path.join(profile, "agents", `coding-agent-${key}.token`);
  assert.ok(fs.statSync(token, { throwIfNoEntry: false })?.isFile() && inside(profile, token),
    "Pair Coding agent in this scratch profile first");
}

async function call(args, expected = 0) {
  let status = 0, stdout;
  try {
    ({ stdout } = await exec(exe, ["--as", name, "--json", ...args], { windowsHide: true, timeout: 35000 }));
  } catch (err) {
    if (err.killed || !Number.isInteger(err.code)) throw err;
    status = err.code;
    stdout = err.stdout;
  }
  const reply = JSON.parse(stdout);
  assert.equal(status, expected, `${args[0]} step ${reply.step ?? "-"}: ${reply.error || "unexpected success"}`);
  assert.equal(reply.ok, !expected);
  return reply;
}

// A real browser is necessary: a JS test double can't establish the order
// of preloads, key dispatch, shadow retargeting or Chromium's input events.
const page = `<!doctype html><meta charset="utf-8"><title>Delivery</title>
<style>input,button,[contenteditable],a{display:block;padding:8px;margin:8px}</style>
<h1 id="result">Ready</h1>
<input aria-label="Query" id="query">
<textarea aria-label="Comment"></textarea>
<div contenteditable="true" aria-label="Draft">old</div>
<div contenteditable="plaintext-only" aria-label="Plain">old</div>
<div id="open"></div>
<input aria-label="Private" type="password" autocomplete="off" id="private">
<input aria-label="Canceled" id="refuse">
<input aria-label="Leave on clear" id="leave">
<input aria-label="Light" type="radio" name="theme" checked>
<input aria-label="Dark" type="radio" name="theme">
<button id="submit"><span>Save</span></button>
<a href="/next">Next page</a>
<iframe title="First" src="/child"></iframe>
<iframe title="Second" src="/child"></iframe>
<script>
const node = id => document.getElementById(id);
let unexpected;
const report = value => node("result").textContent = unexpected || value;
const fail = (target, type) => {
  if (unexpected) return;
  unexpected = "Unexpected " + target + " " + type;
  report(unexpected);
  // This page may be closed as part of the interruption. Preserve the
  // verdict outside it before returning from the event.
  const receipt = new XMLHttpRequest();
  receipt.open("POST", "/unexpected/" + target + "/" + type, false);
  receipt.send();
};
node("open").attachShadow({mode:"open"}).innerHTML = '<input aria-label="Inner">';
node("refuse").onbeforeinput = e => e.preventDefault();
node("leave").onkeydown = e => {
  if (e.key === "Backspace") { e.preventDefault(); location.replace("/next"); }
};
node("submit").onclick = () => { location.hash = "saved"; report("Saved"); };
const events = ["keydown", "keypress", "beforeinput", "input", "keyup"];
for (const type of events) {
  window.addEventListener(type, e => {
    if (e.target === node("private")) { fail("password", type); e.stopImmediatePropagation(); }
  }, true);
}
node("query").onkeydown = e => {
  if (e.key === "m") { document.doctype.remove(); report("Removed doctype"); }
  if (e.key === "x") { node("private").focus(); report("Redirected"); }
  if (e.key === "y" || e.key === "z") {
    const [first, second] = document.querySelectorAll("iframe");
    const child = second.contentDocument;
    child.open();
    child.write('<input type="password" autocomplete="off">');
    child.close();
    for (const [index, frame] of [["first", first], ["second", second]]) {
      for (const type of events) {
        frame.contentWindow.addEventListener(type, e => { fail(index, type); e.stopImmediatePropagation(); }, true);
      }
    }
    const inner = child.querySelector("input");
    if (e.key === "z") {
      let count = 0;
      // The fifth focus crosses the retry limit. Block the renderer
      // there: Exo must be able to retire it without a JS receipt.
      inner.onfocus = () => {
        if (count !== 4) return;
        const hold = new XMLHttpRequest();
        hold.open("POST", "/hold", false);
        hold.send();
      };
      inner.onblur = () => { if (++count <= 14) queueMicrotask(() => inner.focus()); };
    }
    first.contentWindow.focus();
    inner.focus();
    report("Moved to child");
  }
};
</script>`;

async function withPage(url, run) {
  const prior = new Set((await call(["tabs"])).tabs.map(p => p.tab));
  let tab;
  try {
    const opened = await call(["open", url]);
    tab = opened.out[0].text.match(/^tab (\d+)/)[1];
    await run(tab);
  } finally {
    // An interrupted page may already have been retired. If open failed
    // after creation, recover only a new page at this exact fixture URL.
    const { tabs } = await call(["tabs"]);
    const ours = tabs.filter(p => !prior.has(p.tab) && (tab ? String(p.tab) === tab : p.url === url));
    for (const page of ours) await call(["close", String(page.tab)]);
  }
}

async function earlyKeys(url) {
  await withPage(url + "blank", async tab => {
    const reply = await call(["press", tab, "ArrowDown", "--no-wait", "--snap"]);
    assert.match(reply.out.at(-1).text, /# Opened ArrowDown/);
  });
  await withPage(url, async tab => {
    const reply = await call(["press", tab, "name=Query", "a", "--no-wait", "--snap"]);
    assert.match(reply.out.at(-1).text, /textbox "Query" .*value="a" focused/);
    const interrupted = await call(["press", tab, "name=Query", "z", "--no-wait"], 1);
    assert.match(interrupted.error, /^input interrupted:/);
    assert.ok(!(await call(["tabs"])).tabs.some(p => String(p.tab) === tab));
  });
  console.log("PASS early keys on empty and populated pages, bounded frame refocus and page retirement");
}

async function requestedLinks(url) {
  const child = url + "linked";
  const unsolicited = url + "unasked";
  const children = async () => (await call(["tabs"])).tabs.filter(p => p.url === child || p.url === unsolicited);
  try {
    await withPage(url + "links", async tab => {
      await call(["wait", tab, "Links ready", "--timeout", "3000"]);
      assert.equal((await children()).length, 0, "A script opened a page without a user action");
      await call(["click", tab, "name=Requested link"]);
      const opened = await children();
      assert.deepEqual(opened.map(p => p.url), [child], "Only the clicked destination should open");
      await call(["wait", String(opened[0].tab), "Requested destination", "--timeout", "3000"]);
      assert.match((await call(["snap", tab])).out[0].text, /Links ready/);
    });
  } finally {
    // The server uses a fresh loopback port; leave unrelated pages alone.
    for (const page of await children()) await call(["close", String(page.tab)]);
  }
  console.log("PASS blocked unsolicited windows and kept the requested tab with the agent");
}

async function exercise(url) {
  await withPage(url, async tab => {
    await call(["fill", tab, "name=Leave on clear", "sample"]);
    const steps = [
      { do: "fill", tab, name: "Leave on clear", text: "" },
      { do: "snapshot", tab },
    ];
    const reply = await call(["run", JSON.stringify(steps)], 1);
    assert.equal(reply.step, 0);
    assert.match(reply.error, /^not_delivered:/);
    await call(["wait", tab, "Arrived", "--timeout", "3000"]);
    assert.match((await call(["snap", tab])).out[0].text, /# Arrived/);
    console.log("PASS navigating during a canceled clear stops the batch without losing the new page");
  });
  await withPage(url, async tab => {
    // Start the batch immediately: waiting for a click or a screenshot
    // could hide a dropped Backspace before the page's first paint.
    const snap = async () => (await call(["snap", tab])).out[0].text;
    for (const name of ["Query", "Comment", "Draft", "Plain", "Inner"]) {
      const steps = ["Edited", "Edited", "", ""].flatMap(text => [
        { do: "fill", tab, role: "textbox", name, text },
        { do: "snapshot", tab, match: name },
      ]);
      const { out } = await call(["run", JSON.stringify(steps)]).catch(error => {
        throw new Error(`${name}: ${error.message}`);
      });
      assert.equal(out.length, 4);
      for (const [i, result] of out.entries()) {
        const field = result.text.split("\n").find(l => l.includes(`textbox "${name}"`));
        assert.ok(field && field.includes("focused"), name);
        assert.equal(field.includes('value="Edited"'), i < 2, name);
        if (i >= 2) assert.doesNotMatch(field, /value=/);
      }
    }
    console.log("PASS repeated fill and clear: input, textarea, rich, plaintext, open shadow");
    const press = (...args) => call(["press", tab, ...args]);
    const typed = await press("name=Query", "m", "--no-wait", "--snap");
    assert.match(typed.out.at(-1).text, /# Removed doctype/);
    assert.match(typed.out.at(-1).text, /textbox "Query" .*value="m" focused/);
    await press("role=radio", "name=Light", "ArrowDown", "--no-wait");
    assert.match(await snap(), /radio "Dark" .*checked focused/);
    assert.match((await call(["fill", tab, "name=Canceled", "discard"], 1)).error, /^not_delivered:/);
    for (const [key, expected] of [["x", "Redirected"], ["y", "Moved to child"]]) {
      const reply = await call(["press", tab, "name=Query", key, "--no-wait"], 1);
      assert.match(reply.error, /^not_focused:/);
      const state = await snap();
      assert.doesNotMatch(state, /Unexpected|••••/);
      assert.ok(state.includes("# " + expected));
    }
    console.log("PASS doctype removal, radio navigation, canceled fill, protected fields and repeated frame redirects");
    const saved = await press("role=button", "name=Save", "Enter", "--nav", "--snap", "--match", "Saved");
    assert.match(saved.out.at(-1).text, /# Saved/);
    const ref = (await snap()).match(/link "Next page" \[(e\d+)\]/)[1];
    const next = await press(ref, "Enter", "--nav", "--snap");
    assert.match(next.out.at(-1).text, /# Arrived/);
    assert.match((await call(["press", tab, ref, "Enter"], 1)).error, /^stale_ref:/);
    console.log("PASS targeted keys, same-document and full navigation, stale reference rejection");
  });
}

async function main() {
  preflight();
  assert.equal((await call(["tabs"])).tabs.length, 0, "Start with no open Coding agent pages");
  let unexpected, stalled = false, expired = false;
  const server = http.createServer((request, response) => {
    const host = `127.0.0.1:${server.address().port}`;
    if (request.method === "POST" && request.headers.host === host &&
        /^\/unexpected\/(password|first|second)\/(keydown|keypress|beforeinput|input|keyup)$/.test(request.url)) {
      unexpected ||= request.url;
      response.writeHead(204, { Connection: "close" }).end();
      return;
    }
    if (request.method === "POST" && request.headers.host === host && request.url === "/hold") {
      stalled = true;
      // Bound failure, even when checking a build without early retirement.
      const timer = setTimeout(() => {
        expired = true;
        response.writeHead(204, { Connection: "close" }).end();
      }, 4000);
      response.once("close", () => clearTimeout(timer));
      return;
    }
    const html = {
      "/links": `<!doctype html><title>Opening links</title><a target="_blank" href="/linked">Requested link</a>
        <h1></h1><script>window.open("/unasked"); document.querySelector("h1").textContent = "Links ready";</script>`,
      "/linked": "<h1>Requested destination</h1>",
      "/unasked": "<h1>Unsolicited</h1>",
      "/": page, "/child": "<!doctype html>", "/next": "<h1>Arrived</h1>",
      "/blank": `<!doctype html><title>Ready</title><script>
        onkeydown = e => {
          const heading = document.createElement("h1");
          heading.textContent = "Opened " + e.key;
          document.body.append(heading);
        };
      </script><body></body>`,
    }[request.url];
    if (request.method !== "GET" || request.headers.host !== host || typeof html !== "string") {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store", Connection: "close" });
    response.end(html);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  try {
    const url = `http://127.0.0.1:${server.address().port}/`;
    await earlyKeys(url);
    assert.equal(unexpected, undefined);
    assert.ok(stalled, "The refocusing child did not reach the guard limit");
    assert.ok(!expired, "Retiring the page waited for the stalled renderer");
    console.log("PASS retired an agent page while its renderer was blocked");
    await requestedLinks(url);
    await exercise(url);
    assert.equal(unexpected, undefined);
  } finally {
    server.close();
    server.closeAllConnections();
  }
  assert.equal((await call(["tabs"])).tabs.length, 0);
  console.log("PASS closed all test pages");
}

main().catch(error => { console.error(error.message); process.exitCode = 1; });
