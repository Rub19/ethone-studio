// Shared with studio.ethone.dev: reveals, counters, nav material, cookie notice, theme switch.
export const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)').matches;

export function reveals() {
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      e.target.classList.add('in');
      io.unobserve(e.target);
    }
  }, { rootMargin: '0px 0px -8% 0px', threshold: 0.08 });
  document.querySelectorAll('.reveal').forEach((el, i) => {
    el.style.transitionDelay = el.classList.contains('card') ? `${(i % 4) * 60}ms` : '0ms';
    io.observe(el);
  });
}

export function counters() {
  const fmt = (n) => n.toLocaleString('fr-FR');
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      io.unobserve(e.target);
      const el = e.target;
      const end = Number(el.dataset.count);
      const suffix = (el.dataset.plus !== undefined ? '+' : '') + (el.dataset.suffix || '');
      if (reduceMotion || end === 0) {
        el.textContent = fmt(end) + suffix;
        continue;
      }
      const t0 = performance.now();
      const dur = 1400;
      const tick = (t) => {
        const p = Math.min((t - t0) / dur, 1);
        const eased = 1 - (1 - p) ** 4;
        el.textContent = fmt(Math.round(end * eased)) + (p === 1 ? suffix : '');
        if (p < 1) requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    }
  }, { threshold: 0.6 });
  document.querySelectorAll('[data-count]').forEach((el) => io.observe(el));
}

export function navMaterial() {
  const nav = document.getElementById('nav');
  const onScroll = () => nav.classList.toggle('scrolled', scrollY > 8);
  addEventListener('scroll', onScroll, { passive: true });
  onScroll();
}

export function cookieNotice() {
  const KEY = 'ethone-notice-v1';
  const bar = document.getElementById('consent');
  const dialog = document.getElementById('cookie-prefs');
  const seen = () => { try { return localStorage.getItem(KEY) === '1'; } catch { return false; } };
  const remember = () => { try { localStorage.setItem(KEY, '1'); } catch { /* private mode: the notice just shows again next time */ } };
  const hide = () => {
    remember();
    bar.classList.remove('in');
    setTimeout(() => { bar.hidden = true; }, reduceMotion ? 0 : 300);
  };
  if (!seen()) {
    bar.hidden = false;
    requestAnimationFrame(() => requestAnimationFrame(() => bar.classList.add('in')));
  }
  document.getElementById('consent-ok').addEventListener('click', hide);
  const open = () => dialog.showModal();
  document.getElementById('consent-more').addEventListener('click', open);
  document.getElementById('cookie-open').addEventListener('click', open);
  dialog.addEventListener('close', () => { if (dialog.returnValue === 'ok' && !bar.hidden) hide(); });
  dialog.addEventListener('click', (e) => { if (e.target === dialog) dialog.close(); });
}

/* ---------- Theme: follows the system until the visitor picks one ---------- */

export function themeToggle() {
  const KEY = 'ethone-theme';
  const btn = document.getElementById('theme-toggle');
  const meta = document.querySelector('meta[name="theme-color"]');
  const systemLight = matchMedia('(prefers-color-scheme: light)');
  const ICONS = {
    auto: '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="8"/><path class="half" d="M12 4a8 8 0 0 1 0 16z"/></svg>',
    dark: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"/></svg>',
    light: '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/></svg>',
  };
  const NAMES = { auto: 'automatique', dark: 'sombre', light: 'clair' };
  const read = () => { try { return localStorage.getItem(KEY) || 'auto'; } catch { return 'auto'; } };
  const apply = (mode) => {
    if (mode === 'auto') delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = mode;
    const light = mode === 'light' || (mode === 'auto' && systemLight.matches);
    meta.content = light ? '#f3f0ea' : '#0e0e0e';
    btn.innerHTML = ICONS[mode];
    const label = `Thème : ${NAMES[mode]}`;
    btn.setAttribute('aria-label', label);
    btn.title = label;
  };
  let mode = read();
  apply(mode);
  btn.addEventListener('click', () => {
    mode = { auto: 'dark', dark: 'light', light: 'auto' }[mode];
    try { mode === 'auto' ? localStorage.removeItem(KEY) : localStorage.setItem(KEY, mode); } catch { /* not saved in private mode */ }
    apply(mode);
  });
  systemLight.addEventListener('change', () => { if (mode === 'auto') apply('auto'); });
}
