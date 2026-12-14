// Starts a Stripe Checkout for one Marketplace song. Needs the function
// secrets STRIPE_SECRET_KEY (sk_test_… until there's a live account).
import Stripe from "npm:stripe@17";
import { createClient } from "npm:@supabase/supabase-js@2";
import { cors, json } from "../_shared/cors.ts";

const stripe = new Stripe(Deno.env.get("STRIPE_SECRET_KEY") ?? "", { apiVersion: "2024-06-20" });

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return new Response("ok", { headers: cors });
  const auth = req.headers.get("Authorization") ?? "";
  const sb = createClient(Deno.env.get("SUPABASE_URL")!, Deno.env.get("SUPABASE_ANON_KEY")!, { global: { headers: { Authorization: auth } } });
  const { data: { user } } = await sb.auth.getUser();
  if (!user) return json({ error: "Sign in to buy songs." }, 401);
  const { song_id } = await req.json();
  const { data: song } = await sb.from("market_songs").select("id, title, artist_name, price_cents").eq("id", song_id).single();
  if (!song) return json({ error: "That song isn't in the Marketplace." }, 404);
  if (song.price_cents === 0) return json({ error: "This song is free." }, 400);
  const session = await stripe.checkout.sessions.create({
    mode: "payment",
    line_items: [{
      quantity: 1,
      price_data: { currency: "usd", unit_amount: song.price_cents, product_data: { name: `${song.title} by ${song.artist_name}` } },
    }],
    metadata: { buyer: user.id, song: song.id },
    success_url: "https://github.com/userRGB09/gleam#thanks-for-buying",
    cancel_url: "https://github.com/userRGB09/gleam",
  });
  return json({ url: session.url, id: session.id });
});
