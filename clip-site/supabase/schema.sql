-- Ethone Clip: metadata. Videos are in Cloudflare R2.
-- RLS on, no policies: only the Worker (service key) reads and writes these tables.

create table if not exists public.ethone_clips (
  id          text primary key,
  user_id     uuid not null references auth.users on delete cascade,
  title       text not null default '',
  game        text not null default '',
  event       text not null default '',
  duration    real,
  width       int,
  height      int,
  size        bigint not null default 0,
  public      boolean not null default false,
  has_thumb   boolean not null default false,
  status      text not null default 'uploading' check (status in ('uploading', 'ready')),
  upload_id   text,
  views       int not null default 0,
  created_at  timestamptz not null default now()
);
create index if not exists ethone_clips_user_created on public.ethone_clips (user_id, created_at desc);

create table if not exists public.ethone_clip_keys (
  key_hash    text primary key,
  user_id     uuid not null references auth.users on delete cascade,
  label       text not null default 'Mon PC',
  created_at  timestamptz not null default now(),
  last_used   timestamptz
);
create index if not exists ethone_clip_keys_user on public.ethone_clip_keys (user_id);

alter table public.ethone_clips enable row level security;
alter table public.ethone_clip_keys enable row level security;

create or replace function public.ethone_clip_usage(uid uuid) returns bigint
language sql stable security definer set search_path = '' as $$
  select coalesce(sum(size), 0)::bigint from public.ethone_clips where user_id = uid;
$$;

create or replace function public.ethone_clip_view(cid text) returns void
language sql security definer set search_path = '' as $$
  update public.ethone_clips set views = views + 1 where id = cid and public;
$$;

revoke execute on function public.ethone_clip_usage(uuid) from public, anon, authenticated;
revoke execute on function public.ethone_clip_view(text) from public, anon, authenticated;
