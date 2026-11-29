# C# Platform.Memory fixtures

The [generator](../../../examples/platform_memory_fixtures/Program.cs) writes
these files through `FileMappedResizableDirectMemory` from
[Platform.Memory 0.4.1](https://www.nuget.org/packages/Platform.Memory/0.4.1).
It writes the values through the mapped pointer and then disposes the mapping,
which truncates each file to `UsedCapacity` bytes. The fixture bytes are
little-endian because they were written on a little-endian host.

| File | Length | Contents |
| --- | --- | --- |
| `empty.bin` | 0 bytes | Empty mapping |
| `u64-aligned.bin` | 24 bytes | Three `ulong` values `[1, 2, 0]` |
| `u64-partial.bin` | 26 bytes | Three `ulong` values `[1, 2, 3]` followed by `A5 5A` |

Regenerate the fixtures from the repository root with the .NET 10 SDK on a
little-endian host.

```sh
dotnet run --project examples/platform_memory_fixtures \
  --artifacts-path target/platform-memory-fixtures -- tests/fixtures/platform-memory
```

The Rust integration test uses temporary copies because `FileMapped::open`
can extend files to its minimum size. Running the test requires only Rust.
