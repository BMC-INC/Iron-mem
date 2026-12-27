const MCP_PATH = "/mcp";
const ORIGIN_URL = "http://127.0.0.1:37779/mcp";
const ALLOWED_METHODS = new Set(["GET", "POST", "DELETE"]);

const REQUEST_HEADERS = [
  "accept",
  "cf-access-jwt-assertion",
  "content-type",
  "last-event-id",
  "mcp-method",
  "mcp-name",
  "mcp-protocol-version",
  "mcp-session-id",
  "user-agent",
];

const RESPONSE_HEADERS = [
  "cache-control",
  "content-type",
  "expires",
  "mcp-session-id",
  "pragma",
  "retry-after",
];

function selectHeaders(source, names) {
  const selected = new Headers();
  for (const name of names) {
    const value = source.get(name);
    if (value !== null) {
      selected.set(name, value);
    }
  }
  return selected;
}

function jsonError(status, code, message) {
  return Response.json(
    { error: { code, message } },
    {
      status,
      headers: {
        "cache-control": "no-store",
      },
    },
  );
}

// Retry only small, stateless discovery requests. MCP headers are caller
// controlled, so inspect the actual JSON-RPC action before replaying bytes.
async function discoveryBody(request) {
  const length = Number(request.headers.get("content-length"));
  if (request.method !== "POST" || !(length > 0 && length <= 16384) ||
      !/^application\/json(?:;|$)/i.test(request.headers.get("content-type") || "")) {
    return null;
  }
  try {
    const bytes = await request.clone().arrayBuffer();
    if (bytes.byteLength !== length) return null;
    const rpc = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
    if (rpc?.jsonrpc !== "2.0" || Array.isArray(rpc)) return null;
    if (rpc.method === "initialize" || rpc.method === "tools/list" ||
        (rpc.method === "tools/call" && ["get_status", "list_projects"].includes(rpc.params?.name))) {
      return bytes;
    }
  } catch {
    // Let the MCP server report invalid input.
  }
  return null;
}

async function forward(origin, init, replay) {
  if (!replay) return origin.fetch(ORIGIN_URL, init);
  for (let attempt = 0; attempt < 2; attempt++) {
    const controller = new AbortController();
    let timer;
    try {
      const deadline = new Promise((_, reject) => {
        timer = setTimeout(() => {
          controller.abort();
          reject(new Error("Discovery timeout"));
        }, 8000);
      });
      const response = await Promise.race([
        origin.fetch(ORIGIN_URL, {
          ...init,
          body: replay.slice(0),
          signal: controller.signal,
        }),
        deadline,
      ]);
      if (attempt || ![502, 504].includes(response.status)) return response;
      response.body?.cancel().catch(() => {});
    } catch (error) {
      if (attempt) throw error;
    } finally {
      clearTimeout(timer);
    }
  }
}

export async function handleRequest(request, env, ctx) {
  if (!ctx.access) {
    return jsonError(
      403,
      "ACCESS_REQUIRED",
      "Cloudflare Access authentication is required.",
    );
  }

  let identity;
  try {
    identity = await ctx.access.getIdentity();
  } catch {
    return jsonError(503, "ACCESS_UNAVAILABLE", "Access identity lookup is unavailable.");
  }
  if (!identity?.email) {
    return jsonError(
      403,
      "ACCESS_IDENTITY_REQUIRED",
      "A signed-in Cloudflare Access identity is required.",
    );
  }

  const url = new URL(request.url);
  if (url.pathname !== MCP_PATH) {
    return jsonError(404, "NOT_FOUND", "Only the /mcp endpoint is available.");
  }

  if (!ALLOWED_METHODS.has(request.method)) {
    return new Response(null, {
      status: 405,
      headers: {
        allow: [...ALLOWED_METHODS].join(", "),
        "cache-control": "no-store",
      },
    });
  }

  // The origin verifies the signed Access assertion. Caller credentials and
  // unsigned identity headers are excluded from the request allowlist.
  const headers = selectHeaders(request.headers, REQUEST_HEADERS);
  const hasBody = request.method !== "GET" && request.method !== "DELETE";

  let upstream;
  try {
    const replay = await discoveryBody(request);
    upstream = await forward(env.IRONMEM_ORIGIN, {
      method: request.method,
      headers,
      body: hasBody ? request.body : undefined,
      redirect: "manual",
    }, replay);
  } catch {
    return jsonError(
      503,
      "ORIGIN_UNAVAILABLE",
      "The local IronMem MCP origin is unavailable.",
    );
  }

  return new Response(upstream.body, {
    status: upstream.status,
    statusText: upstream.statusText,
    headers: selectHeaders(upstream.headers, RESPONSE_HEADERS),
  });
}

export default {
  fetch: handleRequest,
};
