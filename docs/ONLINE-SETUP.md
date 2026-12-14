# Setting up Gleam online

Gleam Messenger, the Marketplace and Gleam Charts run on your Supabase
project (`ungqzofafbhqxsxyizhz`). The app already knows the project's address
and publishable key. The server needs setting up once.

## 1. The database (5 minutes, needed for everything online)

1. Open your project at supabase.com.
2. Click **SQL Editor** in the left bar, then **New query**.
3. Open `supabase/schema.sql` from this repository, copy all of it, paste it
   into the editor, and click **Run**. It should say "Success. No rows
   returned". Running it again later is safe.

That creates profiles, friends, posts, guestbooks, messages, the
Marketplace, the charts, picture and song storage, and the rules for who can
read and change what.

## 2. Sign-ups

Under **Authentication → Sign In / Providers**, Email is on by default.
By default people confirm their email before signing in. To try Gleam
quickly, you can turn off **Confirm email** while testing, and turn it back
on later.

## 3. The Marketplace's server functions (for downloads and payments)

Free songs and downloads need the `download` function. Paid songs also need
`checkout` and `stripe-webhook`. In Terminal, in the folder with this
repository:

```
npx supabase login
npx supabase link --project-ref ungqzofafbhqxsxyizhz
npx supabase functions deploy download
npx supabase functions deploy checkout
npx supabase functions deploy stripe-webhook --no-verify-jwt
```

## 4. Stripe (paid songs)

Stripe has a **test mode**, where checkout works with test card
`4242 4242 4242 4242` and no real money moves. Real payments need a Stripe
account in an adult's name (it holds money and pays artists).

1. In Stripe (test mode), copy the **secret key** (`sk_test_…`).
2. Add a webhook: **Developers → Webhooks → Add endpoint**, URL
   `https://ungqzofafbhqxsxyizhz.supabase.co/functions/v1/stripe-webhook`,
   event `checkout.session.completed`. Copy its **signing secret**
   (`whsec_…`).
3. Give both to the functions. Never paste them into a chat or into the app:

```
npx supabase secrets set STRIPE_SECRET_KEY=sk_test_... STRIPE_WEBHOOK_SECRET=whsec_...
```

## Safety built in

- Messages only go between friends (Gleamers who follow each other).
- Anyone can block someone, which stops their messages and guestbook
  comments, or report a profile or song.
- Sellers must confirm they have the rights to every song they list.
- Full songs are never public: they download through a short-lived link only
  for people who own them.
- Sharing what you play (for friends and Gleam Charts) can be turned off in
  Edit Profile.
