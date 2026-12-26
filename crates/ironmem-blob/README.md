# IronMem Blob

This Rust crate lets an application store and recover exact bytes without setting up a SQL database. Pick bounded memory for temporary work or a private directory for records needed after restart. Both backends use the same key for the same original bytes. An application supplies its own implementation of BlobStore to use another storage service.

## Try it

Run `cargo test --locked` from this directory. To use the crate in a local Rust application, add a path dependency pointing to this directory. The example below is exercised by Cargo's documentation tests.

```rust
use ironmem_blob::{Blobs, MemoryStore, hex};
let memory = MemoryStore::new(100, 8 * 1024 * 1024);
let blobs = Blobs::new(&memory, 64 * 1024)?;
let id = blobs.put(b"published draft")?;
assert_eq!(blobs.get(&id)?, b"published draft");
println!("{}", hex(&id));
# Ok::<(), std::io::Error>(())
```

For persistence, use FileStore::open with an existing owner-only directory in place of MemoryStore::new. The directory must support hard links. Writes stage a file and publish it without overwriting an existing object. Repeated writes verify the existing bytes. Use Blobs for verified reads and writes. The low-level BlobStore methods work with encoded frames, so reserve them for backend implementations and transport. Keys must come from a trusted source. A digest checks content, not who wrote it.

## Scope and integration

This crate runs separately from the IronMem server. It does not change how the server stores data.

* The compatibility test reads the original Zstandard fixture from the repository's tests/fixtures/ccr/zstd-0.13.3 directory. Run the tests from a full checkout.
* Keep database-backed replay checks, consent, decision history, dictionary compression, chunk manifests and reference counts in IronMem. This package stores immutable objects. It never reads a production database. No replay state belongs in the temporary backend.
* Set an original object limit between one byte and 64 MiB. Memory quotas count compressed data, excluding index and temporary working space. Use bounded concurrency. Calls are synchronous. Use a blocking worker in an asynchronous app.
* Disk storage contains compressed, unencrypted data. Use a trusted private directory per tenant. The host handles disk quotas, retention and cleanup of abandoned temporary files after interruptions. There is no automatic eviction or deletion.
* Before a production integration, test on each target filesystem and measure memory and throughput on representative objects. Existing Linux tests cover reopening a directory, not crash recovery or power loss.
