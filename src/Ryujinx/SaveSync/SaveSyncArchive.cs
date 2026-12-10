using System;
using System.Collections.Generic;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Security.Cryptography;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace Ryujinx.SaveSync;

/// <summary>
/// Creates and restores ZIP snapshots using the same relative-path inventory as
/// SaveSyncManifest.swift. The caller must only invoke restore while the game is stopped.
/// </summary>
public static class SaveSyncArchive
{
    public const long MaximumArchiveSize = 512L * 1024 * 1024;
    private const int BufferSize = 1024 * 1024;

    public static async Task<(long ByteSize, string Sha256)> CreateAsync(
        string saveDirectory,
        string archivePath,
        CancellationToken cancellationToken = default)
    {
        string root = Path.GetFullPath(saveDirectory);
        if (!Directory.Exists(root))
            throw new DirectoryNotFoundException(root);

        string archiveFullPath = Path.GetFullPath(archivePath);
        Directory.CreateDirectory(Path.GetDirectoryName(archiveFullPath)!);
        if (File.Exists(archiveFullPath))
            File.Delete(archiveFullPath);

        long totalBytes = 0;
        try
        {
            await using (var output = new FileStream(
                archiveFullPath, FileMode.CreateNew, FileAccess.ReadWrite, FileShare.None,
                BufferSize, useAsync: true))
            using (var zip = new ZipArchive(output, ZipArchiveMode.Create, leaveOpen: true))
            {
                foreach (string file in EnumerateSaveFiles(root)
                             .OrderBy(path => Path.GetRelativePath(root, path), StringComparer.Ordinal))
                {
                    cancellationToken.ThrowIfCancellationRequested();
                    var info = new FileInfo(file);
                    if ((info.Attributes & FileAttributes.ReparsePoint) != 0)
                        throw new InvalidDataException($"Save contains a link or reparse point: {file}");

                    string relativePath = Path.GetRelativePath(root, file)
                        .Replace(Path.DirectorySeparatorChar, '/')
                        .Replace(Path.AltDirectorySeparatorChar, '/');
                    string relative = NormalizeRelativePath(relativePath);
                    totalBytes = checked(totalBytes + info.Length);
                    if (totalBytes > MaximumArchiveSize)
                        throw new InvalidDataException("Save data exceeds the 512 MiB snapshot limit.");

                    ZipArchiveEntry entry = zip.CreateEntry(relative, CompressionLevel.Optimal);
                    await using Stream source = new FileStream(
                        file, FileMode.Open, FileAccess.Read, FileShare.Read,
                        BufferSize, useAsync: true);
                    await using Stream destination = entry.Open();
                    await source.CopyToAsync(destination, BufferSize, cancellationToken).ConfigureAwait(false);
                }
            }

            var archiveInfo = new FileInfo(archiveFullPath);
            if (archiveInfo.Length > MaximumArchiveSize)
                throw new InvalidDataException("Compressed save archive exceeds the 512 MiB limit.");

            string digest = await ComputeSha256Async(archiveFullPath, cancellationToken).ConfigureAwait(false);
            return (archiveInfo.Length, digest);
        }
        catch
        {
            if (File.Exists(archiveFullPath))
                File.Delete(archiveFullPath);
            throw;
        }
    }

    /// <summary>
    /// Extracts into a new/empty staging directory and verifies every file against
    /// the manifest inventory. It never writes directly into the live save directory.
    /// </summary>
    public static async Task ExtractAndVerifyAsync(
        string archivePath,
        string stagingDirectory,
        JsonElement manifest,
        CancellationToken cancellationToken = default)
    {
        var archiveInfo = new FileInfo(archivePath);
        if (!archiveInfo.Exists || archiveInfo.Length > MaximumArchiveSize)
            throw new InvalidDataException("Save archive is missing or exceeds the size limit.");

        JsonElement filesElement = manifest.GetProperty("files");
        var expected = new Dictionary<string, (long Size, string Sha256)>(StringComparer.Ordinal);
        long expectedTotal = 0;
        foreach (JsonElement record in filesElement.EnumerateArray())
        {
            string path = NormalizeRelativePath(record.GetProperty("path").GetString()
                ?? throw new InvalidDataException("Manifest contains an empty path."));
            long size = record.GetProperty("size").GetInt64();
            string sha = record.GetProperty("sha256").GetString() ?? string.Empty;
            if (size < 0 || !IsSha256(sha) || !expected.TryAdd(path, (size, sha.ToLowerInvariant())))
                throw new InvalidDataException($"Invalid or duplicate manifest entry: {path}");
            expectedTotal = checked(expectedTotal + size);
            if (expectedTotal > MaximumArchiveSize)
                throw new InvalidDataException("Manifest exceeds the snapshot size limit.");
        }

        string staging = Path.GetFullPath(stagingDirectory);
        if (Directory.Exists(staging))
        {
            if (Directory.EnumerateFileSystemEntries(staging).Any())
                throw new IOException("Save staging directory must be empty.");
        }
        else
        {
            Directory.CreateDirectory(staging);
        }

        var seen = new HashSet<string>(StringComparer.Ordinal);
        long extractedTotal = 0;
        try
        {
            using var input = new FileStream(archivePath, FileMode.Open, FileAccess.Read, FileShare.Read);
            using var zip = new ZipArchive(input, ZipArchiveMode.Read, leaveOpen: false);

            foreach (ZipArchiveEntry entry in zip.Entries)
            {
                cancellationToken.ThrowIfCancellationRequested();
                if (string.IsNullOrEmpty(entry.Name))
                    continue;

                string relative = NormalizeRelativePath(entry.FullName);
                if (!seen.Add(relative) || !expected.TryGetValue(relative, out var record))
                    throw new InvalidDataException($"Unexpected or duplicate archive entry: {relative}");

                // Unix file type 0120000 denotes a symbolic link.
                int unixType = (entry.ExternalAttributes >> 16) & 0xF000;
                if (unixType == 0xA000)
                    throw new InvalidDataException($"Archive contains a symbolic link: {relative}");

                if (entry.Length != record.Size)
                    throw new InvalidDataException($"File size mismatch: {relative}");

                extractedTotal = checked(extractedTotal + entry.Length);
                if (extractedTotal > MaximumArchiveSize)
                    throw new InvalidDataException("Extracted save exceeds the snapshot size limit.");

                string destination = Path.GetFullPath(Path.Combine(staging,
                    relative.Replace('/', Path.DirectorySeparatorChar)));
                string prefix = staging.EndsWith(Path.DirectorySeparatorChar.ToString(), StringComparison.Ordinal)
                    ? staging
                    : staging + Path.DirectorySeparatorChar;
                if (!destination.StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
                    throw new InvalidDataException($"Archive path escapes staging directory: {relative}");

                Directory.CreateDirectory(Path.GetDirectoryName(destination)!);
                await using (Stream source = entry.Open())
                await using (var output = new FileStream(
                    destination, FileMode.CreateNew, FileAccess.Write, FileShare.None,
                    BufferSize, useAsync: true))
                {
                    await source.CopyToAsync(output, BufferSize, cancellationToken).ConfigureAwait(false);
                }

                string actualHash = await ComputeSha256Async(destination, cancellationToken).ConfigureAwait(false);
                if (!string.Equals(actualHash, record.Sha256, StringComparison.OrdinalIgnoreCase))
                    throw new InvalidDataException($"Save checksum mismatch: {relative}");
            }

            if (seen.Count != expected.Count)
                throw new InvalidDataException("Archive is missing one or more files listed in the manifest.");
        }
        catch
        {
            if (Directory.Exists(staging))
                Directory.Delete(staging, recursive: true);
            throw;
        }
    }

    public static async Task<string> ComputeSha256Async(
        string filePath,
        CancellationToken cancellationToken = default)
    {
        await using var stream = new FileStream(
            filePath, FileMode.Open, FileAccess.Read, FileShare.Read,
            BufferSize, useAsync: true);
        byte[] hash = await SHA256.HashDataAsync(stream, cancellationToken).ConfigureAwait(false);
        return Convert.ToHexString(hash).ToLowerInvariant();
    }

    private static IEnumerable<string> EnumerateSaveFiles(string root)
    {
        if ((File.GetAttributes(root) & FileAttributes.ReparsePoint) != 0)
            throw new InvalidDataException("Save root cannot be a link or reparse point.");

        var pending = new Stack<string>();
        pending.Push(root);
        while (pending.Count > 0)
        {
            string directory = pending.Pop();
            foreach (string entry in Directory.EnumerateFileSystemEntries(directory))
            {
                FileAttributes attributes = File.GetAttributes(entry);
                if ((attributes & FileAttributes.ReparsePoint) != 0)
                    throw new InvalidDataException($"Save contains a link or reparse point: {entry}");

                if ((attributes & FileAttributes.Directory) != 0)
                    pending.Push(entry);
                else
                    yield return entry;
            }
        }
    }

    private static string NormalizeRelativePath(string path)
    {
        if (string.IsNullOrWhiteSpace(path) || path.IndexOf('\0') >= 0 ||
            path.Contains('\\') || path.StartsWith("/", StringComparison.Ordinal) ||
            Path.IsPathRooted(path) || path.Contains(':'))
            throw new InvalidDataException($"Unsafe save path: {path}");

        string[] segments = path.Split('/');
        if (segments.Any(segment => segment.Length == 0 || segment == "." || segment == ".."))
            throw new InvalidDataException($"Unsafe save path: {path}");

        return string.Join("/", segments);
    }

    private static bool IsSha256(string value)
    {
        return value.Length == 64 && value.All(character =>
            (character >= '0' && character <= '9') || (character >= 'a' && character <= 'f') ||
            (character >= 'A' && character <= 'F'));
    }
}
