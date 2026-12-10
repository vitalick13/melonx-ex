-- Reference schema snapshot for the deployed MeloNX save-sync backend.
-- The live project also records the applied migrations in Supabase migration history.

create schema if not exists melonx_sync;

create table if not exists melonx_sync.devices (
  id uuid primary key default gen_random_uuid(),
  owner_id uuid not null references auth.users(id) on delete cascade,
  device_key text not null,
  platform text not null check (platform in ('ios','windows','macos','other')),
  device_name text,
  created_at timestamptz not null default now(),
  last_seen_at timestamptz not null default now(),
  revoked_at timestamptz,
  unique (owner_id, device_key),
  unique (id, owner_id)
);

create table if not exists melonx_sync.save_snapshots (
  id uuid primary key default gen_random_uuid(),
  owner_id uuid not null references auth.users(id) on delete cascade,
  device_id uuid not null,
  title_id text not null check (title_id ~ '^[0-9A-Fa-f]{16}$'),
  save_data_id text not null check (save_data_id ~ '^[0-9A-Fa-f]{16}$'),
  profile_id text not null,
  parent_snapshot_id uuid,
  object_path text not null unique,
  archive_sha256 text not null check (archive_sha256 ~ '^[0-9a-f]{64}$'),
  manifest jsonb not null,
  byte_size bigint not null check (byte_size >= 0),
  created_at timestamptz not null default now(),
  unique (id, owner_id),
  foreign key (device_id, owner_id)
    references melonx_sync.devices(id, owner_id) on delete restrict,
  foreign key (parent_snapshot_id, owner_id)
    references melonx_sync.save_snapshots(id, owner_id)
    on delete set null (parent_snapshot_id)
);

create table if not exists melonx_sync.save_heads (
  owner_id uuid not null references auth.users(id) on delete cascade,
  title_id text not null check (title_id ~ '^[0-9A-Fa-f]{16}$'),
  save_data_id text not null check (save_data_id ~ '^[0-9A-Fa-f]{16}$'),
  profile_id text not null,
  current_snapshot_id uuid,
  generation bigint not null default 0,
  updated_at timestamptz not null default now(),
  primary key (owner_id, title_id, save_data_id, profile_id),
  foreign key (current_snapshot_id, owner_id)
    references melonx_sync.save_snapshots(id, owner_id)
    on delete set null (current_snapshot_id)
);

create index if not exists save_snapshots_owner_game_created_idx
  on melonx_sync.save_snapshots(owner_id, title_id, save_data_id, profile_id, created_at desc);
create index if not exists save_snapshots_device_idx
  on melonx_sync.save_snapshots(device_id);
create index if not exists save_snapshots_parent_idx
  on melonx_sync.save_snapshots(parent_snapshot_id) where parent_snapshot_id is not null;
create index if not exists save_heads_current_snapshot_idx
  on melonx_sync.save_heads(current_snapshot_id) where current_snapshot_id is not null;
create index if not exists save_snapshots_owner_idx
  on melonx_sync.save_snapshots(owner_id);
create index if not exists save_snapshots_device_owner_idx
  on melonx_sync.save_snapshots(device_id, owner_id);
create index if not exists save_snapshots_parent_owner_idx
  on melonx_sync.save_snapshots(parent_snapshot_id, owner_id)
  where parent_snapshot_id is not null;
create index if not exists save_heads_current_owner_idx
  on melonx_sync.save_heads(current_snapshot_id, owner_id)
  where current_snapshot_id is not null;

alter table melonx_sync.devices enable row level security;
alter table melonx_sync.save_snapshots enable row level security;
alter table melonx_sync.save_heads enable row level security;

grant usage on schema melonx_sync to authenticated, service_role;
grant select, insert, update on melonx_sync.devices to authenticated;
grant select, insert on melonx_sync.save_snapshots to authenticated;
grant select on melonx_sync.save_heads to authenticated;
grant all on melonx_sync.devices, melonx_sync.save_snapshots, melonx_sync.save_heads to service_role;

drop policy if exists "devices_select_own" on melonx_sync.devices;
create policy "devices_select_own" on melonx_sync.devices
  for select to authenticated using ((select auth.uid()) = owner_id);
drop policy if exists "devices_insert_own" on melonx_sync.devices;
create policy "devices_insert_own" on melonx_sync.devices
  for insert to authenticated with check ((select auth.uid()) = owner_id);
drop policy if exists "devices_update_own" on melonx_sync.devices;
create policy "devices_update_own" on melonx_sync.devices
  for update to authenticated using ((select auth.uid()) = owner_id)
  with check ((select auth.uid()) = owner_id);

drop policy if exists "snapshots_select_own" on melonx_sync.save_snapshots;
create policy "snapshots_select_own" on melonx_sync.save_snapshots
  for select to authenticated using ((select auth.uid()) = owner_id);
drop policy if exists "snapshots_insert_own" on melonx_sync.save_snapshots;
create policy "snapshots_insert_own" on melonx_sync.save_snapshots
  for insert to authenticated with check ((select auth.uid()) = owner_id);

drop policy if exists "heads_select_own" on melonx_sync.save_heads;
create policy "heads_select_own" on melonx_sync.save_heads
  for select to authenticated using ((select auth.uid()) = owner_id);
drop policy if exists "heads_insert_own" on melonx_sync.save_heads;
create policy "heads_insert_own" on melonx_sync.save_heads
  for insert to authenticated with check ((select auth.uid()) = owner_id);
drop policy if exists "heads_update_own" on melonx_sync.save_heads;
create policy "heads_update_own" on melonx_sync.save_heads
  for update to authenticated using ((select auth.uid()) = owner_id)
  with check ((select auth.uid()) = owner_id);

insert into storage.buckets (id, name, public, file_size_limit)
values ('melonx-save-snapshots', 'melonx-save-snapshots', false, 536870912)
on conflict (id) do update set public = false, file_size_limit = 536870912;

drop policy if exists "melonx_snapshots_select_own" on storage.objects;
create policy "melonx_snapshots_select_own" on storage.objects
  for select to authenticated using (
    bucket_id = 'melonx-save-snapshots'
    and (storage.foldername(name))[1] = (select auth.uid())::text
  );
drop policy if exists "melonx_snapshots_insert_own" on storage.objects;
create policy "melonx_snapshots_insert_own" on storage.objects
  for insert to authenticated with check (
    bucket_id = 'melonx-save-snapshots'
    and (storage.foldername(name))[1] = (select auth.uid())::text
  );
drop policy if exists "melonx_snapshots_update_own" on storage.objects;
create policy "melonx_snapshots_update_own" on storage.objects
  for update to authenticated using (
    bucket_id = 'melonx-save-snapshots'
    and (storage.foldername(name))[1] = (select auth.uid())::text
  ) with check (
    bucket_id = 'melonx-save-snapshots'
    and (storage.foldername(name))[1] = (select auth.uid())::text
  );
drop policy if exists "melonx_snapshots_delete_own" on storage.objects;
create policy "melonx_snapshots_delete_own" on storage.objects
  for delete to authenticated using (
    bucket_id = 'melonx-save-snapshots'
    and (storage.foldername(name))[1] = (select auth.uid())::text
  );

create or replace function public.advance_melonx_save_head(
  p_owner_id uuid,
  p_title_id text,
  p_save_data_id text,
  p_profile_id text,
  p_snapshot_id uuid,
  p_expected_parent_snapshot_id uuid
)
returns table(accepted boolean, current_snapshot_id uuid, generation bigint)
language plpgsql
security invoker
set search_path = ''
as $$
declare
  v_snapshot melonx_sync.save_snapshots%rowtype;
begin
  if p_owner_id is null or p_snapshot_id is null then
    raise exception 'owner and snapshot are required';
  end if;

  select * into v_snapshot
  from melonx_sync.save_snapshots s
  where s.id = p_snapshot_id and s.owner_id = p_owner_id
    and s.title_id = p_title_id and s.save_data_id = p_save_data_id
    and s.profile_id = p_profile_id;

  if not found then raise exception 'snapshot does not belong to owner or game'; end if;
  if v_snapshot.parent_snapshot_id is distinct from p_expected_parent_snapshot_id then
    raise exception 'snapshot parent does not match expected parent';
  end if;

  if p_expected_parent_snapshot_id is null then
    insert into melonx_sync.save_heads as h
      (owner_id, title_id, save_data_id, profile_id, current_snapshot_id, generation, updated_at)
    values (p_owner_id, p_title_id, p_save_data_id, p_profile_id, p_snapshot_id, 1, now())
    on conflict (owner_id, title_id, save_data_id, profile_id)
    do update set current_snapshot_id = excluded.current_snapshot_id,
                  generation = h.generation + 1,
                  updated_at = now()
    where h.current_snapshot_id is null
    returning h.current_snapshot_id, h.generation
      into current_snapshot_id, generation;
  else
    update melonx_sync.save_heads h
       set current_snapshot_id = p_snapshot_id,
           generation = h.generation + 1,
           updated_at = now()
     where h.owner_id = p_owner_id and h.title_id = p_title_id
       and h.save_data_id = p_save_data_id and h.profile_id = p_profile_id
       and h.current_snapshot_id = p_expected_parent_snapshot_id
    returning h.current_snapshot_id, h.generation
      into current_snapshot_id, generation;
  end if;

  if found then
    accepted := true;
    return next;
    return;
  end if;

  select h.current_snapshot_id, h.generation into current_snapshot_id, generation
  from melonx_sync.save_heads h
  where h.owner_id = p_owner_id and h.title_id = p_title_id
    and h.save_data_id = p_save_data_id and h.profile_id = p_profile_id;
  accepted := false;
  return next;
end;
$$;

create or replace function public.register_melonx_device(
  p_owner_id uuid, p_device_key text, p_platform text, p_device_name text
)
returns jsonb
language plpgsql
security invoker
set search_path = ''
as $$
declare
  v_device melonx_sync.devices%rowtype;
begin
  if p_owner_id is null or p_device_key is null
     or length(p_device_key) < 8 or length(p_device_key) > 128 then
    raise exception 'invalid owner or device key';
  end if;
  if p_platform not in ('ios','windows','macos','other') then
    raise exception 'unsupported platform';
  end if;

  insert into melonx_sync.devices(owner_id, device_key, platform, device_name, last_seen_at, revoked_at)
  values (p_owner_id, p_device_key, p_platform, left(coalesce(p_device_name,''),120), now(), null)
  on conflict (owner_id, device_key)
  do update set platform = excluded.platform, device_name = excluded.device_name,
                last_seen_at = now(), revoked_at = null
  returning * into v_device;
  return to_jsonb(v_device);
end;
$$;

create or replace function public.get_melonx_save_head(
  p_owner_id uuid, p_title_id text, p_save_data_id text, p_profile_id text
)
returns jsonb
language sql
security invoker
set search_path = ''
as $$
  select case when h.owner_id is null then null else
    jsonb_build_object(
      'owner_id', h.owner_id, 'title_id', h.title_id,
      'save_data_id', h.save_data_id, 'profile_id', h.profile_id,
      'current_snapshot_id', h.current_snapshot_id, 'generation', h.generation,
      'updated_at', h.updated_at,
      'snapshot', case when s.id is null then null else
        jsonb_build_object(
          'id', s.id, 'device_id', s.device_id,
          'parent_snapshot_id', s.parent_snapshot_id, 'object_path', s.object_path,
          'archive_sha256', s.archive_sha256, 'manifest', s.manifest,
          'byte_size', s.byte_size, 'created_at', s.created_at
        ) end
    ) end
  from (select 1) seed
  left join melonx_sync.save_heads h
    on h.owner_id = p_owner_id and h.title_id = p_title_id
   and h.save_data_id = p_save_data_id and h.profile_id = p_profile_id
  left join melonx_sync.save_snapshots s
    on s.id = h.current_snapshot_id and s.owner_id = h.owner_id;
$$;

create or replace function public.publish_melonx_save_snapshot(
  p_owner_id uuid, p_device_id uuid, p_snapshot_id uuid,
  p_title_id text, p_save_data_id text, p_profile_id text,
  p_parent_snapshot_id uuid, p_object_path text, p_archive_sha256 text,
  p_manifest jsonb, p_byte_size bigint
)
returns table(accepted boolean, current_snapshot_id uuid, generation bigint)
language plpgsql
security invoker
set search_path = ''
as $$
declare
  v_device melonx_sync.devices%rowtype;
begin
  if p_owner_id is null or p_snapshot_id is null then raise exception 'owner and snapshot are required'; end if;
  if p_title_id !~ '^[0-9A-Fa-f]{16}$' or p_save_data_id !~ '^[0-9A-Fa-f]{16}$' then
    raise exception 'invalid game or save identifier';
  end if;
  if p_archive_sha256 !~ '^[0-9a-f]{64}$' or p_byte_size < 0 or p_byte_size > 536870912 then
    raise exception 'invalid archive metadata';
  end if;
  if p_object_path <> p_owner_id::text || '/' || p_snapshot_id::text || '.zip' then
    raise exception 'invalid storage object path';
  end if;
  if jsonb_typeof(p_manifest) <> 'object' or jsonb_typeof(p_manifest->'files') <> 'array' then
    raise exception 'invalid manifest';
  end if;

  select * into v_device from melonx_sync.devices d
  where d.id = p_device_id and d.owner_id = p_owner_id and d.revoked_at is null;
  if not found then raise exception 'device not registered or revoked'; end if;

  insert into melonx_sync.save_snapshots(
    id, owner_id, device_id, title_id, save_data_id, profile_id,
    parent_snapshot_id, object_path, archive_sha256, manifest, byte_size
  ) values (
    p_snapshot_id, p_owner_id, p_device_id, upper(p_title_id), lower(p_save_data_id),
    p_profile_id, p_parent_snapshot_id, p_object_path, p_archive_sha256, p_manifest, p_byte_size
  );

  return query select * from public.advance_melonx_save_head(
    p_owner_id, upper(p_title_id), lower(p_save_data_id), p_profile_id,
    p_snapshot_id, p_parent_snapshot_id
  );
end;
$$;

revoke all on function public.advance_melonx_save_head(uuid,text,text,text,uuid,uuid) from public, anon, authenticated;
revoke all on function public.register_melonx_device(uuid,text,text,text) from public, anon, authenticated;
revoke all on function public.get_melonx_save_head(uuid,text,text,text) from public, anon, authenticated;
revoke all on function public.publish_melonx_save_snapshot(uuid,uuid,uuid,text,text,text,uuid,text,text,jsonb,bigint) from public, anon, authenticated;
grant execute on function public.advance_melonx_save_head(uuid,text,text,text,uuid,uuid) to service_role;
grant execute on function public.register_melonx_device(uuid,text,text,text) to service_role;
grant execute on function public.get_melonx_save_head(uuid,text,text,text) to service_role;
grant execute on function public.publish_melonx_save_snapshot(uuid,uuid,uuid,text,text,text,uuid,text,text,jsonb,bigint) to service_role;
