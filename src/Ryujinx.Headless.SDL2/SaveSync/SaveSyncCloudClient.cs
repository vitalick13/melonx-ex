using System;
using System.IO;
using System.Linq;
using System.Net.Http;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace Ryujinx.Headless.SDL2.SaveSync;

/// <summary>
/// HTTP transport for the MeloNX/Ryujinx cloud save-sync API.
/// The access token must belong to the user who owns the saves.
/// Never pass a Supabase secret/service-role key to this class.
/// </summary>
public sealed class SaveSyncCloudClient
{
    private const long MaximumArchiveSize = 512L * 1024 * 1024;
    private readonly HttpClient _http;
    private readonly Uri _projectUri;
    private readonly string _publishableKey;
    private readonly string _accessToken;

    public SaveSyncCloudClient(
        HttpClient http,
        Uri projectUri,
        string publishableKey,
        string accessToken)
    {
        _http = http ?? throw new ArgumentNullException(nameof(http));
        _projectUri = projectUri ?? throw new ArgumentNullException(nameof(projectUri));
        _publishableKey = publishableKey ?? throw new ArgumentNullException(nameof(publishableKey));
        _accessToken = accessToken ?? throw new ArgumentNullException(nameof(accessToken));
    }

    public async Task<Guid> RegisterDeviceAsync(
        string deviceKey,
        string platform,
        string deviceName,
        CancellationToken cancellationToken = default)
    {
        using JsonDocument response = await InvokeAsync(new
        {
            action = "register_device",
            device_key = deviceKey,
            platform,
            device_name = deviceName
        }, cancellationToken).ConfigureAwait(false);

        string? id = response.RootElement.GetProperty("device").GetProperty("id").GetString();
        return Guid.TryParse(id, out Guid deviceId)
            ? deviceId
            : throw new InvalidDataException("Save-sync returned an invalid device identifier.");
    }

    public Task<JsonDocument> GetHeadAsync(
        string titleId,
        string saveDataId,
        string profileId,
        CancellationToken cancellationToken = default)
    {
        return InvokeAsync(new
        {
            action = "get_head",
            title_id = titleId,
            save_data_id = saveDataId,
            profile_id = profileId
        }, cancellationToken);
    }

    /// <summary>
    /// Uploads an already-created ZIP archive. The object path is scoped to the
    /// authenticated Supabase user and is not accepted from caller input.
    /// </summary>
    public async Task UploadArchiveAsync(
        Guid ownerId,
        Guid snapshotId,
        string archivePath,
        CancellationToken cancellationToken = default)
    {
        var file = new FileInfo(archivePath);
        if (!file.Exists || file.Length < 0 || file.Length > MaximumArchiveSize)
            throw new InvalidDataException("Save archive is missing or exceeds the 512 MiB limit.");

        string objectPath = $"{ownerId:D}/{snapshotId:D}.zip";
        string escapedPath = string.Join("/", objectPath.Split('/').Select(Uri.EscapeDataString));
        var requestUri = new Uri(_projectUri, $"/storage/v1/object/melonx-save-snapshots/{escapedPath}");

        await using var stream = new FileStream(
            archivePath,
            FileMode.Open,
            FileAccess.Read,
            FileShare.Read,
            bufferSize: 1024 * 1024,
            useAsync: true);

        using var request = new HttpRequestMessage(HttpMethod.Post, requestUri);
        AddAuthHeaders(request);
        request.Headers.TryAddWithoutValidation("x-upsert", "false");
        request.Content = new StreamContent(stream);
        request.Content.Headers.ContentType = new System.Net.Http.Headers.MediaTypeHeaderValue("application/zip");

        using HttpResponseMessage response = await _http.SendAsync(
            request,
            HttpCompletionOption.ResponseHeadersRead,
            cancellationToken).ConfigureAwait(false);
        await EnsureSuccessAsync(response, cancellationToken).ConfigureAwait(false);
    }

    public async Task<JsonDocument> CommitSnapshotAsync(
        Guid deviceId,
        Guid snapshotId,
        string titleId,
        string saveDataId,
        string profileId,
        Guid? parentSnapshotId,
        string archiveSha256,
        JsonElement manifest,
        long byteSize,
        CancellationToken cancellationToken = default)
    {
        if (archiveSha256.Length != 64 || !IsLowerHex(archiveSha256) ||
            byteSize < 0 || byteSize > MaximumArchiveSize)
            throw new InvalidDataException("Invalid archive checksum or size.");

        return await InvokeAsync(new
        {
            action = "commit_snapshot",
            device_id = deviceId,
            snapshot_id = snapshotId,
            title_id = titleId,
            save_data_id = saveDataId,
            profile_id = profileId,
            parent_snapshot_id = parentSnapshotId,
            archive_sha256 = archiveSha256,
            manifest,
            byte_size = byteSize
        }, cancellationToken).ConfigureAwait(false);
    }

    public static async Task<string> ComputeSha256Async(
        string filePath,
        CancellationToken cancellationToken = default)
    {
        await using var stream = new FileStream(
            filePath,
            FileMode.Open,
            FileAccess.Read,
            FileShare.Read,
            bufferSize: 1024 * 1024,
            useAsync: true);
        byte[] hash = await SHA256.HashDataAsync(stream, cancellationToken).ConfigureAwait(false);
        return Convert.ToHexString(hash).ToLowerInvariant();
    }

    private async Task<JsonDocument> InvokeAsync(
        object body,
        CancellationToken cancellationToken)
    {
        var requestUri = new Uri(_projectUri, "/functions/v1/save-sync");
        using var request = new HttpRequestMessage(HttpMethod.Post, requestUri);
        AddAuthHeaders(request);
        request.Content = new StringContent(
            JsonSerializer.Serialize(body),
            Encoding.UTF8,
            "application/json");

        using HttpResponseMessage response = await _http.SendAsync(
            request,
            HttpCompletionOption.ResponseContentRead,
            cancellationToken).ConfigureAwait(false);
        string payload = await response.Content.ReadAsStringAsync(cancellationToken).ConfigureAwait(false);
        if (!response.IsSuccessStatusCode)
            throw new HttpRequestException(
                $"Save-sync request failed ({(int)response.StatusCode}): {payload}",
                null,
                response.StatusCode);

        return JsonDocument.Parse(payload);
    }

    private void AddAuthHeaders(HttpRequestMessage request)
    {
        request.Headers.TryAddWithoutValidation("apikey", _publishableKey);
        request.Headers.Authorization =
            new System.Net.Http.Headers.AuthenticationHeaderValue("Bearer", _accessToken);
    }

    private static async Task EnsureSuccessAsync(
        HttpResponseMessage response,
        CancellationToken cancellationToken)
    {
        if (response.IsSuccessStatusCode)
            return;

        string payload = await response.Content.ReadAsStringAsync(cancellationToken).ConfigureAwait(false);
        throw new HttpRequestException(
            $"Save archive upload failed ({(int)response.StatusCode}): {payload}",
            null,
            response.StatusCode);
    }

    private static bool IsLowerHex(string value)
    {
        foreach (char character in value)
        {
            if (!((character >= '0' && character <= '9') || (character >= 'a' && character <= 'f')))
                return false;
        }
        return true;
    }
}
