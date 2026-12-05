// SPDX-License-Identifier: AGPL-3.0-only
//
// The pieces of a server's address that take the most presses, offered as the address
// reaches the point where each would go.

const ENDINGS = [".com", ".net", ".org", ".local"];

export function addressShortcuts(address: string): string[] {
  const scheme = /^[a-z][a-z\d+.-]*:\/\//i.exec(address)?.[0] ?? "";
  const host = address.slice(scheme.length);
  if (!host) return scheme ? ["192.168."] : ["https://", "http://", "192.168."];
  // An address, a port or a path has nowhere for an ending to go.
  if (/^[\d.]+$/.test(host) || /[:/]/.test(host)) return [];
  if (ENDINGS.some((ending) => host.toLowerCase().endsWith(ending))) return [];
  return ENDINGS;
}
