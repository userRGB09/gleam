// A short-lived download link for a Marketplace song you own (bought, free
// and "got", or your own upload).
import { createClient } from "npm:@supabase/supabase-js@2";
import { cors, json } from "../_shared/cors.ts";

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return new Response("ok", { headers: cors });
  const auth = req.headers.get("Authorization") ?? "";
  const sb = createClient(Deno.env.get("SUPABASE_URL")!, Deno.env.get("SUPABASE_ANON_KEY")!, { global: { headers: { Authorization: auth } } });
  const admin = createClient(Deno.env.get("SUPABASE_URL")!, Deno.env.get("SUPABASE_SERVICE_ROLE_KEY")!);
  const { data: { user } } = await sb.auth.getUser();
  if (!user) return json({ error: "Sign in first." }, 401);
  const { song_id } = await req.json();
  const { data: song } = await admin.from("market_songs").select("id, artist_id, file_path, downloads").eq("id", song_id).single();
  if (!song) return json({ error: "That song isn't in the Marketplace." }, 404);
  const owns = song.artist_id === user.id ||
    !!(await admin.from("purchases").select("id").eq("buyer", user.id).eq("song", song.id).maybeSingle()).data;
  if (!owns) return json({ error: "Buy or get this song first." }, 403);
  const { data, error } = await admin.storage.from("market").createSignedUrl(song.file_path, 120);
  if (error) return json({ error: error.message }, 500);
  await admin.from("market_songs").update({ downloads: song.downloads + 1 }).eq("id", song.id);
  return json({ url: data.signedUrl });
});
