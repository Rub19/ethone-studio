// Ethone Clip site: replay window demo, games, auto-clip feed. Same motion language as studio.ethone.dev.
import { reveals, counters, navMaterial, cookieNotice, themeToggle, reduceMotion } from '/shared.js';

const GAMES = [
  { name: 'Valorant', g: '255 70 85', how: 'Écran', api: false, what: 'Kills, multikills, ace, clutch, spike désamorcée.' },
  { name: 'League of Legends', g: '200 170 110', how: 'API officielle', api: true, what: 'Kills, multikills, pentakill, ace, dragon, baron, victoire.' },
  { name: 'Fortnite', g: '160 110 255', how: 'Écran', api: false, what: 'Éliminations, éliminations en chaîne, top 1.' },
  { name: 'Counter-Strike 2', g: '255 160 40', how: 'API officielle', api: true, what: 'Kills, headshots, ace, clutch, round gagné.' },
  { name: 'Rocket League', g: '40 150 255', how: 'API officielle', api: true, what: 'Buts, arrêts, démolitions, victoire.' },
  { name: 'Dota 2', g: '230 60 40', how: 'API officielle', api: true, what: 'Kills, multikills, Roshan, victoire.' },
  { name: 'Apex Legends', g: '220 50 50', how: 'Écran', api: false, what: 'Éliminations, knocks, champion.' },
  { name: 'Et tous les autres', g: '200 255 61', how: 'Raccourci', api: false, what: 'Le raccourci et le marqueur marchent dans n\'importe quel jeu.', more: true },
];

const EVENTS = [
  ['Valorant', [['Kill', 'Vandal · headshot'], ['Double kill', '+4 s'], ['Ace', 'Clip 30 s']]],
  ['League of Legends', [['Kill', 'Jinx'], ['Triple kill', '+6 s'], ['Pentakill', 'Clip 45 s']]],
  ['Fortnite', [['Élimination', '142 m'], ['Élimination', '+3 s'], ['Top 1', 'Clip 40 s']]],
  ['Counter-Strike 2', [['Headshot', 'AK-47'], ['Kill', '+2 s'], ['Clutch 1v3', 'Clip 35 s']]],
];

const OPTIONS = [
  ['AVANT', 'Durée gardée avant l\'action, 5 à 120 s'],
  ['APRÈS', 'Durée gardée après, 0 à 30 s'],
  ['HEVC', 'H.264, HEVC ou AV1'],
  ['144', '30, 60, 120 ou 144 images par seconde'],
  ['1440P', 'De 720p à 4K, ou la taille native'],
  ['AUDIO', 'Jeu et micro sur deux pistes séparées'],
  ['FUSION', 'Les actions proches deviennent un seul clip'],
  ['SON', 'Un bip discret quand un clip est enregistré'],
  ['TOAST', 'Notification en jeu, ou aucune'],
  ['NOMS', 'Jeu, date, événement : tu choisis le format'],
  ['DISQUE', 'Taille maximale du dossier, les plus vieux partent'],
  ['CLOUD', 'Envoi automatique, manuel ou jamais'],
];

function buildGames() {
  const ul = document.getElementById('games');
  for (const g of GAMES) {
    const li = document.createElement('li');
    li.className = 'game reveal card' + (g.more ? ' more' : '');
    li.style.setProperty('--g', g.g);
    li.innerHTML = `<span class="how${g.api ? ' api' : ''}">${g.how}</span><h3>${g.name}</h3><p>${g.what}</p>`;
    ul.append(li);
  }
}

function buildOptions() {
  const ul = document.getElementById('options');
  for (const [k, v] of OPTIONS) {
    const li = document.createElement('li');
    li.innerHTML = `<b>${k}</b><span>${v}</span>`;
    ul.append(li);
  }
}

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

// The replay window: the buffer scrolls, events land as marks, a clip range closes around them.
function replayDemo() {
  const root = document.querySelector('.replay');
  const game = document.getElementById('rp-game');
  const feed = document.getElementById('rp-feed');
  const tl = document.getElementById('rp-timeline');
  const toast = document.getElementById('rp-toast');
  const title = document.getElementById('rp-toast-title');
  const sub = document.getElementById('rp-toast-sub');
  let visible = false;
  new IntersectionObserver(([e]) => { visible = e.isIntersecting; }).observe(root);

  const SPEED = 2.2; // % of the timeline per second
  let marks = [];
  let last = performance.now();
  const frame = (t) => {
    const dt = Math.min((t - last) / 1000, 0.1);
    last = t;
    for (const m of marks) {
      m.x -= SPEED * dt;
      m.el.style.left = `${m.x}%`;
      if (m.w !== undefined) m.el.style.width = `${m.w}%`;
    }
    marks = marks.filter((m) => (m.x + (m.w || 0) > -5) || (m.el.remove(), false));
    requestAnimationFrame(frame);
  };
  if (!reduceMotion) requestAnimationFrame(frame);

  const mark = (cls) => {
    const el = document.createElement('div');
    el.className = cls;
    tl.append(el);
    const m = { el, x: 99 };
    el.style.left = '99%';
    marks.push(m);
    return m;
  };

  if (reduceMotion) {
    game.textContent = EVENTS[0][0];
    feed.innerHTML = EVENTS[0][1].map(([e]) => `<span>${e}</span>`).join('');
    title.textContent = 'Clip enregistré';
    sub.textContent = `${EVENTS[0][1][2][0]} · ${EVENTS[0][1][2][1].replace('Clip ', '')}`;
    toast.classList.add('in');
    return;
  }

  (async () => {
    for (let k = 0; ; k = (k + 1) % EVENTS.length) {
      while (!visible) await wait(400);
      const [name, evs] = EVENTS[k];
      game.style.opacity = 0;
      await wait(300);
      game.textContent = name;
      game.style.opacity = 1;
      feed.innerHTML = '';
      await wait(1400);
      const first = [];
      for (const [e] of evs) {
        const s = document.createElement('span');
        s.textContent = e;
        feed.prepend(s);
        first.push(mark('mark'));
        await wait(1100 + Math.random() * 500);
      }
      const from = first[0].x - 8;
      const range = mark('clip-range');
      range.x = from;
      range.w = 99 - from;
      const end = evs[evs.length - 1];
      title.textContent = 'Clip enregistré';
      sub.textContent = `${end[0]} · ${end[1].replace('Clip ', '')}`;
      toast.classList.add('in');
      await wait(2600);
      toast.classList.remove('in');
      await wait(1200);
    }
  })();
}

function eventsDemo() {
  const ul = document.getElementById('events');
  let visible = false;
  new IntersectionObserver(([e]) => { visible = e.isIntersecting; }).observe(ul);
  const show = (name, evs, n) => {
    ul.innerHTML = '';
    evs.slice(0, n).forEach(([e, d], i) => {
      const li = document.createElement('li');
      li.innerHTML = `<b></b><span>${e}</span><small>${i === evs.length - 1 ? d : name}</small>`;
      if (i === evs.length - 1) li.classList.add('on');
      ul.append(li);
      requestAnimationFrame(() => li.classList.add('in'));
    });
  };
  if (reduceMotion) return show(EVENTS[1][0], EVENTS[1][1], 3);
  (async () => {
    for (let k = 1; ; k = (k + 1) % EVENTS.length) {
      while (!visible) await wait(400);
      const [name, evs] = EVENTS[k];
      for (let n = 1; n <= evs.length; n++) {
        show(name, evs, n);
        await wait(n === evs.length ? 2600 : 900);
      }
      ul.innerHTML = '';
      await wait(400);
    }
  })();
}

themeToggle();
buildGames();
buildOptions();
cookieNotice();
reveals();
counters();
navMaterial();
replayDemo();
eventsDemo();
