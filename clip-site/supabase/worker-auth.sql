-- Lets the Worker reach the clip tables without the service key: publishable key
-- plus an x-clip-worker header whose SHA-256 must match the stored hash.
-- Replace <HASH> with sha256(CLIP_DB_SECRET); set the secret with `npx wrangler secret put CLIP_DB_SECRET`.

create schema if not exists private;
revoke all on schema private from public, anon, authenticated;
create table if not exists private.ethone_clip_worker (secret_hash text primary key);
delete from private.ethone_clip_worker;
insert into private.ethone_clip_worker values ('<HASH>');

create or replace function public.ethone_clip_worker_ok() returns boolean
language sql stable security definer set search_path = '' as $$
  select exists (
    select 1 from private.ethone_clip_worker
    where secret_hash = encode(sha256(convert_to(coalesce(current_setting('request.headers', true)::json->>'x-clip-worker', ''), 'utf8')), 'hex')
  );
$$;
revoke execute on function public.ethone_clip_worker_ok() from public;
grant execute on function public.ethone_clip_worker_ok() to anon;

grant select, insert, update, delete on public.ethone_clips, public.ethone_clip_keys to anon;
drop policy if exists ethone_clips_worker on public.ethone_clips;
create policy ethone_clips_worker on public.ethone_clips for all to anon using (public.ethone_clip_worker_ok()) with check (public.ethone_clip_worker_ok());
drop policy if exists ethone_clip_keys_worker on public.ethone_clip_keys;
create policy ethone_clip_keys_worker on public.ethone_clip_keys for all to anon using (public.ethone_clip_worker_ok()) with check (public.ethone_clip_worker_ok());

create or replace function public.ethone_clip_usage(uid uuid) returns bigint
language sql stable security definer set search_path = '' as $$
  select case when public.ethone_clip_worker_ok() then coalesce(sum(size), 0)::bigint end from public.ethone_clips where user_id = uid;
$$;
create or replace function public.ethone_clip_view(cid text) returns void
language sql security definer set search_path = '' as $$
  update public.ethone_clips set views = views + 1 where id = cid and public and public.ethone_clip_worker_ok();
$$;
grant execute on function public.ethone_clip_usage(uuid), public.ethone_clip_view(text) to anon;
