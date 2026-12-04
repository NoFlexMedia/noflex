# Plugin licensing

NoFlex is licensed under AGPL-3.0-only. WASM plugins that NoFlex loads are independent works: their authors may distribute them under any license, proprietary included, and loading a plugin doesn't extend the AGPL to it.

This is the project's good-faith reading of its own license boundary, not legal advice.

## Basis

- A plugin is a standalone WebAssembly component loaded across the WIT (WebAssembly Interface Types) boundary. It shares no source with NoFlex, isn't linked statically or dynamically against its binary, and shares no address space at compile time.
- Plugins talk to the server only through capability-typed function calls and streams.
- The FSF treats programs that communicate over a network protocol as separate works, not derivative ones. The WIT contract is the same kind of interface, so a plugin is a separate program exchanging data with NoFlex.

## For plugin authors

- License your plugin however you like: Apache-2.0, MIT, BSD, GPL, AGPL, or proprietary.
- You don't have to publish source unless your license requires it.
- You may sell plugins or distribute them commercially.
- A plugin that pulls NoFlex code in as a Cargo dependency, instead of reaching it through the WIT boundary, is under the AGPL. The plugin SDK exposes WIT types, not NoFlex's domain crates.

## For operators

- Running plugins under any license doesn't change your obligations under NoFlex's AGPL.
- The AGPL still covers NoFlex itself: if you modify it and run it as a network service, offer users the modified source.
- This reading covers the WASM plugin runtime only. A fork that loads plugins in-process draws a different boundary.

Ask questions in an issue on the repository.
