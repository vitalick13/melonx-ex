import { createClient } from "npm:@supabase/supabase-js@2.49.1";

const corsHeaders = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Headers": "authorization, apikey, content-type, x-client-info",
  "Access-Control-Allow-Methods": "POST, OPTIONS",
  "Content-Type": "application/json",
};

function response(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: corsHeaders });
}

function isUuid(value: unknown): value is string {
  return typeof value === "string" &&
    /^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i.test(value);
}
function isGameId(value: unknown): value is string {
  return typeof value === "string" && /^[0-9a-f]{16}$/i.test(value);
}
function isSha256(value: unknown): value is string {
  return typeof value === "string" && /^[0-9a-f]{64}$/.test(value);
}

Deno.serve(async (req: Request) => {
  if (req.method === "OPTIONS") return new Response("ok", { headers: corsHeaders });
  if (req.method !== "POST") return response({ error: "method_not_allowed" }, 405);

  const bearer = req.headers.get("Authorization")?.match(/^Bearer\s+(.+)$/i)?.[1];
  if (!bearer) return response({ error: "unauthorized" }, 401);

  const supabaseUrl = Deno.env.get("SUPABASE_URL");
  const publishableKeysRaw = Deno.env.get("SUPABASE_PUBLISHABLE_KEYS");
  const secretKeysRaw = Deno.env.get("SUPABASE_SECRET_KEYS");
  const legacyAnon = Deno.env.get("SUPABASE_ANON_KEY");
  const legacyService = Deno.env.get("SUPABASE_SERVICE_ROLE_KEY");
  let publishableKey = legacyAnon ?? "";
  let serviceKey = legacyService ?? "";
  try {
    if (publishableKeysRaw) publishableKey = JSON.parse(publishableKeysRaw).default ?? publishableKey;
    if (secretKeysRaw) serviceKey = JSON.parse(secretKeysRaw).default ?? serviceKey;
  } catch {
    return response({ error: "server_key_configuration_invalid" }, 500);
  }
  if (!supabaseUrl || !publishableKey || !serviceKey) {
    return response({ error: "server_configuration_missing" }, 500);
  }

  const userClient = createClient(supabaseUrl, publishableKey, {
    auth: { persistSession: false, autoRefreshToken: false },
    global: { headers: { Authorization: `Bearer ${bearer}` } },
  });
  const { data: userResult, error: authError } = await userClient.auth.getUser(bearer);
  if (authError || !userResult.user) return response({ error: "unauthorized" }, 401);
  const ownerId = userResult.user.id;

  const admin = createClient(supabaseUrl, serviceKey, {
    auth: { persistSession: false, autoRefreshToken: false },
  });

  let body: Record<string, unknown>;
  try {
    body = await req.json();
  } catch {
    return response({ error: "invalid_json" }, 400);
  }

  try {
    switch (body.action) {
      case "register_device": {
        const { device_key, platform, device_name } = body;
        if (typeof device_key !== "string" || device_key.length < 8 || device_key.length > 128 ||
            !["ios", "windows", "macos", "other"].includes(String(platform)) ||
            (device_name !== undefined && typeof device_name !== "string")) {
          return response({ error: "invalid_device" }, 400);
        }
        const { data, error } = await admin.rpc("register_melonx_device", {
          p_owner_id: ownerId,
          p_device_key: device_key,
          p_platform: platform,
          p_device_name: typeof device_name === "string" ? device_name.slice(0, 120) : "",
        });
        if (error) throw error;
        return response({ device: data });
      }
      case "get_head": {
        const { title_id, save_data_id, profile_id } = body;
        if (!isGameId(title_id) || !isGameId(save_data_id) ||
            typeof profile_id !== "string" || profile_id.length < 1 || profile_id.length > 128) {
          return response({ error: "invalid_save_identity" }, 400);
        }
        const { data, error } = await admin.rpc("get_melonx_save_head", {
          p_owner_id: ownerId,
          p_title_id: title_id.toUpperCase(),
          p_save_data_id: save_data_id.toLowerCase(),
          p_profile_id: profile_id,
        });
        if (error) throw error;
        return response({ head: data });
      }
      case "commit_snapshot": {
        const { device_id, snapshot_id, title_id, save_data_id, profile_id,
          parent_snapshot_id, archive_sha256, manifest, byte_size } = body;
        if (!isUuid(device_id) || !isUuid(snapshot_id) ||
            (parent_snapshot_id !== null && parent_snapshot_id !== undefined && !isUuid(parent_snapshot_id)) ||
            !isGameId(title_id) || !isGameId(save_data_id) ||
            typeof profile_id !== "string" || profile_id.length < 1 || profile_id.length > 128 ||
            !isSha256(archive_sha256) || !Number.isSafeInteger(byte_size) ||
            Number(byte_size) < 0 || Number(byte_size) > 536870912 ||
            !manifest || typeof manifest !== "object" || Array.isArray(manifest)) {
          return response({ error: "invalid_snapshot_metadata" }, 400);
        }
        const m = manifest as Record<string, unknown>;
        if (String(m.id).toLowerCase() !== snapshot_id.toLowerCase() ||
            String(m.titleID).toUpperCase() !== title_id.toUpperCase() ||
            String(m.saveDataID).toLowerCase() !== save_data_id.toLowerCase() ||
            String(m.userID) !== profile_id ||
            String(m.parentSnapshotID ?? "").toLowerCase() !== String(parent_snapshot_id ?? "").toLowerCase() ||
            m.schemaVersion !== 1 || !Array.isArray(m.files) || m.files.length > 100000) {
          return response({ error: "manifest_identity_mismatch" }, 400);
        }
        const paths = new Set<string>();
        for (const entry of m.files) {
          if (!entry || typeof entry !== "object") return response({ error: "invalid_manifest_file" }, 400);
          const file = entry as Record<string, unknown>;
          if (typeof file.path !== "string" || file.path.length === 0 ||
              file.path.startsWith("/") || file.path.includes("\\") ||
              file.path.split("/").some((part) => part === "" || part === "." || part === "..") ||
              !Number.isSafeInteger(file.size) || Number(file.size) < 0 ||
              !isSha256(file.sha256) || paths.has(file.path)) {
            return response({ error: "invalid_manifest_file" }, 400);
          }
          paths.add(file.path);
        }

        const { data: objects, error: storageError } = await admin.storage
          .from("melonx-save-snapshots")
          .list(ownerId, { search: `${snapshot_id}.zip`, limit: 10 });
        if (storageError) throw storageError;
        const uploadedObject = objects?.find((object) => object.name === `${snapshot_id}.zip`);
        if (!uploadedObject) return response({ error: "snapshot_archive_not_uploaded" }, 409);
        const uploadedSize = uploadedObject.metadata?.size;
        if (uploadedSize !== undefined && Number(uploadedSize) !== Number(byte_size)) {
          return response({ error: "snapshot_archive_size_mismatch" }, 409);
        }

        const { data, error } = await admin.rpc("publish_melonx_save_snapshot", {
          p_owner_id: ownerId,
          p_device_id: device_id,
          p_snapshot_id: snapshot_id,
          p_title_id: title_id.toUpperCase(),
          p_save_data_id: save_data_id.toLowerCase(),
          p_profile_id: profile_id,
          p_parent_snapshot_id: parent_snapshot_id ?? null,
          p_object_path: `${ownerId}/${snapshot_id}.zip`,
          p_archive_sha256: archive_sha256,
          p_manifest: m,
          p_byte_size: byte_size,
        });
        if (error) {
          if (error.message?.includes("device not registered")) return response({ error: "device_not_registered" }, 403);
          if (error.message?.includes("snapshot parent") || error.message?.includes("concurrent")) {
            return response({ error: "snapshot_parent_mismatch" }, 409);
          }
          throw error;
        }
        const result = Array.isArray(data) ? data[0] : data;
        if (!result?.accepted) {
          return response({ error: "snapshot_parent_mismatch", head: result }, 409);
        }
        return response({ result });
      }
      default:
        return response({ error: "unknown_action" }, 400);
    }
  } catch (error) {
    console.error("save-sync request failed", error);
    return response({ error: "internal_error" }, 500);
  }
});
