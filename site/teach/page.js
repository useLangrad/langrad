"use strict";
const $ = (id) => document.getElementById(id);

// The model works beside the page. It does one job after the other, and each
// job ends with "ready", "done" or an error.
const worker = new Worker("worker.js");
const jobs = [];
const tell = (message, heard) => new Promise((good, bad) => {
  jobs.push({ good, bad, heard });
  worker.postMessage(message);
});
worker.onmessage = ({ data: m }) => {
  const job = jobs[0];
  if (!job) return;
  if (m.error) jobs.shift().bad(new Error(m.error));
  else if (m.ready || m.done) jobs.shift().good();
  else job.heard?.(m);
};
worker.onerror = () => { for (const j of jobs.splice(0)) j.bad(new Error("This browser cannot run the AI. A newer Chrome, Edge, Firefox or Safari can.")); };

// Loaded once, for the game and for the lessons. After a failure it is tried again.
let loading;
const load = () => loading ??= tell({ start: true }, (m) => dispatchEvent(new CustomEvent("load-ai", { detail: m })))
  .catch((e) => { loading = undefined; throw e; });

// Lessons in the visitor's own words
const lessons = new Map();
let busy = false;
let question = "";
let losses = [];

const state = (text, wrong) => { $("state").textContent = text; $("state").classList.toggle("wrong", !!wrong); };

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

async function work(what) {
  if (busy) return;
  busy = true;
  for (const b of document.querySelectorAll("#ask button, #teach button, #forget")) b.disabled = true;
  try {
    const percent = ({ detail: m }) => { if (m.percent !== undefined) state(`${m.kept ? "Opening" : "Loading"} the AI, ${m.percent}% of ${Math.round(m.bytes / 1e6)} MB`); };
    addEventListener("load-ai", percent);
    await load().finally(() => removeEventListener("load-ai", percent));
    await what();
    state("");
  } catch (e) {
    state(e.message, true);
    $("learning").hidden = true;
  }
  busy = false;
  for (const b of document.querySelectorAll("#ask button, #teach button, #forget")) b.disabled = false;
}

function answer(into) {
  into.textContent = "";
  return tell({ ask: question }, (m) => { if (m.piece) into.textContent += m.piece; });
}

$("ask").onsubmit = (e) => {
  e.preventDefault();
  if (busy || !$("question").value.trim()) return;
  question = $("question").value.trim();
  $("result").hidden = true;
  work(async () => {
    $("answers").hidden = false;
    state("Answering");
    await answer($("now"));
    $("right").focus({ preventScroll: true });
  });
};

$("teach").onsubmit = (e) => {
  e.preventDefault();
  const right = $("right").value.trim();
  if (busy || !right) return $("right").focus();
  work(async () => {
    $("before").textContent = $("now").textContent;
    $("answers").hidden = true;
    $("learning").hidden = false;
    losses = [];
    draw();
    state("Learning");
    let end;
    await tell({ teach: { question, answer: right } }, (m) => {
      if (m.study?.ready) {
        $("step").textContent = `Reading ordinary conversations, ${m.study.ready} of ${m.study.of}`;
        $("bar").value = m.study.ready / m.study.of;
      }
      if (m.study?.update) {
        losses.push(m.study.loss);
        $("step").textContent = `Update ${m.study.update}`;
        $("bar").removeAttribute("value");
        draw();
      }
      if (m.taught) end = m.taught;
    });
    $("facts").textContent = end.stopped
      ? "You stopped it, so it may know only part of your answer."
      : `${end.known ? "Learned" : "Not fully learned"} after ${end.updates} updates in ${end.seconds.toFixed(0)} seconds, on this device.`;
    lessons.delete(question);
    lessons.set(question, right);
    show();
    $("learning").hidden = true;
    $("result").hidden = false;
    $("right").value = "";
    state("Answering again");
    await answer($("after"));
  });
};

$("stop").onclick = () => worker.postMessage({ stop: true });
$("forget").onclick = () => work(async () => {
  await tell({ forget: true });
  lessons.clear();
  show();
  for (const id of ["answers", "result"]) $(id).hidden = true;
});
