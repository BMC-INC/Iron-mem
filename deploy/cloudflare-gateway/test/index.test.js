import assert from "node:assert/strict";
import test from "node:test";

import { handleRequest } from "../src/index.js";

function authenticatedContext() {
  return { access: { getIdentity: async () => ({ email: "owner@example.com" }) } };
}

function fakeEnvironment(handler) {
  return {
    IRONMEM_ORIGIN: {
      fetch: handler,
    },
  };
}

test("fails closed when Cloudflare Access is not attached", async () => {
  let called = false;
  const env = fakeEnvironment(async () => {
    called = true;
    return new Response("unexpected");
  });

  const response = await handleRequest(
    new Request("https://ironmem.example.workers.dev/mcp", { method: "POST" }),
    env,
    {},
  );

  assert.equal(response.status, 403);
  assert.equal(called, false);
  assert.deepEqual(await response.json(), {
    error: {
      code: "ACCESS_REQUIRED",
      message: "Cloudflare Access authentication is required.",
    },
  });
});

test("fails closed when Access has no signed-in user identity", async () => {
  let called = false;
  const env = fakeEnvironment(async () => {
    called = true;
    return new Response("unexpected");
  });

  const response = await handleRequest(
    new Request("https://ironmem.example.workers.dev/mcp", { method: "POST" }),
    env,
    { access: { getIdentity: async () => ({}) } },
  );

  assert.equal(response.status, 403);
  assert.equal(called, false);
  assert.deepEqual(await response.json(), {
    error: {
      code: "ACCESS_IDENTITY_REQUIRED",
      message: "A signed-in Cloudflare Access identity is required.",
    },
  });
});

test("exposes only the MCP path and methods", async () => {
  const env = fakeEnvironment(async () => new Response("unexpected"));
  const context = authenticatedContext();

  const missing = await handleRequest(
    new Request("https://ironmem.example.workers.dev/status"),
    env,
    context,
  );
  assert.equal(missing.status, 404);

  const disallowed = await handleRequest(
    new Request("https://ironmem.example.workers.dev/mcp", { method: "PUT" }),
    env,
    context,
  );
  assert.equal(disallowed.status, 405);
  assert.equal(disallowed.headers.get("allow"), "GET, POST, DELETE");
});

test("forwards only the signed Access assertion and MCP headers", async () => {
  let receivedUrl;
  let receivedInit;
  const env = fakeEnvironment(async (url, init) => {
    receivedUrl = url;
    receivedInit = init;
    return new Response('{"jsonrpc":"2.0","result":{}}', {
      status: 200,
      headers: {
        "content-type": "application/json",
        "mcp-session-id": "session-123",
        "set-cookie": "must-not-leave-origin=true",
        "cf-access-jwt-assertion": "must-not-leave-origin",
      },
    });
  });

  const response = await handleRequest(
    new Request("https://ironmem.example.workers.dev/mcp?ignored=true", {
      method: "POST",
      headers: {
        accept: "application/json, text/event-stream",
        authorization: "Bearer access-token",
        "cf-access-jwt-assertion": "edge-token",
        cookie: "session=secret",
        "content-type": "application/json",
        "mcp-protocol-version": "2025-11-25",
        "mcp-session-id": "session-123",
        "x-forwarded-for": "203.0.113.8",
        "cf-access-authenticated-user-email": "spoofed@example.com",
        "x-ironmem-access-subject": "spoofed-subject",
      },
      body: '{"jsonrpc":"2.0","id":1,"method":"initialize"}',
    }),
    env,
    authenticatedContext(),
  );

  assert.equal(receivedUrl, "http://127.0.0.1:37779/mcp");
  assert.equal(receivedInit.method, "POST");
  assert.equal(receivedInit.headers.get("accept"), "application/json, text/event-stream");
  assert.equal(receivedInit.headers.get("mcp-protocol-version"), "2025-11-25");
  assert.equal(receivedInit.headers.get("mcp-session-id"), "session-123");
  assert.equal(receivedInit.headers.has("authorization"), false);
  assert.equal(receivedInit.headers.get("cf-access-jwt-assertion"), "edge-token");
  assert.equal(receivedInit.headers.has("cf-access-authenticated-user-email"), false);
  assert.equal(receivedInit.headers.has("x-ironmem-access-subject"), false);
  assert.equal(receivedInit.headers.has("cookie"), false);
  assert.equal(receivedInit.headers.has("x-forwarded-for"), false);
  assert.equal(await new Response(receivedInit.body).text(), '{"jsonrpc":"2.0","id":1,"method":"initialize"}');

  assert.equal(response.status, 200);
  assert.equal(response.headers.get("content-type"), "application/json");
  assert.equal(response.headers.get("mcp-session-id"), "session-123");
  assert.equal(response.headers.has("set-cookie"), false);
  assert.equal(response.headers.has("cf-access-jwt-assertion"), false);
});

test("preserves the standard headers required by modern MCP requests", async () => {
  let forwarded;
  const body = JSON.stringify({
    jsonrpc: "2.0",
    id: 1,
    method: "tools/call",
    params: { name: "retrieve_original", arguments: { memory_id: 60218 } },
  });
  const env = fakeEnvironment(async (_url, { headers }) => {
    forwarded = headers;
    return new Response("{}");
  });

  const response = await handleRequest(
    new Request("https://ironmem.example.workers.dev/mcp", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        "mcp-protocol-version": "2026-07-28",
        "mcp-method": "tools/call",
        "mcp-name": "retrieve_original",
      },
      body,
    }),
    env,
    authenticatedContext(),
  );

  assert.equal(response.status, 200);
  assert.equal(forwarded.get("mcp-protocol-version"), "2026-07-28");
  assert.equal(forwarded.get("mcp-method"), "tools/call");
  assert.equal(forwarded.get("mcp-name"), "retrieve_original");
});

test("returns a generic error when the private origin is down", async () => {
  const env = fakeEnvironment(async () => {
    throw new Error("private network details must not escape");
  });

  const response = await handleRequest(
    new Request("https://ironmem.example.workers.dev/mcp"),
    env,
    authenticatedContext(),
  );

  assert.equal(response.status, 503);
  const body = await response.text();
  assert.match(body, /ORIGIN_UNAVAILABLE/);
  assert.doesNotMatch(body, /private network details/);
});

test("preserves temporary verification failure without replaying a write", async () => {
  let requests = 0;
  const env = fakeEnvironment(async () => {
    requests++;
    return new Response("verification unavailable", {
      status: 503,
      headers: { "retry-after": "10", "cache-control": "no-store", "set-cookie": "private" },
    });
  });
  const response = await handleRequest(
    new Request("https://ironmem.example.workers.dev/mcp", { method: "POST", body: "{}" }),
    env,
    authenticatedContext(),
  );
  assert.equal(requests, 1);
  assert.equal(response.status, 503);
  assert.equal(response.headers.get("retry-after"), "10");
  assert.equal(response.headers.get("cache-control"), "no-store");
  assert.equal(response.headers.has("set-cookie"), false);
});

function rpcRequest(rpc) {
  const body = JSON.stringify(rpc);
  return new Request("https://ironmem.example.workers.dev/mcp", {
    method: "POST",
    headers: {
      "content-type": "application/json",
      "content-length": String(Buffer.byteLength(body)),
      "mcp-name": "get_status",
    },
    body,
  });
}

test("retries discovery once on a broken tunnel and preserves the RPC id", async () => {
  for (const name of ["get_status", "list_projects"]) {
    let requests = 0;
    const rpc = { jsonrpc: "2.0", id: 12, method: "tools/call", params: { name } };
    const env = fakeEnvironment(async (_, init) => {
      assert.ok(init.signal);
      assert.deepEqual(await new Response(init.body).json(), rpc);
      if (++requests === 1) {
        if (name === "get_status") throw new Error("tunnel");
        return new Response("", { status: 504 });
      }
      return new Response("{}");
    });
    const response = await handleRequest(rpcRequest(rpc), env, authenticatedContext());
    assert.equal(requests, 2);
    assert.equal(response.status, 200);
  }
});

test("never replays writes or batches even with misleading discovery headers", async () => {
  const write = { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "remember" } };
  for (const rpc of [write, [write], { ...write, params: { name: "unknown" } }]) {
    let requests = 0;
    const env = fakeEnvironment(async (_, init) => {
      requests++;
      assert.deepEqual(await new Response(init.body).json(), rpc);
      throw new Error("ambiguous result");
    });
    const response = await handleRequest(rpcRequest(rpc), env, authenticatedContext());
    assert.equal(response.status, 503);
    assert.equal(requests, 1);
  }
});

test("keeps identity lookup failures separate from an unsigned caller", async () => {
  const ctx = { access: { getIdentity: async () => { throw new Error("private"); } } };
  const response = await handleRequest(rpcRequest({}), {}, ctx);
  assert.equal(response.status, 503);
  assert.doesNotMatch(await response.text(), /private/);
});

test("bounds even a stalled VPC binding and stops after two attempts", async () => {
  const signals = [];
  const env = fakeEnvironment((_, init) => {
    signals.push(init.signal);
    return new Promise(() => {});
  });
  const rpc = { jsonrpc: "2.0", id: 3, method: "tools/list" };
  const response = await handleRequest(rpcRequest(rpc), env, authenticatedContext());
  assert.equal(response.status, 503);
  assert.equal(signals.length, 2);
  assert.ok(signals.every(signal => signal.aborted));
});

test("does not retry an identity rejection or a key refresh cooldown", async () => {
  for (const status of [401, 403, 503]) {
    let requests = 0;
    const env = fakeEnvironment(async () => {
      requests++;
      return new Response("", { status });
    });
    const rpc = { jsonrpc: "2.0", id: 4, method: "initialize" };
    const response = await handleRequest(rpcRequest(rpc), env, authenticatedContext());
    assert.equal(response.status, status);
    assert.equal(requests, 1);
  }
});
