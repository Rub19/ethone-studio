# clip.ethone.dev

Site d'Ethone Clip (landing, Mes clips, pages de partage) et API des clips, sur Cloudflare Workers.
Les vidéos sont dans R2 (sortie de données gratuite) ; les comptes et les infos des clips dans Supabase.

## Mise en route

1. **Supabase** : projet des comptes Ethone (`bvgifyzhpzkbrwdjrqsg`), tables `ethone_clips` et `ethone_clip_keys`
   (`supabase/schema.sql`, déjà appliqué). Ajoute `https://clip.ethone.dev/app` aux URL de redirection
   (Authentication › URL Configuration).
2. **R2** : `npx wrangler r2 bucket create ethone-clips`.
3. **Variables** : dans `wrangler.jsonc`, `SUPABASE_URL` et `SUPABASE_ANON_KEY` (clé publishable).
4. **Secrets** :
   ```bash
   npx wrangler secret put SUPABASE_SERVICE_KEY   # clé service_role / secret
   npx wrangler secret put SIGNING_KEY            # 32 octets aléatoires : openssl rand -hex 32
   ```
5. `npx wrangler deploy` (le domaine clip.ethone.dev est créé par la route).

`base.css`, `shared.js` et `fonts/` sont repris de `site/` (studio.ethone.dev) pour garder la même DA.

## API

| Route | Rôle |
|---|---|
| `POST /api/clips` | Démarre un envoi (ligne en base + upload multipart R2) |
| `PUT /api/clips/:id/parts/:n` | Une partie (50 Mo max) |
| `POST /api/clips/:id/complete` | Termine l'envoi |
| `PUT /api/clips/:id/thumb` | Miniature JPEG |
| `GET/PATCH/DELETE /api/clips[/:id]` | Liste, titre et visibilité, suppression |
| `GET/POST/DELETE /api/keys` | Clés d'envoi de l'app (gardées hachées) |
| `/c/:id` · `/v/:id.mp4` · `/t/:id.jpg` | Page de partage (aperçu Discord), vidéo (Range), miniature |

Authentification : `Bearer <jeton Supabase>` depuis le site, `Clip <clé>` depuis l'app.
Les clips privés sont servis par liens signés (6 h).
