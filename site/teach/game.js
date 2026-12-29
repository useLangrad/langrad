"use strict";
// The game: sort messages for 30 seconds, the model learns from it, and takes
// the same test before and after.
const SECONDS = 30;
const LEAST = 6;
const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
let game = "urgent";
let given = []; // the visitor's answers, in the order of the cards
let shared = false; // the answers came from a link
let ends = 0;
let clock = 0;
let result;

const stage = (id) => { for (const s of document.querySelectorAll(".stage")) s.hidden = s.id !== id; };
const percent = (part) => { $("done").style.transform = `scaleX(${part})`; };

// The lines behind the game: the more wrong the model is, the wilder they are.
const lines = (() => {
  const canvas = $("ribs"), c = canvas.getContext("2d");
  let wild = 0.45, goal = 0.45, seen = true;
  function draw(now) {
    const w = canvas.width, h = canvas.height, t = now / 1000, step = Math.max(12, w / 90);
    wild += (goal - wild) * 0.06;
    c.clearRect(0, 0, w, h);
    for (let x = step / 2, i = 0; x < w; x += step, i += 1) {
      const light = 0.05 + 0.17 * (0.5 + 0.5 * Math.sin(i * 0.13 + t * 0.35)) ** 2;
      c.strokeStyle = `rgb(255 255 255 / ${light})`;
      c.lineWidth = step * 0.34;
      c.beginPath();
      for (let y = -10; y <= h + 24; y += 24) {
        const bend = Math.sin(y * 0.006 + i * 0.21 + t * 0.7) * 1.6 + Math.sin(y * 0.021 - i * 0.37 + t * 1.3) * 0.8;
        c.lineTo(x + bend * wild * step * 1.7, y);
      }
      c.stroke();
    }
    if (!still && seen) requestAnimationFrame(draw);
  }
  const fit = () => { canvas.width = canvas.clientWidth; canvas.height = canvas.clientHeight; if (still) { wild = goal; draw(0); } };
  new ResizeObserver(fit).observe(canvas);
  if (!still) new IntersectionObserver(([e]) => { const was = seen; seen = e.isIntersecting; if (seen && !was) requestAnimationFrame(draw); }).observe(canvas);
  fit();
  if (!still) requestAnimationFrame(draw);
  return (n) => { goal = n; if (still) { wild = n; draw(0); } };
})();

function choose(id) {
  game = id;
  const g = GAMES[id];
  for (const b of $("choose").children) b.setAttribute("aria-pressed", b.dataset.id === id);
  $("no").querySelector("span").textContent = g.no;
  $("yes").querySelector("span").textContent = g.yes;
  $("mine").placeholder = g.eg;
}
for (const [id, g] of Object.entries(GAMES)) {
  const b = document.createElement("button");
  b.dataset.id = id;
  b.textContent = g.name;
  if (g.hard) b.append(Object.assign(document.createElement("small"), { textContent: "hard" }));
  b.onclick = () => { if (shared) own(); choose(id); };
  $("choose").append(b);
}

function card() {
  const box = $("message"), text = GAMES[game].cards[given.length][0];
  box.classList.toggle("code", game === "bug");
  box.textContent = game === "bug" ? text.replace(": ", ":\n") : text;
  box.classList.remove("in");
  void box.offsetWidth; // so that the movement starts again
  box.classList.add("in");
  $("taught").textContent = given.length;
  $("enough").hidden = !ready();
}
// Something to learn from needs both answers
const ready = () => given.length >= LEAST && given.includes(0) && given.includes(1);

function begin(first) {
  given = [];
  ends = 0;
  clearInterval(clock);
  $("wrong").hidden = true;
  $("clock").textContent = `${GAMES[game].hint} ${SECONDS} seconds, from your first answer`;
  $("time").style.transform = "";
  lines(0.45);
  stage("play");
  load().catch(() => {}); // while the visitor plays; learning tries again and says what is wrong
  card();
  if (first !== undefined) reply(first);
  $("message").focus({ preventScroll: true });
}

function reply(yes) {
  if ($("play").hidden || given.length >= GAMES[game].cards.length) return;
  if (!ends) {
    ends = performance.now() + SECONDS * 1000;
    clock = setInterval(tick, 100);
  }
  given.push(yes);
  const b = $(yes ? "yes" : "no");
  b.classList.add("hit");
  setTimeout(() => b.classList.remove("hit"), 130);
  if (given.length === GAMES[game].cards.length) return learn();
  card();
}

function tick() {
  const left = Math.max(0, ends - performance.now());
  $("time").style.transform = `scaleX(${left / SECONDS / 1000})`;
  if (left) { $("clock").textContent = `${Math.ceil(left / 1000)} seconds left`; return; }
  if (ready()) return learn();
  clearInterval(clock);
  $("clock").textContent = given.length < LEAST ? `Time is up, but it needs ${LEAST} answers. Go on.` : "It needs both kinds of answers. Go on.";
  clock = setInterval(() => { if (ready()) learn(); }, 100);
}

function phase(small, large) { $("phase").textContent = small; $("doing").textContent = large; }

async function learn() {
  clearInterval(clock);
  const g = GAMES[game], id = game, answers = [...given];
  stage("learn");
  percent(0);
  lines(1);
  $("live").replaceChildren();
  phase("Getting ready", "Loading the AI");
  const loaded = ({ detail: m }) => { if (m.percent !== undefined) { percent(m.percent / 100); $("phase").textContent = `${m.percent}% of ${Math.round(m.bytes / 1e6)} MB`; } };
  addEventListener("load-ai", loaded);
  const marks = { before: [], after: [] };
  let first = 0, seconds = 0;
  try {
    await load();
    const squares = () => $("live").replaceChildren(...g.test.map(() => document.createElement("i")));
    squares();
    phase("The test, before it learned", "First, what does it know?");
    percent(0);
    await tell({ sort: { taught: answers.map((yes, i) => ({ message: g.cards[i][0], yes: !!yes })), test: g.test.map((t) => t[0]) } }, (m) => {
      if (m.judged) {
        const { when, i, yes } = m.judged, right = (yes > 0.5) === !!g.test[i][1];
        if (when === "after" && !i) { squares(); phase("The same test, after it learned", "Now it has to prove it."); lines(0.05); }
        marks[when].push({ yes, right });
        $("live").children[i].className = right ? "ok" : "no";
        percent((i + 1) / g.test.length);
      }
      if (m.practised) {
        const p = m.practised;
        if (p.unread !== undefined) {
          phase(`Message ${answers.length - p.unread} of ${answers.length}`, `Reading your ${answers.length} answers`);
          percent((answers.length - p.unread) / answers.length);
        } else {
          first ||= p.loss;
          phase(`Round ${p.round} of ${p.of}`, `Learning from your ${answers.length} answers`);
          percent(p.round / p.of);
          lines(0.05 + 0.95 * Math.min(1, p.loss / first));
        }
      }
      if (m.sorted) seconds = m.sorted.seconds;
    });
    finish(id, answers, marks, seconds);
  } catch (e) {
    $("wrong").textContent = e.message;
    $("wrong").hidden = false;
    stage("intro");
  } finally {
    removeEventListener("load-ai", loaded);
  }
}

function finish(id, answers, marks, seconds) {
  const g = GAMES[id], of = (list) => list.filter((m) => m.right).length;
  const was = of(marks.before), now = of(marks.after);
  const link = new URL(`#${id}-${answers.join("")}`, location.href.split(/[?#]/)[0]).href;
  result = { id, was, now, link, n: answers.length };
  $("was").textContent = was;
  $("now10").textContent = now;
  $("big").setAttribute("aria-label", `${was} right before, ${now} right after, of 10`);
  const took = `${answers.length} answers, trained in ${Math.max(1, Math.round(seconds))} second${Math.round(seconds) > 1 ? "s" : ""} on this device.`;
  const word = now === 10 ? "A perfect test." : now > was + 2 ? "It learned that from you." : now > was ? "A little better." : now === was ? "No better yet. Give it more answers, or answer more carefully." : "It got worse. That happens too. Try again with other answers.";
  $("verdict").textContent = `${shared ? "Your friend taught it this. " : ""}${word} ${took}`;
  $("again").textContent = shared ? "Beat it" : "Play again";
  $("post").href = "https://x.com/intent/post?text=" + encodeURIComponent(`I taught a tiny AI in my browser: "${g.name}" went from ${was} to ${now} of 10 with ${answers.length} answers. Beat me:`) + "&url=" + encodeURIComponent(link);
  $("says").textContent = "";
  $("mine").value = "";
  $("table").tBodies[0].replaceChildren(...g.test.map(([message], i) => {
    const row = document.createElement("tr");
    row.append(Object.assign(document.createElement("td"), { textContent: message }));
    for (const when of ["before", "after"]) {
      const m = marks[when][i], cell = document.createElement("td");
      cell.textContent = m.yes > 0.5 ? g.yes : g.no;
      if (!m.right) { cell.className = "no"; cell.append(Object.assign(document.createElement("span"), { className: "sr", textContent: " (wrong)" })); }
      row.append(cell);
    }
    return row;
  }));
  stage("score");
}

// A link holds the game and the answers: #urgent-0110...
function read() {
  const [, id, bits] = /^#([a-z]+)-([01]+)$/.exec(location.hash) ?? [];
  if (!Object.hasOwn(GAMES, id ?? "") || bits.length > GAMES[id].cards.length) return false;
  given = [...bits].map(Number);
  if (!ready()) return false;
  shared = true;
  choose(id);
  $("hello").textContent = `${GAMES[id].name}, ${bits.length} answers`;
  $("title").replaceChildren("A friend taught this AI. ", Object.assign(document.createElement("span"), { textContent: "Can you do better?" }));
  $("lead").textContent = "The link holds their answers. The AI is trained again from them on your device, so you see their real score. Then it is your turn.";
  $("start").textContent = "See their score";
  return true;
}
const words = { hello: $("hello").textContent, lead: $("lead").textContent, title: [...$("title").childNodes] };
function own() {
  shared = false;
  given = [];
  history.replaceState(null, "", location.pathname);
  $("hello").textContent = words.hello;
  $("lead").textContent = words.lead;
  $("title").replaceChildren(...words.title);
  $("start").textContent = "Start";
}

$("start").onclick = () => (shared ? learn() : begin());
$("again").onclick = () => { if (shared) own(); begin(); };
$("no").onclick = () => reply(0);
$("yes").onclick = () => reply(1);
$("enough").onclick = learn;
addEventListener("keydown", (e) => {
  if ($("play").hidden || e.repeat || e.ctrlKey || e.metaKey || e.altKey || /INPUT|TEXTAREA/.test(e.target.tagName)) return;
  if (e.key === "ArrowLeft") { e.preventDefault(); reply(0); }
  if (e.key === "ArrowRight") { e.preventDefault(); reply(1); }
});

$("try").onsubmit = async (e) => {
  e.preventDefault();
  const message = $("mine").value.trim(), g = GAMES[result.id];
  if (!message) return $("mine").focus();
  try {
    await tell({ judge: message }, (m) => {
      if (m.own === undefined) return;
      const sure = Math.round(100 * Math.max(m.own, 1 - m.own));
      $("says").textContent = `${m.own > 0.5 ? g.yes : g.no}, ${Math.min(99, sure)}% sure`;
    });
  } catch (x) { $("says").textContent = x.message; }
};

$("copy").onclick = async () => {
  try {
    await navigator.clipboard.writeText(result.link);
    $("copy").textContent = "Copied";
    setTimeout(() => { $("copy").textContent = "Copy your link"; }, 1600);
  } catch { prompt("Your link", result.link); }
};

$("save").onclick = async () => {
  await document.fonts.ready;
  const canvas = Object.assign(document.createElement("canvas"), { width: 1200, height: 675 }), c = canvas.getContext("2d");
  c.fillStyle = "#000";
  c.fillRect(0, 0, 1200, 675);
  for (let x = 8, i = 0; x < 1200; x += 15, i += 1) {
    c.strokeStyle = `rgb(255 255 255 / ${0.05 + 0.15 * (0.5 + 0.5 * Math.sin(i * 0.15)) ** 2})`;
    c.lineWidth = 5;
    c.beginPath();
    // Wild on the left, calm on the right: before and after
    for (let y = 0; y <= 690; y += 15) c.lineTo(x + Math.sin(y * 0.018 + i * 0.3) * 26 * Math.max(0, 1 - x / 900), y);
    c.stroke();
  }
  const put = (text, size, x, y, color = "#fff", face = "Geist") => { c.font = `500 ${size}px "${face}", system-ui, sans-serif`; c.fillStyle = color; c.fillText(text, x, y); return x + c.measureText(text).width; };
  put("I TAUGHT AN AI IN MY BROWSER", 24, 70, 100, "#c4c4c1", "Geist Mono");
  let x = put(`${result.was}`, 290, 60, 420, "#8b8b88");
  x = put("→", 120, x + 24, 390, "#8b8b88");
  x = put(`${result.now}`, 290, x + 24, 420);
  put("of 10", 44, x + 20, 420, "#c4c4c1");
  put(`${GAMES[result.id].name}, with ${result.n} answers`, 44, 70, 525);
  put("langrad.com/teach", 30, 70, 600, "#c4c4c1");
  canvas.toBlob((blob) => {
    const a = Object.assign(document.createElement("a"), { href: URL.createObjectURL(blob), download: "my-ai.png" });
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 5000);
  });
};

choose(game);
if (!read()) {
  // From the home page, where the first message was already answered
  const first = /[?&]first=([01])\b/.exec(location.search);
  if (first) { history.replaceState(null, "", location.pathname); begin(Number(first[1])); }
}
addEventListener("hashchange", () => { if (/^#[a-z]+-[01]+$/.test(location.hash) && read()) stage("intro"); });
