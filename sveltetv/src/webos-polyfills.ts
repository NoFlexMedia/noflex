// SPDX-License-Identifier: AGPL-3.0-only

import "abortcontroller-polyfill/dist/abortcontroller-polyfill-only";
// @ts-expect-error whatwg-fetch does not ship TypeScript declarations.
import { fetch, Headers, Request, Response } from "whatwg-fetch";

// Before Request supported a signal, native fetch ignores it. Use XHR so abort cancels the request.
const NativeRequest = globalThis.Request;
if (globalThis.fetch !== fetch && !(NativeRequest && "signal" in NativeRequest.prototype)) {
  Object.assign(globalThis, { fetch, Headers, Request, Response });
}
