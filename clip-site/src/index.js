// clip.ethone.dev: static site + clips API.
// Videos live in R2 (free egress), accounts and metadata in Supabase.
// The Worker checks ownership itself. It reaches Supabase with the service key if set, otherwise
// with the publishable key plus the x-clip-worker secret that the RLS policies require.

const PART_SIZE = 50 * 1024 * 1024; // R2 parts: 5 MiB to 5 GiB, under the Workers request body limit
const MAX_CLIP = 2 * 1024 * 1024 * 1024;
const CACHE_MAX = 500 * 1024 * 1024; // objets du cache Cloudflare : 512 Mo max
const ID_ALPHABET = '23456789abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ';

export default {
  async fetch(req, env, ctx) {
    const url = new URL(req.url);
    const p = url.pathname;
    try {
      if (p.startsWith('/api/')) return await api(req, env, url);
      let m;
      if ((m = p.match(/^\/v\/([\w]+)(?:\.mp4)?$/))) return await video(req, env, url, m[1], ctx);
      if ((m = p.match(/^\/t\/([\w]+)(?:\.jpg)?$/))) return await thumb(env, url, m[1]);
      if ((m = p.match(/^\/c\/([\w]+)$/))) return await sharePage(env, url, m[1]);
      return env.ASSETS.fetch(req);
    } catch (e) {
      if (e instanceof HttpError) return json({ error: e.message }, e.status);
      console.error(e);
      return json({ error: 'erreur interne' }, 500);
    }
  },
};

class HttpError extends Error {
  constructor(status, message) { super(message); this.status = status; }
}
const fail = (status, message) => { throw new HttpError(status, message); };
const json = (data, status = 200, headers = {}) =>
  new Response(JSON.stringify(data), { status, headers: { 'content-type': 'application/json; charset=utf-8', 'cache-control': 'no-store', ...headers } });

/* ---------- Supabase (PostgREST + Auth) ---------- */

async function db(env, path, init = {}) {
  const res = await fetch(`${env.SUPABASE_URL}/rest/v1/${path}`, {
    ...init,
    headers: {
      apikey: env.SUPABASE_SERVICE_KEY || env.SUPABASE_ANON_KEY,
      authorization: `Bearer ${env.SUPABASE_SERVICE_KEY || env.SUPABASE_ANON_KEY}`,
      ...(env.CLIP_DB_SECRET ? { 'x-clip-worker': env.CLIP_DB_SECRET } : {}),
      'content-type': 'application/json',
      prefer: 'return=representation',
      ...(init.headers || {}),
    },
  });
  if (!res.ok) {
    console.error('supabase', res.status, await res.text());
    fail(502, 'base de données indisponible');
  }
  return res.status === 204 ? null : res.json();
}

// Rester dans l'offre gratuite de R2 : quota par compte, nombre de comptes cloud, plafond global.
async function stats(env, uid) {
  const s = await db(env, 'rpc/ethone_clip_stats', { method: 'POST', body: JSON.stringify({ uid }) });
  const full = !s.member && s.accounts >= Number(env.MAX_ACCOUNTS);
  return { ...s, quota: Number(env.QUOTA_BYTES), full };
}
function checkRoom(env, s, size) {
  if (s.full) fail(403, `Le cloud gratuit est limité à ${env.MAX_ACCOUNTS} comptes pour l'instant : réessaie plus tard`);
  if (s.used + size > s.quota) fail(413, 'Ton espace cloud est plein : supprime des clips');
  if (s.total + size > Number(env.TOTAL_BYTES)) fail(507, "Le cloud gratuit est plein pour l'instant : réessaie plus tard");
}

async function sha256(text) {
  const buf = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text));
  return [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, '0')).join('');
}

// Web: Supabase access token. Desktop app: "Clip <key>" generated on /app.
async function userOf(req, env) {
  const auth = req.headers.get('authorization') || '';
  if (auth.startsWith('Clip ')) {
    const hash = await sha256(auth.slice(5).trim());
    const rows = await db(env, `ethone_clip_keys?key_hash=eq.${hash}&select=user_id`);
    if (!rows.length) fail(401, 'clé invalide');
    db(env, `ethone_clip_keys?key_hash=eq.${hash}`, { method: 'PATCH', body: JSON.stringify({ last_used: new Date().toISOString() }), headers: { prefer: 'return=minimal' } }).catch(() => {});
    return rows[0].user_id;
  }
  if (auth.startsWith('Bearer ')) {
    const res = await fetch(`${env.SUPABASE_URL}/auth/v1/user`, { headers: { apikey: env.SUPABASE_ANON_KEY, authorization: auth } });
    if (!res.ok) fail(401, 'session expirée');
    return (await res.json()).id;
  }
  fail(401, 'connexion requise');
}

function newId(n = 10) {
  const bytes = crypto.getRandomValues(new Uint8Array(n));
  return [...bytes].map((b) => ID_ALPHABET[b % ID_ALPHABET.length]).join('');
}

const objectKey = (clip) => `u/${clip.user_id}/${clip.id}.mp4`;

/* ---------- Signed media URLs for private clips ---------- */

async function hmac(env, msg) {
  const key = await crypto.subtle.importKey('raw', new TextEncoder().encode(env.SIGNING_KEY), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  const sig = await crypto.subtle.sign('HMAC', key, new TextEncoder().encode(msg));
  return btoa(String.fromCharCode(...new Uint8Array(sig))).replace(/[+/=]/g, (c) => ({ '+': '-', '/': '_', '=': '' })[c]);
}
async function signedPath(env, kind, id) {
  const exp = Math.floor(Date.now() / 1000) + 6 * 3600;
  return `/${kind}/${id}?exp=${exp}&sig=${await hmac(env, `${kind}:${id}:${exp}`)}`;
}
async function signatureOk(env, kind, id, url) {
  const exp = Number(url.searchParams.get('exp'));
  const sig = url.searchParams.get('sig');
  if (!exp || !sig || exp < Date.now() / 1000) return false;
  return sig === (await hmac(env, `${kind}:${id}:${exp}`));
}

async function present(env, c) {
  return {
    id: c.id, title: c.title, game: c.game, event: c.event, duration: c.duration, width: c.width, height: c.height,
    size: c.size, public: c.public, views: c.views, created_at: c.created_at,
    share: `/c/${c.id}`,
    video: c.public ? `/v/${c.id}.mp4` : await signedPath(env, 'v', c.id),
    thumb: c.has_thumb ? (c.public ? `/t/${c.id}.jpg` : await signedPath(env, 't', c.id)) : null,
  };
}

/* ---------- API ---------- */

async function api(req, env, url) {
  const p = url.pathname.slice(4);
  const method = req.method;

  if (p === '/config' && method === 'GET') {
    return json({ supabaseUrl: env.SUPABASE_URL, anonKey: env.SUPABASE_ANON_KEY });
  }

  const uid = await userOf(req, env);
  let m;

  if (p === '/me' && method === 'GET') {
    const s = await stats(env, uid);
    return json({ id: uid, used: s.used, quota: s.quota, full: s.full });
  }

  // List own clips
  if (p === '/clips' && method === 'GET') {
    const rows = await db(env, `ethone_clips?user_id=eq.${uid}&status=eq.ready&order=created_at.desc&limit=200`);
    return json(await Promise.all(rows.map((c) => present(env, c))));
  }

  // Start an upload: row + R2 multipart
  if (p === '/clips' && method === 'POST') {
    const b = await req.json();
    const size = Number(b.size);
    if (!(size > 0 && size <= MAX_CLIP)) fail(400, 'taille invalide');
    checkRoom(env, await stats(env, uid), size);
    const clip = { id: newId(), user_id: uid, title: String(b.title || '').slice(0, 120), game: String(b.game || '').slice(0, 60), event: String(b.event || '').slice(0, 60), duration: Number(b.duration) || null, width: b.width | 0 || null, height: b.height | 0 || null, size, public: !!b.public };
    const up = await env.CLIPS.createMultipartUpload(objectKey(clip), { httpMetadata: { contentType: 'video/mp4' } });
    await db(env, 'ethone_clips', { method: 'POST', body: JSON.stringify({ ...clip, upload_id: up.uploadId }) });
    return json({ id: clip.id, partSize: PART_SIZE, parts: Math.ceil(size / PART_SIZE) }, 201);
  }

  if ((m = p.match(/^\/clips\/(\w+)(\/.*)?$/))) {
    const [clip] = await db(env, `ethone_clips?id=eq.${m[1]}&user_id=eq.${uid}`);
    if (!clip) fail(404, 'clip introuvable');
    const sub = m[2] || '';
    let k;

    if ((k = sub.match(/^\/parts\/(\d+)$/)) && method === 'PUT') {
      if (clip.status !== 'uploading') fail(409, 'upload terminé');
      const n = Number(k[1]);
      const len = Number(req.headers.get('content-length'));
      if (!(n >= 1 && n <= Math.ceil(clip.size / PART_SIZE)) || !(len > 0 && len <= PART_SIZE)) fail(400, 'partie invalide');
      const part = await env.CLIPS.resumeMultipartUpload(objectKey(clip), clip.upload_id).uploadPart(n, req.body);
      return json({ partNumber: part.partNumber, etag: part.etag });
    }

    if (sub === '/complete' && method === 'POST') {
      if (clip.status !== 'uploading') fail(409, 'upload terminé');
      const { parts } = await req.json();
      const obj = await env.CLIPS.resumeMultipartUpload(objectKey(clip), clip.upload_id).complete(parts);
      if (obj.size > clip.size) {
        // Plus gros qu'annoncé : le quota a été vérifié sur la taille annoncée.
        await env.CLIPS.delete(objectKey(clip));
        await db(env, `ethone_clips?id=eq.${clip.id}`, { method: 'DELETE', headers: { prefer: 'return=minimal' } });
        fail(413, 'clip plus gros que la taille annoncée');
      }
      const [row] = await db(env, `ethone_clips?id=eq.${clip.id}`, { method: 'PATCH', body: JSON.stringify({ status: 'ready', size: obj.size, upload_id: null }) });
      return json(await present(env, row));
    }

    if (sub === '/thumb' && method === 'PUT') {
      const len = Number(req.headers.get('content-length'));
      if (!(len > 0 && len <= 1024 * 1024)) fail(400, 'miniature trop lourde');
      await env.CLIPS.put(objectKey(clip).replace(/\.mp4$/, '.jpg'), req.body, { httpMetadata: { contentType: 'image/jpeg' } });
      await db(env, `ethone_clips?id=eq.${clip.id}`, { method: 'PATCH', body: JSON.stringify({ has_thumb: true }), headers: { prefer: 'return=minimal' } });
      return json({ ok: true });
    }

    if (sub === '' && method === 'PATCH') {
      const b = await req.json();
      const patch = {};
      if ('title' in b) patch.title = String(b.title).slice(0, 120);
      if ('public' in b) patch.public = !!b.public;
      const [row] = await db(env, `ethone_clips?id=eq.${clip.id}`, { method: 'PATCH', body: JSON.stringify(patch) });
      return json(await present(env, row));
    }

    if (sub === '' && method === 'DELETE') {
      if (clip.status === 'uploading' && clip.upload_id) await env.CLIPS.resumeMultipartUpload(objectKey(clip), clip.upload_id).abort().catch(() => {});
      await env.CLIPS.delete([objectKey(clip), objectKey(clip).replace(/\.mp4$/, '.jpg')]);
      await db(env, `ethone_clips?id=eq.${clip.id}`, { method: 'DELETE', headers: { prefer: 'return=minimal' } });
      return json({ ok: true });
    }
  }

  // Upload keys for the desktop app (shown once, stored hashed)
  if (p === '/keys' && method === 'GET') {
    return json(await db(env, `ethone_clip_keys?user_id=eq.${uid}&select=key_hash,label,created_at,last_used&order=created_at.desc`));
  }
  if (p === '/keys' && method === 'POST') {
    const b = await req.json().catch(() => ({}));
    if ((await stats(env, uid)).full) fail(403, `Le cloud gratuit est limité à ${env.MAX_ACCOUNTS} comptes pour l'instant : réessaie plus tard`);
    const key = `ec_${newId(32)}`;
    await db(env, 'ethone_clip_keys', { method: 'POST', body: JSON.stringify({ key_hash: await sha256(key), user_id: uid, label: String(b.label || 'Mon PC').slice(0, 40) }), headers: { prefer: 'return=minimal' } });
    return json({ key }, 201);
  }
  if ((m = p.match(/^\/keys\/([0-9a-f]{64})$/)) && method === 'DELETE') {
    await db(env, `ethone_clip_keys?key_hash=eq.${m[1]}&user_id=eq.${uid}`, { method: 'DELETE', headers: { prefer: 'return=minimal' } });
    return json({ ok: true });
  }

  fail(404, 'route inconnue');
}

/* ---------- Media ---------- */

async function publicOrSigned(env, url, kind, id) {
  const [clip] = await db(env, `ethone_clips?id=eq.${id}&status=eq.ready&select=id,user_id,public,title,game,event,width,height,duration,views,has_thumb,created_at`);
  if (!clip) return null;
  if (!clip.public && !(await signatureOk(env, kind, id, url))) return null;
  return clip;
}

async function video(req, env, url, id, ctx) {
  const clip = await publicOrSigned(env, url, 'v', id);
  if (!clip) return new Response('Clip introuvable', { status: 404 });
  // Clips publics : servis depuis le cache Cloudflare, pour ne pas relire R2 à chaque vue.
  const cacheKey = new Request(`${url.origin}/v/${clip.id}.mp4`, { headers: req.headers.has('range') ? { range: req.headers.get('range') } : {} });
  const cacheable = clip.public && !url.searchParams.has('dl') && req.method === 'GET';
  // Une vue = le début de la lecture (sans Range, ou Range depuis l'octet 0).
  const range = req.headers.get('range');
  if (clip.public && (!range || /^bytes=0-/.test(range))) ctx.waitUntil(db(env, 'rpc/ethone_clip_view', { method: 'POST', body: JSON.stringify({ cid: clip.id }) }).catch(() => {}));
  if (cacheable) {
    const hit = await caches.default.match(cacheKey);
    if (hit) return hit;
  }
  const obj = await env.CLIPS.get(objectKey(clip), { range: req.headers, onlyIf: req.headers });
  if (!obj) return new Response('Clip introuvable', { status: 404 });
  const headers = new Headers();
  obj.writeHttpMetadata(headers);
  headers.set('etag', obj.httpEtag);
  headers.set('accept-ranges', 'bytes');
  headers.set('cache-control', clip.public ? 'public, max-age=86400' : 'private, max-age=3600');
  if (!('body' in obj)) return new Response(null, { status: 304, headers });
  if (url.searchParams.has('dl')) headers.set('content-disposition', `attachment; filename="${(clip.title || clip.id).replace(/[^\w\- ]/g, '')}.mp4"`);
  const r = obj.range;
  if (r && req.headers.has('range')) {
    const offset = r.offset ?? obj.size - r.suffix;
    const length = r.length ?? obj.size - offset;
    headers.set('content-range', `bytes ${offset}-${offset + length - 1}/${obj.size}`);
    headers.set('content-length', String(length));
    if (cacheable && obj.size <= CACHE_MAX) ctx.waitUntil(fillCache(env, clip, url, headers));
    return new Response(obj.body, { status: 206, headers });
  }
  headers.set('content-length', String(obj.size));
  if (cacheable && obj.size <= CACHE_MAX) {
    const [a, b] = obj.body.tee();
    ctx.waitUntil(caches.default.put(new Request(`${url.origin}/v/${clip.id}.mp4`), new Response(b, { headers })));
    return new Response(a, { headers });
  }
  return new Response(obj.body, { headers });
}

// Les lecteurs vidéo ne demandent que des morceaux : on met le fichier entier en cache une fois.
async function fillCache(env, clip, url, partial) {
  const full = await env.CLIPS.get(objectKey(clip));
  if (!full) return;
  const headers = new Headers(partial);
  headers.delete('content-range');
  headers.set('content-length', String(full.size));
  await caches.default.put(new Request(`${url.origin}/v/${clip.id}.mp4`), new Response(full.body, { headers }));
}

async function thumb(env, url, id) {
  const clip = await publicOrSigned(env, url, 't', id);
  const obj = clip && (await env.CLIPS.get(objectKey(clip).replace(/\.mp4$/, '.jpg')));
  if (!obj) return new Response('Introuvable', { status: 404 });
  return new Response(obj.body, { headers: { 'content-type': 'image/jpeg', 'cache-control': clip.public ? 'public, max-age=86400' : 'private, max-age=3600' } });
}

const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);

async function sharePage(env, url, id) {
  const [clip] = await db(env, `ethone_clips?id=eq.${id}&status=eq.ready&public=eq.true&select=id,title,game,event,width,height,duration,views,has_thumb,created_at`);
  if (!clip) {
    const res = await env.ASSETS.fetch(new Request(new URL('/404.html', url)));
    return new Response(res.body, { status: 404, headers: res.headers });
  }
  const origin = url.origin;
  const title = clip.title || [clip.event, clip.game].filter(Boolean).join(' · ') || 'Clip';
  const vid = `${origin}/v/${clip.id}.mp4`;
  const when = new Date(clip.created_at).toLocaleDateString('fr-FR', { day: 'numeric', month: 'long', year: 'numeric' });
  const html = `<!doctype html>
<html lang="fr">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
  <title>${esc(title)} · Ethone Clip</title>
  <meta name="theme-color" content="#0e0e0e">
  <meta property="og:site_name" content="Ethone Clip">
  <meta property="og:title" content="${esc(title)}">
  <meta property="og:description" content="${esc([clip.game, when].filter(Boolean).join(' · '))}">
  <meta property="og:type" content="video.other">
  <meta property="og:url" content="${origin}/c/${clip.id}">
  <meta property="og:video" content="${vid}">
  <meta property="og:video:secure_url" content="${vid}">
  <meta property="og:video:type" content="video/mp4">
  ${clip.width ? `<meta property="og:video:width" content="${clip.width}"><meta property="og:video:height" content="${clip.height}">` : ''}
  ${clip.has_thumb ? `<meta property="og:image" content="${origin}/t/${clip.id}.jpg">` : ''}
  <meta name="twitter:card" content="player">
  <link rel="icon" href="/icons/clip.svg" type="image/svg+xml">
  <script>try { const t = localStorage.getItem("ethone-theme"); if (t === "dark" || t === "light") document.documentElement.dataset.theme = t; } catch {}</script>
  <link rel="stylesheet" href="/fonts/fonts.css">
  <link rel="stylesheet" href="/base.css">
  <link rel="stylesheet" href="/clip.css">
  <link rel="stylesheet" href="/app.css">
</head>
<body class="share">
  <header class="nav scrolled">
    <a class="brand" href="/"><img src="/icons/clip.svg" alt="" width="30" height="30"><span>Ethone <i>Clip</i></span></a>
    <a class="pill" href="/#telecharger">Télécharger Clip</a>
  </header>
  <main class="share-main">
    <video class="player" src="/v/${clip.id}.mp4" ${clip.has_thumb ? `poster="/t/${clip.id}.jpg"` : ''} controls autoplay muted playsinline preload="metadata"></video>
    <div class="share-meta">
      <div>
        <p class="eyebrow">${esc(clip.game || 'Clip')}${clip.event ? ` · ${esc(clip.event)}` : ''}</p>
        <h1 class="share-title">${esc(title)}</h1>
        <p class="muted">${esc(when)} · ${clip.views} vue${clip.views > 1 ? 's' : ''}</p>
      </div>
      <div class="cta">
        <button class="button ghost" type="button" onclick="navigator.clipboard.writeText(location.href).then(()=>{this.textContent='Lien copié'})">Copier le lien</button>
        <a class="button primary" href="/v/${clip.id}.mp4?dl">Télécharger</a>
      </div>
    </div>
    <aside class="promo">
      <img src="/icons/clip.svg" alt="" width="44" height="44">
      <div>
        <strong>Tes meilleurs moments, clippés tout seuls.</strong>
        <p class="muted">Ethone Clip garde les dernières minutes de ta partie et sauve tes kills, aces et buts sans que tu touches à rien. Gratuit, sans filigrane.</p>
      </div>
      <a class="button primary" href="/#telecharger">Télécharger Clip</a>
    </aside>
  </main>
  <footer class="footer"><div><img src="/icons/clip.svg" alt="" width="22" height="22"><span>Clippé avec Ethone Clip</span></div><nav><a href="/">Découvrir Clip</a><a href="/confidentialite">Confidentialité</a></nav></footer>
</body>
</html>`;
  return new Response(html, { headers: { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'public, max-age=60' } });
}
