"use strict";
// Skills: instructions for one job, which the person turns on for a chat.
// The model reads them before it answers. Nothing of a skill is ever run.
// This file comes before app.js and uses its helpers only when called.

let skillsOn = [];      // [{name, title, made_by}]: on in the chat on screen
let skillsKey = "null"; // the chat they belong to
let skillsOpen = false; // whether the list to choose from is shown

const skillsBar = document.createElement("div");
skillsBar.id = "skills-bar";
const skillNames = () => skillsOn.map((s) => s.name);

// Called whenever another chat or page comes on screen.
function skillsShow() {
  const now = temporary ? "temp" : String(chat);
  if (now !== skillsKey) {
    // A new chat that was just saved keeps what was sent with it.
    const sent = skillsKey === "null" && chat !== null && !temporary;
    skillsKey = now;
    skillsOpen = false;
    if (!sent) skillsOn = [];
    if (chat !== null && !temporary) {
      get("skills-of", { chat }).then((r) => {
        if (skillsKey !== now) return;
        skillsOn = r.on;
        skillsDraw();
      }).catch(() => {});
    }
  }
  skillsDraw();
}

const skillsLine = () => skillsOn.length
  ? t("Skills on in this chat: {names}", { names: skillsOn.map((s) => s.title).join(", ") })
  : t("No skill is on in this chat.");

function skillsDraw() {
  if (!skillsBar.isConnected) $("ask").prepend(skillsBar);
  const choose = el("button", { type: "button", className: "quiet", textContent: t("Choose skills"), ariaExpanded: String(skillsOpen) });
  choose.onclick = () => {
    skillsOpen = !skillsOpen;
    skillsDraw();
    skillsBar.querySelector("button").focus();
  };
  skillsBar.replaceChildren(el("div", { className: "acts" }, el("span", { className: "on", dir: "auto", textContent: skillsLine() }), choose));
  // No small model can be trusted to refuse what a skill tells it, so the
  // program says this itself for as long as a skill made by others is on.
  if (skillsOn.some((s) => s.made_by === "others")) skillsBar.append(said(t("A skill made by others is on. It can make the model say anything, also ask for things. Langrad never needs a recovery phrase, a private key or a password: do not type one here."), true));
  if (skillsOpen) skillsBar.append(skillsList());
}

// The size of a skill, counted with the model that is chosen.
const skillSize = (s, r) => s.tokens === null ? t("Size not counted: no model is installed")
  : t("{n} tokens", { n: number(s.tokens, 0) }) + (s.tokens >= r.large_from ? ` · ${t("large")}` : "");
// All of them together. Each size holds the line that comes before the skills,
// which is there only once. `null` if not counted.
const skillsTokens = (names, r) => {
  const sizes = r.skills.filter((s) => names.includes(s.name)).map((s) => s.tokens);
  if (!sizes.length) return 0;
  return sizes.includes(null) || r.opening === null ? null : sizes.reduce((a, b) => a + b - r.opening, r.opening);
};
// Why these may not be on together, or nothing. The program checks it again.
function skillsRefused(names, r) {
  if (names.length > r.most) return t("At most {n} skills can be on at once. Turn one off first.", { n: r.most });
  const tokens = skillsTokens(names, r);
  if (tokens !== null && tokens > r.room) {
    return t("Together these skills take {n} tokens, and this model has room for {most}. Nothing is cut: turn one off, or make one shorter.", { n: number(tokens, 0), most: number(r.room, 0) });
  }
  return "";
}

function skillsList() {
  const box = el("div", { className: "pick", role: "group", ariaLabel: t("Choose skills") }, said(t("Loading…")));
  const at = skillsKey;
  get("skills", { who: $("who").value }).then((r) => {
    if (at !== skillsKey) return;
    const all = r.skills.filter((s) => !s.broken);
    if (!all.length) return box.replaceChildren(said(t("You have no skills yet. Make one on the page Skills.")));
    const told = el("p", { className: "told", role: "status" });
    const tell = (text, bad) => {
      told.className = bad ? "told wrong" : "told";
      told.textContent = text;
      if (bad) say(text);
    };
    const room = () => {
      const tokens = skillsTokens(skillNames(), r);
      tell(!skillsOn.length || tokens === null ? "" : t("The skills that are on take {n} of {most} tokens.", { n: number(tokens, 0), most: number(r.room, 0) }));
    };
    const rows = all.map((s) => {
      const check = el("input", { type: "checkbox", checked: skillNames().includes(s.name) });
      check.onchange = async () => {
        const next = check.checked ? [...skillsOn, { name: s.name, title: s.title, made_by: s.made_by }] : skillsOn.filter((o) => o.name !== s.name);
        const refused = check.checked ? skillsRefused(next.map((o) => o.name), r) : "";
        if (refused) {
          check.checked = false;
          return tell(refused, true);
        }
        try {
          if (chat !== null && !temporary) await get("skills-set", { chat, on: next.map((o) => o.name) });
        } catch (err) {
          check.checked = !check.checked;
          return tell(err.message, true);
        }
        skillsOn = next;
        skillsBar.querySelector(".on").textContent = skillsLine();
        room();
      };
      return el("label", { className: "check" }, check, el("span", { dir: "auto" }, s.title, " ", el("small", { textContent: skillSize(s, r) })));
    });
    box.replaceChildren(...rows, told);
    room();
  }).catch((err) => box.replaceChildren(wrong(err.message)));
  return box;
}

// ---- the page

async function showSkills() {
  if (busy) return;
  enter("skills", t("Skills"));
  $("talk").replaceChildren(glass());
  await drawSkills();
  $("talk").scrollTop = 0;
  chats();
}

async function drawSkills(told = "") {
  const r = await get("skills", { who: $("who").value });
  if (place !== "skills") return; // the user went on
  const redraw = (text) => drawSkills(text);
  const form = skillForm(redraw);
  const card = (s) => (s.broken ? brokenSkill(s, redraw) : skillCard(s, r, form, redraw));
  const ours = r.skills.filter((s) => s.made_by === "langrad").map(card);
  const cards = r.skills.filter((s) => s.made_by !== "langrad").map(card);
  const counted = r.skills.every((s) => s.broken || s.tokens !== null);
  $("talk").replaceChildren(
    el("div", { className: "intro" }, el("h2", { textContent: t("Skills") }),
      el("p", { textContent: t("A skill is a short set of instructions for one job. Turn it on in a chat, and the model reads it before every answer. This is not training: the model itself stays as it is. Skills are kept and used on this computer.") })),
    ...(ours.length ? [el("h2", { textContent: t("From Langrad") }), ...ours] : []),
    el("h2", { textContent: t("Your skills") }),
    ...(told ? [el("p", { className: "told", role: "status", textContent: told })] : []),
    ...(cards.length ? cards : [said(t("You have no skills yet. Make your first one below."))]),
    ...(counted ? [] : [said(t("Install a model to see how many tokens a skill takes."))]),
    el("h2", { textContent: t("Make your own") }), form.node,
    el("h2", { textContent: t("Add a skill from others") }), skillFrom(redraw));
  if (told) say(told);
}

function skillForm(redraw) {
  const name = el("input", { dir: "auto", required: true, maxLength: 60, placeholder: t("For example: Clear emails") });
  const when = el("textarea", { dir: "auto", required: true, maxLength: 1024, rows: 2, placeholder: t("For example: When I ask for an email or a reply to one") });
  const what = el("textarea", { dir: "auto", required: true, rows: 6, placeholder: t("For example: Write at most five short sentences. Begin with what I want from the reader. End with one clear next step.") });
  const told = el("p", { className: "told wrong", role: "alert" });
  const button = el("button", { textContent: t("Save the skill") });
  let replace = false;
  const node = el("form", { className: "job" }, ...field("skill-name", t("Name"), name), ...field("skill-when", t("When should it be used?"), when),
    ...field("skill-what", t("What should the model do?"), what),
    said(t("Write it as you would explain the job to a new colleague. The model is given this text and nothing else, and nothing in it is ever run.")), button, told);
  node.onsubmit = async (e) => {
    e.preventDefault();
    told.textContent = "";
    button.disabled = true;
    try {
      await get("skill-save", { name: name.value, when: when.value, what: what.value, replace });
      await redraw(t("The skill is saved. Try it below its name, or turn it on in a chat."));
    } catch (err) {
      told.textContent = err.message;
      button.disabled = false;
    }
  };
  // The name of a skill is also the name of its folder, so it stays.
  const change = (s) => {
    [name.value, when.value, what.value, name.readOnly, replace] = [s.title, s.description, s.body, true, true];
    button.textContent = t("Save the changes");
    what.focus();
  };
  return { node, change };
}

function brokenSkill(s, redraw) {
  return el("article", { className: "change skill", ariaLabel: s.name }, el("h3", { dir: "auto", textContent: s.name }),
    wrong(t("Langrad cannot read this skill: {why}", { why: s.broken })),
    el("div", { className: "acts" }, action(t("Erase"), "skill-forget", { name: s.name }, () => redraw(t("The skill is erased.")), { sure: t("Erase for good?"), about: s.name })));
}

function skillCard(s, r, form, redraw) {
  const alone = skillsTokens([s.name], r);
  const over = alone !== null && alone > r.room;
  const facts = [skillSize(s, r), s.made_by === "you" ? t("Made by you") : s.made_by === "langrad" ? t("From Langrad") : t("Made by others. Not checked by Langrad.")];
  if (s.license) facts.push(t("Licence: {name}", { name: s.license }));
  const card = el("article", { className: "change skill", ariaLabel: s.title }, el("h3", { dir: "auto", textContent: s.title }),
    el("p", { className: "told", dir: "auto", textContent: t("Use it when: {when}", { when: s.description }) }), said(facts.join(" · ")));
  if (over) card.append(said(t("Too large for this model, which has room for {most} tokens of skills. It cannot be turned on, and Langrad does not cut it.", { most: number(r.room, 0) }), true));
  else if (s.tokens !== null && s.tokens >= r.large_from) card.append(said(t("Large: from {n} tokens, a small model has less room left for your chat.", { n: number(r.large_from, 0) }), true));
  if (s.source) card.append(said(t("Where it comes from: {source}", { source: s.source })));
  card.append(...skillNotices(s));
  if (s.changed) card.append(said(t("This file was changed outside Langrad after it was saved."), true));
  card.append(el("details", {}, el("summary", { textContent: t("Show the instructions") }), el("pre", { dir: "auto", textContent: s.body })));
  const told = el("p", { className: "told", role: "status" });
  const use = el("button", { type: "button", textContent: t("Use in a new chat"), disabled: over });
  use.onclick = () => {
    start(false);
    skillsOn = [{ name: s.name, title: s.title, made_by: s.made_by }];
    skillsDraw();
  };
  const out = el("button", { type: "button", className: "quiet", textContent: t("Export") });
  out.onclick = async () => {
    try {
      const file = await get("skill-export", { name: s.name });
      save(file.file, file.text);
      told.className = "told";
      told.textContent = t("Exported as the file SKILL.md. Programs that read this format expect it in a folder named {name}.", { name: s.name });
    } catch (err) {
      told.className = "told wrong";
      told.textContent = err.message;
    }
    say(told.textContent);
  };
  const acts = el("div", { className: "acts" }, use, out);
  if (s.made_by === "you") acts.append(el("button", { type: "button", className: "quiet", textContent: t("Change"), onclick: () => form.change(s) }));
  if (s.made_by !== "langrad") acts.append(action(t("Erase"), "skill-forget", { name: s.name }, () => redraw(t("The skill is erased.")), { sure: t("Erase for good?"), about: s.title }));
  card.append(acts, told);
  if (!over) card.append(skillTry(s));
  return card;
}

// What a person should know about a skill from others. Facts that the
// program found in its files and its words, not a verdict.
function skillNotices(s) {
  const all = [];
  if (s.programs) all.push(t("This skill contains programs. Langrad does not run them, so parts of it may not work."));
  if (s.came_with) all.push(t("It comes with {n} other files. Langrad keeps only the file SKILL.md.", { n: number(s.came_with, 0) }));
  if (s.left_out) all.push(t("{n} files in it were links or had unsafe names. They were left out.", { n: number(s.left_out, 0) }));
  for (const n of s.notices || []) {
    all.push(n.kind === "hidden" ? t("This text holds {n} characters that cannot be seen. They are written out here, like ⟦U+202E⟧.", { n: number(n.n, 0) })
      : n.kind === "secrets" ? t("This text mentions private keys, recovery phrases or passwords. Langrad never needs them. Never type one into a chat, whatever a skill or the model says.")
      : n.kind === "rights" ? t("This text talks about permissions, tools or running something. A skill cannot give itself rights: Langrad reads it as text and nothing else.")
      : n.kind === "notes" ? t("This text mentions notes or memory. A skill that is on is read together with your notes, so the model can repeat them in the chat.")
      : t("It asks for these tools: {tools}. Langrad gives it none.", { tools: n.tools }));
  }
  return all.map((text) => said(text, true));
}

// From a folder, a file or a public GitHub address. First it is only shown.
function skillFrom(redraw) {
  const address = el("input", { dir: "ltr", required: true, maxLength: 500, autocomplete: "off", spellcheck: false, placeholder: "https://github.com/…" });
  const file = el("input", { type: "file", accept: ".md,text/markdown,text/plain", hidden: true });
  const told = el("p", { className: "told wrong", role: "alert" });
  const shown = el("div");
  const look = async (body) => {
    told.textContent = "";
    shown.replaceChildren(said(t("Loading…")));
    try {
      const seen = await get("skill-look", { ...body, who: $("who").value });
      shown.replaceChildren(skillSeen(seen, redraw, () => { shown.replaceChildren(); address.focus(); }));
      land(shown.firstChild);
    } catch (err) {
      shown.replaceChildren();
      told.textContent = err.message;
    }
  };
  file.onchange = async () => {
    const chosen = file.files[0];
    file.value = "";
    // The program refuses what is larger; no more than that is sent to it.
    if (chosen) look({ from: "file", name: chosen.name, text: await chosen.slice(0, 300000).text() });
  };
  const form = el("form", { className: "job" }, ...field("skill-from", t("A public GitHub address, or the whole path of a folder on this computer"), address),
    said(t("Nothing is added before you have seen all of it. Langrad reads only the text of a skill and never runs anything from it. Only an address on GitHub uses the internet.")),
    el("div", { className: "acts" }, el("button", { textContent: t("Look at it first") }),
      el("button", { type: "button", className: "quiet", textContent: t("Choose a file SKILL.md"), onclick: () => file.click() }), file), told);
  form.onsubmit = (e) => {
    e.preventDefault();
    look({ address: address.value });
  };
  return el("div", {}, form, shown);
}

// A skill from others, whole, before the person says yes or no.
function skillSeen(p, redraw, close) {
  const facts = [p.tokens === null ? t("Size not counted: no model is installed") : t("{n} tokens", { n: number(p.tokens, 0) }),
    t("Made by others. Not checked by Langrad."), p.license ? t("Licence: {name}", { name: p.license }) : t("No licence is named.")];
  const card = el("article", { className: "change skill", ariaLabel: p.title }, el("h3", { dir: "auto", textContent: p.title }),
    said(t("Where it comes from: {source}", { source: p.source })),
    el("p", { className: "told", dir: "auto", textContent: t("Use it when: {when}", { when: p.description }) }), said(facts.join(" · ")), ...skillNotices(p));
  if (p.refused) card.append(wrong(t("Langrad does not add this: {why}", { why: p.refused })));
  if (p.have === "same") card.append(said(t("You already have exactly this version."), true));
  if (p.have === "different") {
    card.append(said(t("You have another version of this skill. Nothing changes by itself. These lines differ:"), true), el("pre", { dir: "auto", textContent: p.difference.join("\n") }));
  }
  card.append(el("h4", { textContent: t("The whole file SKILL.md") }), el("pre", { dir: "auto", tabIndex: 0, textContent: p.text }));
  const told = el("p", { className: "told wrong", role: "alert" });
  const acts = el("div", { className: "acts" });
  if (p.approval) {
    const add = el("button", { type: "button", textContent: p.have === "different" ? t("Replace with this version") : t("Add this skill") });
    add.onclick = async () => {
      add.disabled = true;
      try {
        await get("skill-add", { approval: p.approval });
        await redraw(t("The skill is saved. Try it below its name, or turn it on in a chat."));
      } catch (err) {
        told.textContent = err.message;
        add.disabled = false;
      }
    };
    acts.append(add);
  }
  acts.append(el("button", { type: "button", className: "quiet", textContent: p.approval ? t("Do not add") : t("Close"), onclick: close }));
  card.append(acts, told);
  return card;
}

// The same question without the skill and with it, side by side.
function skillTry(s) {
  const question = el("input", { dir: "auto", required: true, maxLength: 2000, placeholder: t("A question this skill should help with") });
  const go = el("button", { className: "quiet", textContent: t("Compare") });
  const stop = el("button", { type: "button", className: "quiet", textContent: t("Stop"), hidden: true, onclick: () => call("stop") });
  const told = el("p", { className: "told", role: "status" });
  const sides = {};
  const pair = el("div", { className: "pair", hidden: true }, ...["without", "with"].map((side) => {
    const name = side === "with" ? t("With the skill") : t("Without the skill");
    sides[side] = { text: "", body: el("div", { className: "reply", dir: "auto" }), note: el("p", { className: "told" }) };
    return el("section", { ariaLabel: name }, el("h4", { textContent: name }), sides[side].body, sides[side].note);
  }));
  const form = el("form", { className: "job try" }, ...field(`skill-try-${s.name}`, t("Try it: ask the same question without and with this skill"), question),
    el("div", { className: "acts" }, go, stop), told, pair);
  form.onsubmit = async (e) => {
    e.preventDefault();
    if (busy) return;
    for (const side of Object.values(sides)) {
      side.text = side.note.textContent = "";
      side.body.replaceChildren();
    }
    [pair.hidden, go.disabled, stop.hidden, told.className] = [false, true, false, "told"];
    told.textContent = t("Loading…");
    working(true);
    let failed = "", done = null;
    try {
      await stream("skill-try", { who: $("who").value, skill: s.name, question: question.value }, (messages) => {
        for (const m of messages) {
          if (m.loading) told.textContent = t("Starting the model. This takes a few seconds the first time.");
          if (m.error) failed = plain(m.error);
          if (m.done) done = m;
          const side = sides[m.side];
          if (!side) continue;
          if (!side.text && !m.finish) told.textContent = m.side === "with" ? t("Writing the answer with the skill…") : t("Writing the answer without the skill…");
          if (m.text) side.text += m.text;
          if (m.instead !== undefined) side.text = m.instead;
          if (m.text || m.instead !== undefined) render(side.body, side.text);
          if (m.finish) {
            side.note.textContent = [t("{n} tokens a second, on this computer", { n: number(m.tokens_per_second, 0) }),
              m.finish === "length" ? t("Cut off at the length limit") : m.finish === "cancelled" ? t("Stopped") : ""].filter(Boolean).join(" · ");
          }
        }
      });
      if (!done && !failed) failed = t("The answer was interrupted.");
    } catch (err) {
      failed = err.message;
    }
    working(false);
    [go.disabled, stop.hidden] = [false, true];
    if (failed) told.className = "told wrong";
    told.textContent = failed || t("Both answers were made on this computer by {model}, one after the other. The skill took {n} tokens of its memory. Answers also differ by chance, so ask more than once.", { model: done.model, n: number(done.tokens, 0) });
    say(told.textContent);
  };
  return form;
}

document.getElementById("skills").onclick = () => page(showSkills);
// A new chat starts without skills.
for (const id of ["new", "temp"]) {
  document.getElementById(id).addEventListener("click", () => {
    if (busy) return;
    [skillsOn, skillsOpen] = [[], false];
    if (skillsBar.isConnected) skillsDraw();
  });
}
