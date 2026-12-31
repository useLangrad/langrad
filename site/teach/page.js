const $ = (id) => document.getElementById(id);
const worker = new Worker("worker.js");
const lessons = new Map();
let busy = false;
let question = "";
let into; // where the answer that is being written goes
let losses = [];
// Where lessons are learned: the graphics card if the browser gives one to pages.
let where = "on one core of this device";
// A time as people say it: 0.4 seconds, 1 second, 12 seconds.
const took = (s) => { const n = s < 9.95 ? Math.max(0.1, Math.round(s * 10) / 10) : Math.round(s); return `${n} second${n === 1 ? "" : "s"}`; };
const STAYS = "They stay in this browser, on this device, until you press Forget everything.";
let found = []; // lessons read from a file
let after; // what to do once the engine is free
// Questions that have nothing to do with a lesson, and are not among the
// conversations it practises. After a lesson the model answers them again.
const OTHERS = ["What is the capital of France?", "What is the largest planet in the solar system?", "How many legs does a spider have?", "At what temperature does water boil?",
  "What is the largest ocean?", "What is the fastest land animal?", "How many continents are there?", "What is the tallest animal?"];
let untaught = []; // what the open model says to them without any lesson
let last; // how the last lesson went
let picture; // the picture of the last lesson, as a file

const state = (text, wrong) => { $("state").textContent = text; $("state").classList.toggle("wrong", !!wrong); };
const working = (on) => {
  busy = on;
  for (const b of document.querySelectorAll("form button, #known button, #learn, input[type=file]")) b.disabled = on;
};
const send = (m, then) => { working(true); after = then; worker.postMessage(m); };

function draw() {
  const top = Math.max(...losses, 0.1);
  const most = Math.max(losses.length - 1, 10);
  $("curve").firstElementChild.setAttribute("points", losses.map((l, i) => `${600 * i / most},${116 - 110 * l / top}`).join(" "));
}

function show() {
  $("known").hidden = !lessons.size;
  $("lessons").replaceChildren(...[...lessons].map(([q, a]) => {
    const li = document.createElement("li");
    li.textContent = `${q} → ${a}`;
    return li;
  }));
}

worker.onerror = () => state("This browser cannot run the model", true);
worker.onmessage = ({ data: m }) => {
  if (m.percent !== undefined) state(`${m.kept ? "Opening" : "Loading"} the model: ${m.percent}% of ${Math.round(m.bytes / 1e6)} MB`);
  if (m.ready) {
    for (const l of m.lessons) lessons.set(l.question, l.answer);
    if (lessons.size) $("stays").textContent = STAYS;
    show();
    where = m.card ? `on the graphics card of this device${m.name ? ` (${m.name})` : ""}` : "on one core of this device";
    state(m.card ? `Ready, ${where}` : "Ready, on this device");
    $("begin").hidden = true;
    $("work").hidden = false;
    working(false);
    $("question").focus();
  }
  if (m.piece) into.textContent += m.piece;
  if (m.study?.ready) {
    $("step").textContent = `Reading ordinary conversations, ${m.study.ready} of ${m.study.of}`;
    $("bar").value = m.study.ready / m.study.of;
  }
  if (m.study?.read) {
    $("step").textContent = `Reading your lessons, ${m.study.read} of ${m.study.of}`;
    $("bar").value = m.study.read / m.study.of;
  }
  if (m.found) {
    const { lessons: all, left_out: out, more } = m.found;
    found = all;
    const left = out.incomplete + out.too_long + out.not_offered + more;
    $("found").hidden = $("learn").hidden = false;
    $("found").textContent = `${all.length} lessons found${left ? `, ${left} left out: too long, incomplete, or over 100` : ""}. The first: ${all[0].question} → ${all[0].answer}`;
  }
  if (m.file) save("langrad-taught.gguf", m.file);
  if (m.study?.update) {
    losses.push(m.study.loss);
    $("step").textContent = `Update ${m.study.update}`;
    $("bar").removeAttribute("value");
    draw();
  }
  if (m.taught) {
    const t = last = m.taught;
    $("learning").hidden = true;
    $("stays").textContent = t.kept ? STAYS : "This browser does not let the page keep them, so they last until you close it.";
    $("facts").textContent = t.stopped
      ? "You stopped it, so it may know only part of your answer."
      : `${t.known ? "Learned" : "Not fully learned"} after ${t.updates} updates in ${took(t.seconds)}, ${t.card ? where : "on one core of this device"}.`;
  }
  if (m.done) {
    state(where.startsWith("on the graphics card") ? `Ready, ${where}` : "Ready, on this device");
    working(false);
    const go = after;
    after = undefined;
    go?.();
  }
  if (m.error) {
    state(m.error, true);
    $("learning").hidden = $("proof").hidden = true;
    after = undefined;
    if ($("work").hidden) for (const b of document.querySelectorAll("#begin button, #begin input")) b.disabled = false;
    working(false);
  }
};

const begin = (from) => {
  for (const b of document.querySelectorAll("#begin button, #begin input")) b.disabled = true;
  state("Loading the model");
  worker.postMessage({ start: from });
};
$("start").onclick = () => begin({ ours: true });
$("hub").onsubmit = (e) => { e.preventDefault(); if ($("repo").value.trim()) begin({ hub: $("repo").value }); };
$("files").onchange = () => { if ($("files").files.length) begin({ files: [...$("files").files] }); };

function save(name, content) {
  const url = URL.createObjectURL(new Blob([content]));
  const a = Object.assign(document.createElement("a"), { href: url, download: name });
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
}
$("model").onclick = () => { if (!busy) { state("Making the file"); send({ export: true }); } };
$("pairs").onclick = () => save("lessons.jsonl", [...lessons].map(([question, answer]) => JSON.stringify({ question, answer }) + "\n").join(""));

$("file").onchange = async () => {
  const f = $("file").files[0];
  if (busy || !f) return;
  $("found").hidden = $("learn").hidden = true;
  if (f.size > 20e6) return state("This file is larger than 20 MB", true);
  state("Reading the file");
  send({ read: [f.name, await f.text()] });
};
$("learn").onclick = () => {
  if (busy || !found.length) return;
  const all = found;
  $("answers").hidden = $("result").hidden = $("learn").hidden = $("proof").hidden = true;
  $("learning").hidden = false;
  losses = [];
  draw();
  state("Learning");
  send({ teach: all }, () => {
    for (const l of all) { lessons.delete(l.question); lessons.set(l.question, l.answer); }
    show();
    $("found").textContent = `${$("facts").textContent} Now ask it one of them.`;
    $("question").value = all[0].question;
    $("question").focus();
  });
};

$("ask").onsubmit = (e) => {
  e.preventDefault();
  question = $("question").value.trim();
  if (busy || !question) return;
  $("answers").hidden = false;
  $("result").hidden = $("proof").hidden = true;
  into = $("now");
  into.textContent = "";
  state("Answering");
  send({ ask: question }, () => $("right").focus());
};

$("teach").onsubmit = (e) => {
  e.preventDefault();
  const right = $("right").value.trim();
  if (busy || !right) return $("right").focus();
  $("before").textContent = $("now").textContent;
  $("answers").hidden = true;
  $("learning").hidden = false;
  $("result").hidden = $("proof").hidden = true;
  losses = [];
  draw();
  state("Learning");
  send({ teach: [{ question, answer: right }] }, () => {
    lessons.delete(question);
    lessons.set(question, right);
    show();
    $("result").hidden = false;
    $("right").value = "";
    into = $("after");
    into.textContent = "";
    state("Answering again");
    send({ ask: question }, () => prove(question));
  });
};

// One answer of the model, with its lessons or without them.
const said = (ask, bare) => new Promise((go) => {
  const p = into = document.createElement("p");
  send({ ask, untaught: bare }, () => go(p.textContent.trim()));
});

// Did the lesson cost anything? The taught model answers eight other
// questions, and each answer is compared with the untaught one, word for word.
async function prove(asked) {
  const t = last;
  if (!t || t.stopped) return;
  const squares = OTHERS.map((q) => Object.assign(document.createElement("i"), { title: q }));
  $("others").replaceChildren(...squares);
  for (const id of ["picture", "take", "yours"]) $(id).hidden = true;
  $("lost").textContent = "";
  $("proof").hidden = false;
  const lost = [];
  for (const [i, q] of OTHERS.entries()) {
    $("kept").textContent = `Asking ${OTHERS.length} other questions: ${i + 1}`;
    state("Asking other questions");
    untaught[i] ??= await said(q, true);
    const same = await said(q) === untaught[i];
    squares[i].className = same ? "kept" : "lost";
    if (!same) lost.push(q);
  }
  const kept = OTHERS.length - lost.length;
  $("kept").textContent = `${kept} of ${OTHERS.length} other answers stayed the same, word for word`;
  $("lost").textContent = lost.length ? `Changed: ${lost.join(" ")} A lesson can cost something; Forget everything takes it back.` : "The lesson changed nothing else that we asked.";
  if (t.known) await paint(asked, $("before").textContent, $("after").textContent, t.seconds, kept);
}

// The picture of a lesson, drawn here: 1200 x 675, twice as fine.
async function paint(asked, before, now, seconds, kept) {
  await document.fonts.load('500 54px Geist').catch(() => {});
  await document.fonts.load('500 15px "Geist Mono"').catch(() => {});
  const c = $("picture"), g = c.getContext("2d");
  g.setTransform(2, 0, 0, 2, 0, 0);
  g.fillStyle = "#000"; g.fillRect(0, 0, 1200, 675);
  g.textBaseline = "alphabetic";
  const clean = (s) => s.replace(/\s+/g, " ").trim();
  // Words in lines no wider than `wide`; the last line ends in … when there is more.
  const lines = (text, wide, most) => {
    const out = [""];
    for (const word of clean(text).split(" ")) {
      const next = out.at(-1) ? `${out.at(-1)} ${word}` : word;
      if (g.measureText(next).width <= wide) { out[out.length - 1] = next; continue; }
      if (out.length === most) { let l = out.at(-1); while (l && g.measureText(l + "…").width > wide) l = l.slice(0, -1); out[out.length - 1] = l + "…"; return out; }
      let w = word; while (w.length > 1 && g.measureText(w).width > wide) w = w.slice(0, -1);
      out.push(w);
    }
    return out;
  };
  const write = (text, x, y, wide, most, step) => { const all = lines(text, wide, most); all.forEach((l, i) => g.fillText(l, x, y + i * step)); return y + all.length * step; };
  const mono = (text, x, y, colour) => { g.font = '500 15px "Geist Mono", monospace'; g.fillStyle = colour; g.letterSpacing = "1px"; g.fillText(text.toUpperCase(), x, y); g.letterSpacing = "0px"; };
  mono("Taught in a web page, on my own device", 72, 84, "#858583");
  g.font = "500 54px Geist, sans-serif"; g.fillStyle = "#fff"; g.letterSpacing = "-2.4px";
  g.fillText(`I taught an AI this in ${took(seconds)}.`, 72, 150);
  g.letterSpacing = "0px";
  g.font = "400 26px Geist, sans-serif"; g.fillStyle = "#a6a6a4";
  write(asked, 72, 204, 1056, 1, 36);
  mono("Before", 72, 268, "#858583"); mono("After", 624, 268, "#858583");
  g.font = "400 26px Geist, sans-serif"; g.fillStyle = "#8a8a87";
  write(before || "(nothing)", 72, 308, 480, 4, 36);
  g.font = "500 26px Geist, sans-serif"; g.fillStyle = "#fff";
  write(now || "(nothing)", 624, 308, 504, 4, 36);
  OTHERS.forEach((_, i) => {
    g.fillStyle = i < kept ? "#fff" : "#242423";
    g.beginPath(); g.roundRect(72 + i * 46, 474, 38, 38, 8); g.fill();
  });
  g.font = "400 24px Geist, sans-serif"; g.fillStyle = "#a6a6a4";
  g.fillText(`It kept ${kept} of ${OTHERS.length} other answers, word for word.`, 72 + OTHERS.length * 46 + 18, 501);
  g.fillStyle = "rgb(255 255 255 / .14)"; g.fillRect(72, 566, 1056, 1);
  g.font = "600 24px Geist, sans-serif"; g.fillStyle = "#fff"; g.letterSpacing = "-.8px"; g.fillText("Langrad", 72, 612); g.letterSpacing = "0px";
  g.textAlign = "right"; mono("Teach one yourself · langrad.com/teach", 1128, 610, "#858583"); g.textAlign = "left";
  const blob = await new Promise((go) => c.toBlob(go, "image/png"));
  if (!blob) return;
  picture = new File([blob], "i-taught-an-ai.png", { type: "image/png" });
  $("share").hidden = !navigator.canShare?.({ files: [picture] });
  for (const id of ["picture", "take", "yours"]) $(id).hidden = false;
}
$("save").onclick = () => { if (picture) save(picture.name, picture); };
$("share").onclick = () => { if (picture) navigator.share({ files: [picture], text: "I taught an AI in my browser. Teach one yourself: https://langrad.com/teach/" }).catch(() => {}); };

$("stop").onclick = () => worker.postMessage({ stop: true });
$("forget").onclick = () => {
  if (busy) return;
  send({ forget: true }, () => {
    lessons.clear();
    show();
    for (const id of ["answers", "result", "proof"]) $(id).hidden = true;
  });
};
