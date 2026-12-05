# Inventory model

One local job represents one account alias and one coherent export. Parts are canonical source roots. The entry key combines part, UTF-8 internal path and archive ordinal; directory input uses its unique relative path. The stable catalog key hashes this tuple with the account alias. File content is indexed independently by SHA-256, size and BLAKE3. One physical output can have multiple logical entries under exact consolidation.

Planning runs in one SQLite transaction. A successful commit marks the plan ready. A failed scan records an error and leaves the job unexecutable. Copying validates the entire source inventory and rechecks every streamed payload against its planned hash. Pending/failed file rows can become verified only after the published bytes match. A restart can discover an already-published file before SQLite recorded its completion. Verification rereads even completed entries. Directories have structural inventory rows without a destination file.

A sidecar retains its own original bytes, digest, candidate target, capture epoch, title, rule and optional media ID. Manual decisions append an event. Album catalog records retain provider metadata and expose unique same-folder membership in a job. Schema 2 allows shared output paths. The current reader accepts both schema versions without modifying an old layout.
