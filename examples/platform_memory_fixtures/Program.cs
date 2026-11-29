using Platform.Memory;

if (args.Length != 1 || !BitConverter.IsLittleEndian)
{
    throw new ArgumentException("Pass the fixture directory on a little-endian system.");
}

var directory = Directory.CreateDirectory(args[0]);
WriteFixture(Path.Combine(directory.FullName, "empty.bin"), [], []);
WriteFixture(Path.Combine(directory.FullName, "u64-aligned.bin"), [1, 2, 0], []);
WriteFixture(Path.Combine(directory.FullName, "u64-partial.bin"), [1, 2, 3], [0xA5, 0x5A]);

static unsafe void WriteFixture(string path, ulong[] values, byte[] tail)
{
    File.Delete(path);
    var arrayBytes = values.Length * sizeof(ulong);
    var usedBytes = arrayBytes + tail.Length;
    using (var mapped = new FileMappedResizableDirectMemory(path))
    {
        mapped.UsedCapacity = usedBytes;
        var data = (byte*)mapped.Pointer.ToPointer();
        values.AsSpan().CopyTo(new Span<ulong>(data, values.Length));
        tail.AsSpan().CopyTo(new Span<byte>(data + arrayBytes, tail.Length));
    }

    if (new FileInfo(path).Length != usedBytes)
    {
        throw new IOException($"{path} was not truncated to {usedBytes} bytes on dispose.");
    }
}
