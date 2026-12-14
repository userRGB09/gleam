-- Gleam online: Gleam Messenger (profiles, friends, posts, guestbooks, DMs,
-- games, listening parties), the Marketplace and Gleam Charts.
--
-- Paste this whole file into Supabase → SQL Editor → New query → Run.
-- Running it again is safe.

-- ------------------------------------------------------------ profiles
create table if not exists public.profiles (
  id uuid primary key references auth.users on delete cascade,
  username text unique not null check (username ~ '^[a-z0-9_.]{3,24}$'),
  display_name text not null default '',
  mood text not null default '',
  about text not null default '',
  avatar_url text not null default '',
  -- the profile's look: a Gleam theme (from the Theme Designer)
  theme jsonb,
  -- a Marketplace song that plays on the profile
  profile_song uuid,
  now_playing jsonb,
  now_playing_at timestamptz,
  best_friend uuid references public.profiles(id) on delete set null,
  is_artist boolean not null default false,
  created_at timestamptz not null default now()
);
alter table public.profiles enable row level security;
drop policy if exists "profiles are public" on public.profiles;
create policy "profiles are public" on public.profiles for select using (true);
drop policy if exists "you edit your own profile" on public.profiles;
create policy "you edit your own profile" on public.profiles for insert with check (auth.uid() = id);
drop policy if exists "you update your own profile" on public.profiles;
create policy "you update your own profile" on public.profiles for update using (auth.uid() = id);

-- ------------------------------------------------------------ follows and blocks
create table if not exists public.follows (
  follower uuid references public.profiles(id) on delete cascade,
  followee uuid references public.profiles(id) on delete cascade,
  created_at timestamptz not null default now(),
  primary key (follower, followee),
  check (follower <> followee)
);
alter table public.follows enable row level security;
drop policy if exists "follows are public" on public.follows;
create policy "follows are public" on public.follows for select using (true);
drop policy if exists "you follow as yourself" on public.follows;
create policy "you follow as yourself" on public.follows for insert with check (auth.uid() = follower);
drop policy if exists "you unfollow as yourself" on public.follows;
create policy "you unfollow as yourself" on public.follows for delete using (auth.uid() = follower);

create table if not exists public.blocks (
  blocker uuid references public.profiles(id) on delete cascade,
  blocked uuid references public.profiles(id) on delete cascade,
  primary key (blocker, blocked)
);
alter table public.blocks enable row level security;
drop policy if exists "you see your blocks" on public.blocks;
create policy "you see your blocks" on public.blocks for select using (auth.uid() = blocker);
drop policy if exists "you block as yourself" on public.blocks;
create policy "you block as yourself" on public.blocks for insert with check (auth.uid() = blocker);
drop policy if exists "you unblock as yourself" on public.blocks;
create policy "you unblock as yourself" on public.blocks for delete using (auth.uid() = blocker);

create or replace function public.is_blocked(a uuid, b uuid) returns boolean
language sql stable security definer set search_path = public as $$
  select exists (select 1 from blocks where (blocker = a and blocked = b) or (blocker = b and blocked = a));
$$;

-- people who follow each other are friends; DMs are between friends
create or replace function public.are_friends(a uuid, b uuid) returns boolean
language sql stable security definer set search_path = public as $$
  select exists (select 1 from follows where follower = a and followee = b)
     and exists (select 1 from follows where follower = b and followee = a)
     and not public.is_blocked(a, b);
$$;

-- ------------------------------------------------------------ posts (ratings, reviews, shared sets) and guestbooks
create table if not exists public.posts (
  id uuid primary key default gen_random_uuid(),
  author uuid not null references public.profiles(id) on delete cascade,
  kind text not null check (kind in ('status', 'review', 'set', 'now')),
  body text not null default '' check (char_length(body) <= 2000),
  -- review: {artist, title, album, stars}; set: {name, songs: [{artist, title, mix}]}
  data jsonb,
  created_at timestamptz not null default now()
);
alter table public.posts enable row level security;
drop policy if exists "posts are public" on public.posts;
create policy "posts are public" on public.posts for select using (true);
drop policy if exists "you post as yourself" on public.posts;
create policy "you post as yourself" on public.posts for insert with check (auth.uid() = author);
drop policy if exists "you delete your posts" on public.posts;
create policy "you delete your posts" on public.posts for delete using (auth.uid() = author);

create table if not exists public.guestbook (
  id uuid primary key default gen_random_uuid(),
  owner uuid not null references public.profiles(id) on delete cascade,
  author uuid not null references public.profiles(id) on delete cascade,
  body text not null check (char_length(body) between 1 and 1000),
  created_at timestamptz not null default now()
);
alter table public.guestbook enable row level security;
drop policy if exists "guestbooks are public" on public.guestbook;
create policy "guestbooks are public" on public.guestbook for select using (true);
drop policy if exists "sign guestbooks as yourself" on public.guestbook;
create policy "sign guestbooks as yourself" on public.guestbook for insert with check (auth.uid() = author and not public.is_blocked(author, owner));
drop policy if exists "owners and authors delete" on public.guestbook;
create policy "owners and authors delete" on public.guestbook for delete using (auth.uid() = author or auth.uid() = owner);

-- ------------------------------------------------------------ messages (DMs, nudges, games)
create table if not exists public.messages (
  id uuid primary key default gen_random_uuid(),
  sender uuid not null references public.profiles(id) on delete cascade,
  recipient uuid not null references public.profiles(id) on delete cascade,
  kind text not null default 'text' check (kind in ('text', 'nudge', 'game', 'song')),
  body text not null default '' check (char_length(body) <= 2000),
  data jsonb,
  read boolean not null default false,
  created_at timestamptz not null default now()
);
create index if not exists messages_pair on public.messages (least(sender, recipient), greatest(sender, recipient), created_at);
alter table public.messages enable row level security;
drop policy if exists "you read your messages" on public.messages;
create policy "you read your messages" on public.messages for select using (auth.uid() in (sender, recipient));
drop policy if exists "friends message each other" on public.messages;
create policy "friends message each other" on public.messages for insert with check (auth.uid() = sender and public.are_friends(sender, recipient));
drop policy if exists "recipients mark read" on public.messages;
create policy "recipients mark read" on public.messages for update using (auth.uid() = recipient);

-- ------------------------------------------------------------ reports
create table if not exists public.reports (
  id uuid primary key default gen_random_uuid(),
  reporter uuid not null references public.profiles(id) on delete cascade,
  target_kind text not null,
  target_id text not null,
  reason text not null default '',
  created_at timestamptz not null default now()
);
alter table public.reports enable row level security;
drop policy if exists "you report as yourself" on public.reports;
create policy "you report as yourself" on public.reports for insert with check (auth.uid() = reporter);

-- ------------------------------------------------------------ Marketplace
create table if not exists public.market_songs (
  id uuid primary key default gen_random_uuid(),
  artist_id uuid not null references public.profiles(id) on delete cascade,
  title text not null,
  artist_name text not null,
  album text not null default '',
  genre text not null default '',
  -- price in cents; 0 is free
  price_cents integer not null default 0 check (price_cents = 0 or price_cents between 50 and 5000),
  -- storage paths: the full song (private bucket "market") and a 30 s preview (public bucket "previews")
  file_path text not null,
  preview_path text not null default '',
  cover_path text not null default '',
  -- {"Vocals": ["..."], "Guitar": ["..."], "Producer": ["..."]}
  credits jsonb,
  rights_confirmed boolean not null check (rights_confirmed),
  hidden boolean not null default false,
  downloads integer not null default 0,
  created_at timestamptz not null default now()
);
alter table public.market_songs enable row level security;
drop policy if exists "the market is public" on public.market_songs;
create policy "the market is public" on public.market_songs for select using (not hidden or auth.uid() = artist_id);
drop policy if exists "artists list their own songs" on public.market_songs;
create policy "artists list their own songs" on public.market_songs for insert with check (auth.uid() = artist_id);
drop policy if exists "artists edit their own songs" on public.market_songs;
create policy "artists edit their own songs" on public.market_songs for update using (auth.uid() = artist_id);
drop policy if exists "artists remove their own songs" on public.market_songs;
create policy "artists remove their own songs" on public.market_songs for delete using (auth.uid() = artist_id);

create table if not exists public.purchases (
  id uuid primary key default gen_random_uuid(),
  buyer uuid not null references public.profiles(id) on delete cascade,
  song uuid not null references public.market_songs(id) on delete cascade,
  amount_cents integer not null default 0,
  stripe_session text unique,
  created_at timestamptz not null default now(),
  unique (buyer, song)
);
alter table public.purchases enable row level security;
drop policy if exists "you see your purchases" on public.purchases;
create policy "you see your purchases" on public.purchases for select using (auth.uid() = buyer);
-- free songs: anyone signed in can "get" them; paid ones are added by the Stripe webhook only
drop policy if exists "get free songs" on public.purchases;
create policy "get free songs" on public.purchases for insert with check (
  auth.uid() = buyer and amount_cents = 0 and exists (select 1 from market_songs m where m.id = song and m.price_cents = 0)
);

-- ------------------------------------------------------------ Gleam Charts
create table if not exists public.plays (
  id bigint generated always as identity primary key,
  user_id uuid not null references public.profiles(id) on delete cascade,
  artist text not null,
  title text not null,
  played_at timestamptz not null default now()
);
create index if not exists plays_at on public.plays (played_at);
alter table public.plays enable row level security;
drop policy if exists "you share your own plays" on public.plays;
create policy "you share your own plays" on public.plays for insert with check (auth.uid() = user_id);

create or replace view public.chart_week with (security_invoker = false) as
  select lower(artist) as artist_key, lower(title) as title_key, min(artist) as artist, min(title) as title,
         count(*) as plays, count(distinct user_id) as listeners
  from public.plays where played_at > now() - interval '7 days'
  group by 1, 2 order by listeners desc, plays desc limit 100;
grant select on public.chart_week to anon, authenticated;

-- ------------------------------------------------------------ storage
insert into storage.buckets (id, name, public) values ('avatars', 'avatars', true) on conflict (id) do nothing;
insert into storage.buckets (id, name, public) values ('previews', 'previews', true) on conflict (id) do nothing;
insert into storage.buckets (id, name, public) values ('covers', 'covers', true) on conflict (id) do nothing;
insert into storage.buckets (id, name, public) values ('market', 'market', false) on conflict (id) do nothing;

drop policy if exists "upload into your own folder" on storage.objects;
create policy "upload into your own folder" on storage.objects for insert to authenticated
  with check (bucket_id in ('avatars', 'previews', 'covers', 'market') and (storage.foldername(name))[1] = auth.uid()::text);
drop policy if exists "replace your own files" on storage.objects;
create policy "replace your own files" on storage.objects for update to authenticated
  using ((storage.foldername(name))[1] = auth.uid()::text);
drop policy if exists "delete your own files" on storage.objects;
create policy "delete your own files" on storage.objects for delete to authenticated
  using ((storage.foldername(name))[1] = auth.uid()::text);
drop policy if exists "public pictures and previews" on storage.objects;
create policy "public pictures and previews" on storage.objects for select
  using (bucket_id in ('avatars', 'previews', 'covers'));
-- full songs: only through the "download" function, which checks purchases

-- ------------------------------------------------------------ live updates
do $$ begin
  begin alter publication supabase_realtime add table public.messages; exception when others then null; end;
  begin alter publication supabase_realtime add table public.profiles; exception when others then null; end;
  begin alter publication supabase_realtime add table public.posts; exception when others then null; end;
end $$;
