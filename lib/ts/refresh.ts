// SPDX-License-Identifier: AGPL-3.0-only
//
// Trading a refresh token for a new pair, which every browser-based client
// does the same way before its own bookkeeping, and the error a server's
// refusal raises.

/** A request the server answered and refused: GraphQL errors, or a 4xx. */
export class ApiError extends Error {
  constructor(message: string, readonly codes: readonly string[] = [], readonly extensions: Record<string, unknown> = {}) { super(message); this.name = "ApiError"; }
}

export const UNREACHABLE = "NoFlex could not reach the server. Check your connection and try again.";
export const SERVER_UNAVAILABLE = "NoFlex could not reach the server. Check that it is running, then try again.";

export function isConnectionError(message?: string | null): boolean {
  return message === UNREACHABLE || message === SERVER_UNAVAILABLE;
}

export function gatewayUnavailable(status: number): boolean {
  return status === 502 || status === 503 || status === 504;
}

/** What `refreshSession` answers. */
export interface RefreshedSession { token: string; refreshToken: string }

const REFRESH_MUTATION = `mutation Refresh($token: String!) { refreshSession(refreshToken: $token) { token refreshToken } }`;

/**
 * Redeem `token` at `graphqlUrl`. Throws `ApiError` when the server refuses it,
 * and a plain `Error` when it can't be asked or its answer can't be read, so a
 * caller ends the session only on the first.
 */
export async function redeemRefreshToken(graphqlUrl: string, token: string): Promise<RefreshedSession> {
  let response: Response;
  try {
    response = await fetch(graphqlUrl, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ query: REFRESH_MUTATION, variables: { token } }),
    });
  } catch {
    throw new Error(UNREACHABLE);
  }
  if (gatewayUnavailable(response.status)) throw new Error(SERVER_UNAVAILABLE);
  if (response.status >= 400 && response.status < 500) throw new ApiError(`The server returned ${response.status}.`);
  if (!response.ok) throw new Error(`The server returned ${response.status}.`);
  let payload: { data?: { refreshSession?: RefreshedSession }; errors?: { message: string; extensions?: { code?: unknown } }[] };
  try { payload = await response.json(); }
  catch { throw new Error("The server returned an unreadable response."); }
  if (payload.errors?.length) {
    const codes = payload.errors.flatMap((error) => (typeof error.extensions?.code === "string" ? [error.extensions.code] : []));
    throw new ApiError(payload.errors.map((error) => error.message).join("; "), codes);
  }
  if (!payload.data?.refreshSession) throw new Error("The server returned an empty response.");
  return payload.data.refreshSession;
}
