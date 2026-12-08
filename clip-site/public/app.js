// Mes clips: Supabase sign-in without an SDK (OAuth / magic link, implicit flow), then the Worker API.
import { themeToggle } from '/shared.js';

const KEY = 'ethone-clip-session';
const CONNECT = 'ethone-clip-connect';
const $ = (id) => document.getElementById(id);
let cfg;
let clips = [];
let game = 'Tous';

/* ---------- Session ---------- */

const load = () => { try { return JSON.parse(localStorage.getItem(KEY)); } catch { return null; } };
const save = (s) => { try { s ? localStorage.setItem(KEY, JSON.stringify(s)) : localStorage.removeItem(KEY); } catch { /* private mode */ } };

function fromHash() {
  const h = new URLSearchParams(location.hash.slice(1));
  if (!h.get('access_token')) return null;
  history.replaceState(null, '', location.pathname);
  return { access: h.get('access_token'), refresh: h.get('refresh_token'), exp: Date.now() / 1000 + Number(h.get('expires_in') || 3600) };
}

async function session() {
  let s = load();
  if (!s) return null;
  if (s.exp - 60 < Date.now() / 1000) {
    const r = await fetch(`${cfg.supabaseUrl}/auth/v1/token?grant_type=refresh_token`, {
      method: 'POST', headers: { apikey: cfg.anonKey, 'content-type': 'application/json' }, body: JSON.stringify({ refresh_token: s.refresh }),
    });
    if (!r.ok) { save(null); return null; }
    const d = await r.json();
    s = { access: d.access_token, refresh: d.refresh_token, exp: Date.now() / 1000 + d.expires_in };
    save(s);
  }
  return s;
}

async function api(path, init = {}) {
  const s = await session();
  if (!s) { show(false); throw new Error('déconnecté'); }
  const r = await fetch(`/api${path}`, { ...init, headers: { authorization: `Bearer ${s.access}`, 'content-type': 'application/json', ...(init.headers || {}) } });
  if (r.status === 401) { save(null); show(false); throw new Error('déconnecté'); }
  const d = await r.json();
  if (!r.ok) throw new Error(d.error || 'erreur');
  return d;
}

/* ---------- Views ---------- */

function show(loggedIn) {
  $('login').hidden = loggedIn;
  $('library').hidden = !loggedIn;
  $('logout').hidden = !loggedIn;
}

const fmtSize = (b) => b >= 1e9 ? `${(b / 1e9).toLocaleString('fr-FR', { maximumFractionDigits: 1 })} Go` : `${Math.max(1, Math.round(b / 1e6))} Mo`;
const fmtDur = (s) => s ? `${Math.floor(s / 60)}:${String(Math.round(s % 60)).padStart(2, '0')}` : '';
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);

function renderFilters() {
  const games = ['Tous', ...new Set(clips.map((c) => c.game).filter(Boolean))];
  $('filters').innerHTML = games.map((g) => `<button role="tab" aria-selected="${g === game}" class="chip-btn${g === game ? ' on' : ''}">${esc(g)}</button>`).join('');
  $('filters').querySelectorAll('button').forEach((b, i) => b.addEventListener('click', () => { game = games[i]; renderFilters(); renderClips(); }));
}

function renderClips() {
  const list = clips.filter((c) => game === 'Tous' || c.game === game);
  $('empty').hidden = clips.length > 0;
  $('clips').innerHTML = list.map((c) => `
    <li class="clip-card" data-id="${c.id}">
      <button class="thumb" data-act="play" aria-label="Lire ${esc(c.title || c.event)}">
        ${c.thumb ? `<img src="${c.thumb}" alt="" loading="lazy">` : `<video src="${c.video}#t=1" preload="metadata" muted></video>`}
        <span class="dur">${fmtDur(c.duration)}</span>
        ${c.event ? `<span class="evt">${esc(c.event)}</span>` : ''}
      </button>
      <div class="clip-body">
        <input class="clip-title" value="${esc(c.title)}" placeholder="${esc([c.event, c.game].filter(Boolean).join(' · ') || 'Sans titre')}" aria-label="Titre du clip" maxlength="120">
        <p class="muted small">${esc(c.game || 'Clip')} · ${new Date(c.created_at).toLocaleDateString('fr-FR', { day: 'numeric', month: 'short' })} · ${fmtSize(c.size)}${c.public ? ` · ${c.views} vue${c.views > 1 ? 's' : ''}` : ''}</p>
        <div class="clip-actions">
          <label class="switch"><input type="checkbox" data-act="public" ${c.public ? 'checked' : ''}><span></span>Public</label>
          <button class="mini" data-act="copy" ${c.public ? '' : 'disabled title="Rends le clip public pour le partager"'}>Copier le lien</button>
          <a class="mini" href="${c.video}${c.video.includes('?') ? '&' : '?'}dl" download>Télécharger</a>
          <button class="mini danger" data-act="delete">Supprimer</button>
        </div>
      </div>
    </li>`).join('');
}

async function refresh() {
  const [me, list, keys] = await Promise.all([api('/me'), api('/clips'), api('/keys')]);
  clips = list;
  const pct = Math.min(100, (me.used / me.quota) * 100);
  $('usage-fill').style.width = `${pct}%`;
  $('usage-text').textContent = `${fmtSize(me.used)} sur ${fmtSize(me.quota)}`;
  renderFilters();
  renderClips();
  renderKeys(keys);
}

function renderKeys(keys) {
  $('key-list').innerHTML = keys.map((k) => `
    <li><div><strong>${esc(k.label)}</strong><span class="muted small">Créée le ${new Date(k.created_at).toLocaleDateString('fr-FR')}${k.last_used ? ` · utilisée le ${new Date(k.last_used).toLocaleDateString('fr-FR')}` : ''}</span></div>
    <button class="mini danger" data-hash="${k.key_hash}">Révoquer</button></li>`).join('');
}

/* ---------- Events ---------- */

function wire() {
  $('discord').addEventListener('click', (e) => {
    e.preventDefault();
    location.href = `${cfg.supabaseUrl}/auth/v1/authorize?provider=discord&redirect_to=${encodeURIComponent(location.origin + '/app')}`;
  });
  $('magic').addEventListener('submit', async (e) => {
    e.preventDefault();
    const email = new FormData(e.target).get('email');
    const r = await fetch(`${cfg.supabaseUrl}/auth/v1/otp?redirect_to=${encodeURIComponent(location.origin + '/app')}`, {
      method: 'POST', headers: { apikey: cfg.anonKey, 'content-type': 'application/json' }, body: JSON.stringify({ email, create_user: true }),
    });
    $('login-msg').textContent = r.ok ? 'Lien envoyé. Ouvre ton e-mail sur cet appareil.' : 'Envoi impossible, réessaie dans une minute.';
  });
  $('logout').addEventListener('click', () => { save(null); show(false); });

  $('clips').addEventListener('click', async (e) => {
    const el = e.target.closest('[data-act]');
    const card = e.target.closest('.clip-card');
    if (!el || !card) return;
    const c = clips.find((x) => x.id === card.dataset.id);
    const act = el.dataset.act;
    if (act === 'play') {
      $('viewer-video').src = c.video;
      $('viewer').showModal();
      $('viewer-video').play().catch(() => {});
    } else if (act === 'copy') {
      await navigator.clipboard.writeText(location.origin + c.share);
      el.textContent = 'Lien copié';
      setTimeout(() => { el.textContent = 'Copier le lien'; }, 1600);
    } else if (act === 'delete') {
      if (!confirm('Supprimer ce clip du cloud ? Il reste sur ton PC.')) return;
      await api(`/clips/${c.id}`, { method: 'DELETE' });
      clips = clips.filter((x) => x.id !== c.id);
      renderFilters();
      renderClips();
    }
  });
  $('clips').addEventListener('change', async (e) => {
    const card = e.target.closest('.clip-card');
    if (!card) return;
    const i = clips.findIndex((x) => x.id === card.dataset.id);
    const patch = e.target.dataset.act === 'public' ? { public: e.target.checked } : e.target.classList.contains('clip-title') ? { title: e.target.value } : null;
    if (!patch) return;
    clips[i] = await api(`/clips/${clips[i].id}`, { method: 'PATCH', body: JSON.stringify(patch) });
    if ('public' in patch) renderClips();
  });
  $('viewer').addEventListener('close', () => { $('viewer-video').pause(); $('viewer-video').removeAttribute('src'); });
  $('viewer').addEventListener('click', (e) => { if (e.target === $('viewer')) $('viewer').close(); });

  $('new-key').addEventListener('click', async () => {
    const label = prompt('Nom de ce PC', 'Mon PC');
    if (label === null) return;
    let key;
    try { ({ key } = await api('/keys', { method: 'POST', body: JSON.stringify({ label }) })); } catch (e) { alert(e.message); return; }
    $('new-key-value').textContent = key;
    $('open-in-app').href = `ethone-clip://link?key=${encodeURIComponent(key)}&server=${encodeURIComponent(location.origin)}`;
    $('new-key-box').hidden = false;
    renderKeys(await api('/keys'));
  });
  $('copy-key').addEventListener('click', async (e) => {
    await navigator.clipboard.writeText($('new-key-value').textContent);
    e.target.textContent = 'Copiée';
  });
  $('key-list').addEventListener('click', async (e) => {
    const b = e.target.closest('[data-hash]');
    if (!b || !confirm('Révoquer cette clé ? Ce PC ne pourra plus envoyer de clips.')) return;
    await api(`/keys/${b.dataset.hash}`, { method: 'DELETE' });
    renderKeys(await api('/keys'));
  });
}

(async () => {
  themeToggle();
  cfg = await fetch('/api/config').then((r) => r.json());
  wire();
  // Venu de « Se connecter » dans l'app : on garde le nom du PC 30 min, le temps de la connexion
  // (Discord dans cet onglet, ou lien e-mail qui s'ouvre dans un autre).
  const pc = new URLSearchParams(location.search).get('connect');
  if (pc) { try { localStorage.setItem(CONNECT, JSON.stringify({ pc: pc.slice(0, 40), at: Date.now() })); } catch {} history.replaceState(null, '', location.pathname); }
  const fresh = fromHash();
  if (fresh) save(fresh);
  const s = await session();
  show(!!s);
  if (s) refresh().catch((e) => console.error(e));
  const pending = s && pendingConnect();
  if (pending) linkApp(pending);
})();

// Crée la clé de ce PC et la renvoie à l'app par ethone-clip://, comme « Ouvrir dans Medal ».
function pendingConnect() {
  try {
    const p = JSON.parse(localStorage.getItem(CONNECT));
    localStorage.removeItem(CONNECT);
    return p && Date.now() - p.at < 30 * 60 * 1000 ? p.pc : null;
  } catch { return null; }
}

async function linkApp(label) {
  let key;
  try { ({ key } = await api('/keys', { method: 'POST', body: JSON.stringify({ label }) })); } catch (e) { alert(e.message); return; }
  const link = `ethone-clip://link?key=${encodeURIComponent(key)}&server=${encodeURIComponent(location.origin)}`;
  $('new-key-value').textContent = key;
  $('open-in-app').href = link;
  $('new-key-box').hidden = false;
  $('new-key-box').scrollIntoView({ block: 'center' });
  location.href = link;
  renderKeys(await api('/keys'));
}
