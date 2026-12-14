// Stripe calls this when a payment completes; it records the purchase.
// Needs STRIPE_SECRET_KEY and STRIPE_WEBHOOK_SECRET. Deploy with
// --no-verify-jwt (Stripe doesn't send a Supabase token).
import Stripe from "npm:stripe@17";
import { createClient } from "npm:@supabase/supabase-js@2";

const stripe = new Stripe(Deno.env.get("STRIPE_SECRET_KEY") ?? "", { apiVersion: "2024-06-20" });
const admin = createClient(Deno.env.get("SUPABASE_URL")!, Deno.env.get("SUPABASE_SERVICE_ROLE_KEY")!);

Deno.serve(async (req) => {
  const sig = req.headers.get("stripe-signature") ?? "";
  const body = await req.text();
  let event: Stripe.Event;
  try {
    event = await stripe.webhooks.constructEventAsync(body, sig, Deno.env.get("STRIPE_WEBHOOK_SECRET") ?? "");
  } catch (e) {
    return new Response(`bad signature: ${e}`, { status: 400 });
  }
  if (event.type === "checkout.session.completed") {
    const s = event.data.object as Stripe.Checkout.Session;
    if (s.payment_status === "paid" && s.metadata?.buyer && s.metadata?.song) {
      await admin.from("purchases").upsert({
        buyer: s.metadata.buyer, song: s.metadata.song, amount_cents: s.amount_total ?? 0, stripe_session: s.id,
      }, { onConflict: "buyer,song" });
    }
  }
  return new Response("ok");
});
