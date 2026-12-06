# noflex-crypto

Encryption at rest for Photos: key files, wrapped keys, and the sealed file format. `noflex-server/src/photos/` is the caller; its rules for what gets sealed and under which key are in its own `AGENTS.md`. A library may keep its files plain, so the server decides whether a file is sealed by its name, never by looking for this format's header.

## The sealed file format (`src/stream.rs`)

- **XChaCha20-Poly1305, a fresh random nonce per segment.** A file is a header (`NFXE`, version, log2 segment length, salt) and fixed 64 KiB segments, each `nonce[24] | ciphertext | tag[16]`. Every segment, a resealed one included, takes its nonce from the OS (`getrandom`); never derive one from a counter or position, as resuming relies on not tracking which were used.
- **A segment's place is bound in its AAD, not its nonce.** Each segment authenticates the header, its index (u64) and whether it's the last. Keep all three: the index stops reordering and duplication, the last flag stops truncation, and the header's salt (with the file id, through the key) stops moving segments between files. `stream::tests` has a test per attack; a format change keeps them passing.
- **Segments stay fixed-size, but the last**, so segment `i` is at a computed offset and a range read opens only the segments it covers. Nothing may make a segment's position depend on another's contents.
- **The file key is HKDF-SHA256 of the data key, salted by the header's salt, over the file id.** A sealed file never takes another id; see `noflex-server`'s rules.
- **Unknown versions and segment sizes are refused** as `CryptoError::Corrupt`, at open and at resume. There's one format.
- **Resuming authenticates.** `resume_point` goes by length, for telling a client how far it got; `resume_point_in` opens the last whole segment and steps back until one opens as a middle segment, so a torn write or a finished last segment is dropped and sealed again. Carry on only from `resume_point_in`, after cutting the file to its `keep`.

## Keys

- **Wrapped keys are XChaCha20-Poly1305 with a random 24-byte nonce** (`wrap_key`), bound to a context the caller passes. A context names what's wrapped and whose (a label and the owning row's id), so a wrapped key can't be moved to another row.
- **A passphrase-wrapped key** (`src/passphrase.rs`) is Argon2id keyed by a pepper derived from the server key, with its cost and salt bound into the wrap. Costs past the caps are refused before any work.
- **Every key is wiped when dropped** (`SecretKey`, and the ciphers via `chacha20poly1305`'s `zeroize` feature), and intermediate key material is zeroized where it's made. A key never prints.
