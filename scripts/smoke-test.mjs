// Post-deploy smoke test: checks that a deployed LivePad serves its pages and
// that two WebSocket clients on the same note stay in sync.
//
// Usage: node scripts/smoke-test.mjs [base-url]   (default https://livepad.dev)
// Needs Node 22+ (built-in fetch and WebSocket). Exits non-zero on failure.

const base = (process.argv[2] ?? "https://livepad.dev").replace(/\/$/, "");
const wsBase = base.replace(/^http/, "ws");
const code = "smoke" + Math.random().toString(36).slice(2, 10).replace(/[^a-z0-9]/g, "");
const TIMEOUT_MS = 10_000;

let failed = false;
function check(ok, label) {
  console.log(`${ok ? "ok  " : "FAIL"} ${label}`);
  if (!ok) failed = true;
}

async function status(path, headers = {}) {
  const res = await fetch(base + path, { headers, redirect: "manual" });
  return res.status;
}

// Opens a socket and returns helpers to await the next message of a given type.
function connect() {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(`${wsBase}/ws/${code}`);
    const queue = [];
    const waiters = [];
    ws.onmessage = (e) => {
      const msg = JSON.parse(e.data);
      const i = waiters.findIndex((w) => w.type === msg.type);
      if (i >= 0) waiters.splice(i, 1)[0].resolve(msg);
      else queue.push(msg);
    };
    ws.onerror = () => reject(new Error("WebSocket error"));
    ws.onopen = () =>
      resolve({
        ws,
        next(type) {
          const i = queue.findIndex((m) => m.type === type);
          if (i >= 0) return Promise.resolve(queue.splice(i, 1)[0]);
          return new Promise((res, rej) => {
            waiters.push({ type, resolve: res });
            setTimeout(() => rej(new Error(`timed out waiting for "${type}"`)), TIMEOUT_MS);
          });
        },
      });
  });
}

const page = { "Sec-Fetch-Mode": "navigate", Accept: "text/html" };
check((await status("/", page)) === 200, "GET / serves the notepad");
check((await status(`/${code}`, page)) === 200, "GET /<code> serves the notepad");
check((await status("/terms", page)) === 200, "GET /terms");
check((await status("/privacy", page)) === 200, "GET /privacy");
check((await status(`/ws/${code}`)) === 426, "GET /ws/<code> without upgrade returns 426");
check((await status("/ws/bad-code!")) === 404, "invalid code returns 404");

try {
  const a = await connect();
  check((await a.next("text")).text === "", "client A joins a new, empty note");
  check((await a.next("viewers")).count === 1, "client A sees 1 viewer");

  const b = await connect();
  await b.next("text");
  check((await a.next("viewers")).count === 2, "client A sees client B join");

  const text = `smoke test ${new Date().toISOString()}`;
  a.ws.send(text);
  check((await b.next("text")).text === text, "client B receives client A's edit");

  b.ws.close();
  check((await a.next("viewers")).count === 1, "client A sees client B leave");
  a.ws.close();
} catch (err) {
  check(false, `WebSocket sync: ${err.message}`);
}

console.log(failed ? "\nSmoke test FAILED" : "\nSmoke test passed");
process.exit(failed ? 1 : 0);
